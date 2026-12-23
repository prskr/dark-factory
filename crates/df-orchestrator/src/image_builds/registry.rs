//! The registry side of build retention (change `image-build-retention`, design D4, D5): the
//! push credential of a registry host from the push Secret's `.dockerconfigjson`, and the OCI
//! delete client behind the seam the retention scan calls.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use base64::Engine as _;
use secrecy::SecretString;
use serde::Deserialize;
use thiserror::Error;

pub mod client;

/// The registry host and repository of a build's recorded `image_ref`
/// (`<host>/<repository>:<tag>`), e.g. `registry.example.org` and `df/df` of
/// `registry.example.org/df/df:ab12cd-5`. Host and repository come from the recorded `image_ref`,
/// not from the current `imageBuild.registryPrefix`, so an image pushed before the operator
/// changed the prefix is deleted on the registry that holds it (design D4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageRepository {
    pub host: String,
    pub repository: String,
}

/// Splits a build's `image_ref` into its registry host and repository. `None` when the reference
/// has no `/` and so no host.
pub fn image_repository(image_ref: &str) -> Option<ImageRepository> {
    let (host, rest) = image_ref.split_once('/')?;
    // A repository component never contains `:`, so the last `:` starts the tag.
    let repository = rest
        .rsplit_once(':')
        .map_or(rest, |(repository, _tag)| repository);
    Some(ImageRepository {
        host: host.to_owned(),
        repository: repository.to_owned(),
    })
}

/// The push credential of one registry host, from the push Secret's `.dockerconfigjson`
/// (design D4). Held in memory for one scan and never logged: both parts are `SecretString`,
/// whose `Debug` redacts.
#[derive(Clone)]
pub struct PushCredential {
    username: SecretString,
    password: SecretString,
}

impl PushCredential {
    pub fn username(&self) -> &SecretString {
        &self.username
    }

    pub fn password(&self) -> &SecretString {
        &self.password
    }
}

impl fmt::Debug for PushCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushCredential")
            .field("username", &self.username)
            .field("password", &self.password)
            .finish()
    }
}

/// A `.dockerconfigjson` document or entry that cannot be read (design D4 configuration fault):
/// the operator fixes the push Secret, nothing is recorded on a build. Never carries a secret.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid .dockerconfigjson of the push Secret: {0}")]
pub struct PushCredentialError(String);

impl PushCredentialError {
    fn new(reason: String) -> Self {
        Self(reason)
    }
}

/// The `.dockerconfigjson` document of a `kubernetes.io/dockerconfigjson` Secret.
#[derive(Debug, Deserialize)]
struct DockerConfig {
    auths: Option<BTreeMap<String, AuthEntry>>,
}

/// One `auths` entry. `identitytoken` is deliberately not read: an entry with only an
/// `identitytoken` counts as no credential (design D4, verified in task 1.1).
#[derive(Debug, Deserialize)]
struct AuthEntry {
    auth: Option<String>,
    username: Option<String>,
    password: Option<String>,
}

impl AuthEntry {
    /// The credential of the entry: `username`/`password` when both are set, otherwise the
    /// base64 `user:password` of `auth`. `Ok(None)` when the entry holds no usable credential.
    fn credential(&self, host: &str) -> Result<Option<PushCredential>, PushCredentialError> {
        if let (Some(username), Some(password)) = (&self.username, &self.password) {
            return Ok(Some(PushCredential {
                username: SecretString::from(username.clone()),
                password: SecretString::from(password.clone()),
            }));
        }
        let Some(auth) = &self.auth else {
            return Ok(None);
        };
        let invalid = || {
            PushCredentialError::new(format!(
                "the auths entry for {host} has an auth value that is not base64 user:password"
            ))
        };
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(auth)
            .map_err(|_error| invalid())?;
        let decoded = String::from_utf8(decoded).map_err(|_error| invalid())?;
        let Some((username, password)) = decoded.split_once(':') else {
            return Err(invalid());
        };
        Ok(Some(PushCredential {
            username: SecretString::from(username.to_owned()),
            password: SecretString::from(password.to_owned()),
        }))
    }
}

/// Whether an `auths` key names `host`: equal to it, or written with a scheme
/// (`https://registry.example.org`), as `kubectl create secret docker-registry` writes the key
/// verbatim as `--docker-server` was passed (verified, task 1.1).
fn key_matches_host(key: &str, host: &str) -> bool {
    key == host
        || key
            .strip_prefix("https://")
            .is_some_and(|rest| rest == host)
        || key.strip_prefix("http://").is_some_and(|rest| rest == host)
}

/// The credential of `host` in a `.dockerconfigjson` document (design D4): the `auths` entry
/// whose key equals `host`, also when the key is written with a scheme. `auth` (base64
/// `user:password`) and `username`/`password` are read; an entry with only an `identitytoken`
/// counts as no credential, because neither tested registry issues refresh tokens (task 1.1) and
/// the client does not support the refresh-token flow. `Ok(None)` when no entry matches or holds
/// a usable credential.
///
/// # Errors
///
/// [`PushCredentialError`] when the document is not valid JSON or the matching entry's `auth`
/// value is not base64 `user:password`. The error never carries the credential.
pub fn credential_for_host(
    config: &[u8],
    host: &str,
) -> Result<Option<PushCredential>, PushCredentialError> {
    let document: DockerConfig = serde_json::from_slice(config).map_err(|error| {
        // Only the position is reported: serde's message can quote the offending value, which
        // can be the credential, and the error is logged.
        PushCredentialError::new(format!(
            "not valid JSON at line {}, column {}",
            error.line(),
            error.column()
        ))
    })?;
    let Some(auths) = document.auths else {
        return Ok(None);
    };
    let Some((_key, entry)) = auths
        .iter()
        .find(|(key, _entry)| key_matches_host(key, host))
    else {
        return Ok(None);
    };
    entry.credential(host)
}

/// The outcome of one manifest delete (design D5). Only `Deleted` and `Refused` are recorded on
/// the build; `ConfigFault` and `Unavailable` record nothing and are tried again at the next scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteOutcome {
    /// 202, 200 or 404 (already gone): the image is deleted.
    Deleted,
    /// 405 or an error code `UNSUPPORTED` on a 4xx answer: the registry refuses the delete. The
    /// text is the status line and the registry's first error message, truncated to 200
    /// characters; recorded once, never retried.
    Refused(String),
    /// The credential or the registry configuration is at fault (401 after credentials were sent,
    /// token endpoint 401/403, a 403 such as `DENIED` — the credential lacks the delete right —,
    /// an `http` token realm, other 4xx, a redirect): the scan logs an error naming the push
    /// Secret and the host and skips the remaining images of that host.
    ConfigFault(String),
    /// 5xx or a transport error (timeout, TLS error, connection refused): the scan ends its image
    /// phase, so a registry that does not answer costs one timeout per scan.
    Unavailable(String),
}

/// The registry seam the retention scan calls to delete an image (design D5). Production:
/// [`client::OciRegistryClient`]; tests: a fake that scripts the outcomes.
#[async_trait]
pub trait RegistryClient: Send + Sync {
    /// Deletes the manifest `<repository>@<digest>` on `host` with the push Secret's credential
    /// for that host. The scan calls it only for a host the push Secret has a credential for.
    async fn delete_manifest(
        &self,
        host: &str,
        repository: &str,
        digest: &str,
        credential: &PushCredential,
    ) -> DeleteOutcome;
}

#[cfg(test)]
mod tests {
    use secrecy::ExposeSecret as _;

    use super::*;

    const HOST: &str = "registry.example.org";

    fn config(auths: &str) -> Vec<u8> {
        format!(r#"{{"auths":{{{auths}}}}}"#).into_bytes()
    }

    fn credential(config: &[u8], host: &str) -> PushCredential {
        credential_for_host(config, host)
            .unwrap()
            .expect("a credential for the host")
    }

    #[test]
    fn image_repository_splits_the_host_and_repository_of_the_recorded_image_ref() {
        assert_eq!(
            image_repository("registry.example.org/df/df:ab12cd-5"),
            Some(ImageRepository {
                host: "registry.example.org".to_owned(),
                repository: "df/df".to_owned(),
            })
        );
        // A registry with a port keeps it in the host; the tag is not part of the repository.
        assert_eq!(
            image_repository("registry.example.org:5000/df/df:ab12cd-5"),
            Some(ImageRepository {
                host: "registry.example.org:5000".to_owned(),
                repository: "df/df".to_owned(),
            })
        );
        assert_eq!(image_repository("no-slash"), None);
    }

    #[test]
    fn the_auth_form_decodes_base64_user_password() {
        // base64("user:pass")
        let credential = credential(
            &config(r#""registry.example.org":{"auth":"dXNlcjpwYXNz"}"#),
            HOST,
        );
        assert_eq!(credential.username().expose_secret(), "user");
        assert_eq!(credential.password().expose_secret(), "pass");
    }

    #[test]
    fn the_username_password_form_is_read() {
        let credential = credential(
            &config(r#""registry.example.org":{"username":"user","password":"pass"}"#),
            HOST,
        );
        assert_eq!(credential.username().expose_secret(), "user");
        assert_eq!(credential.password().expose_secret(), "pass");
    }

    #[test]
    fn a_key_written_with_a_scheme_matches_the_host() {
        // `kubectl create secret docker-registry --docker-server=https://registry.example.org`
        // writes the key verbatim, scheme included (verified, task 1.1).
        for key in [
            "https://registry.example.org",
            "http://registry.example.org",
        ] {
            let document = config(&format!(
                r#""{key}":{{"username":"user","password":"pass"}}"#
            ));
            let credential = credential(&document, HOST);
            assert_eq!(credential.username().expose_secret(), "user", "{key}");
        }
    }

    #[test]
    fn an_entry_with_only_an_identitytoken_counts_as_no_credential() {
        // Neither tested registry issues refresh tokens (task 1.1), so the client does not
        // support the refresh-token flow (design D4).
        let document = config(r#""registry.example.org":{"identitytoken":"refresh-token"}"#);
        assert!(credential_for_host(&document, HOST).unwrap().is_none());
    }

    #[test]
    fn no_entry_for_the_host_is_no_credential() {
        for document in [
            config(r#""other.example.org":{"username":"user","password":"pass"}"#),
            config(""),
            br#"{"auths":null}"#.to_vec(),
            b"{}".to_vec(),
        ] {
            assert!(
                credential_for_host(&document, HOST).unwrap().is_none(),
                "{}",
                String::from_utf8_lossy(&document)
            );
        }
    }

    #[test]
    fn registry_prefix_changed_uses_the_host_of_the_recorded_image_ref() {
        // Scenario "Registry prefix changed": build 2's image was pushed to
        // `old.example.org/df/df` and `imageBuild.registryPrefix` is now `new.example.org/df`.
        let repository = image_repository("old.example.org/df/df:ab12cd-2").unwrap();
        assert_eq!(repository.host, "old.example.org");
        assert_eq!(repository.repository, "df/df");
        let document = config(
            r#""https://old.example.org":{"username":"user","password":"old-pass"},
               "new.example.org":{"username":"user","password":"new-pass"}"#,
        );
        let credential = credential(&document, &repository.host);
        assert_eq!(credential.password().expose_secret(), "old-pass");
    }

    #[test]
    fn a_malformed_document_or_entry_is_a_configuration_fault() {
        // base64 without a colon: base64("useronly")
        for document in [
            b"not json".to_vec(),
            config(r#""registry.example.org":{"auth":"!!! no base64 !!!"}"#),
            config(r#""registry.example.org":{"auth":"dXNlcm9ubHk="}"#),
        ] {
            assert!(
                credential_for_host(&document, HOST).is_err(),
                "{}",
                String::from_utf8_lossy(&document)
            );
        }
    }

    #[test]
    fn no_output_contains_the_password() {
        let document = config(r#""registry.example.org":{"username":"user","password":"s3cret"}"#);
        let credential = credential(&document, HOST);
        let debug = format!("{credential:?}");
        assert!(!debug.contains("s3cret"), "{debug}");
        assert!(debug.contains("REDACTED"), "{debug}");

        // Error messages never carry the auth value, which encodes the password.
        let error = credential_for_host(
            &config(r#""registry.example.org":{"auth":"!!! no base64 !!!"}"#),
            HOST,
        )
        .unwrap_err();
        let message = format!("{error:?} {error}");
        assert!(!message.contains("!!!"), "{message}");

        // An `auths` entry that is a JSON string: serde's error would quote the string, which
        // can be the credential; only the position is reported.
        let error = credential_for_host(&config(r#""registry.example.org":"dXNlcjpwYXNz""#), HOST)
            .unwrap_err();
        let message = format!("{error:?} {error}");
        assert!(!message.contains("dXNlcjpwYXNz"), "{message}");
        assert!(message.contains("line 1, column"), "{message}");
    }
}
