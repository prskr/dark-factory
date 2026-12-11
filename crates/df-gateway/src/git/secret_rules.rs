//! The push checks' secret matcher: scans the blobs of a push with the shared rules
//! (`df_core::secrets`, design D3).

use df_core::secrets::{SecretMatch, SecretRules};

use super::checks::{ScanError, SecretMatcher};
use super::view::AddedBlob;
use crate::upstream::BoxError;

/// Reads the blobs of a push.
pub trait BlobSource {
    /// The content of the blob `id`.
    fn read_blob(&self, id: gix::ObjectId) -> Result<Vec<u8>, BoxError>;
}

impl BlobSource for gix::Repository {
    fn read_blob(&self, id: gix::ObjectId) -> Result<Vec<u8>, BoxError> {
        Ok(self.find_blob(id)?.detach().data)
    }
}

/// The secret matcher of the push checks: scans every blob, binary ones included, with `rules`.
pub struct RuleMatcher<'a> {
    pub rules: &'a SecretRules,
    pub blobs: &'a dyn BlobSource,
}

impl SecretMatcher for RuleMatcher<'_> {
    fn find(&self, blob: &AddedBlob) -> Result<Vec<SecretMatch>, ScanError> {
        let content = self.blobs.read_blob(blob.id).map_err(|source| ScanError {
            blob: blob.id,
            source,
        })?;
        Ok(self.rules.scan(&content))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use df_proto::gateway::v1::{CheckMode, MaskedSecret, PushPolicy};

    use super::*;
    use crate::git::checks::{Check, CheckPolicy, Identity, Target, Verdict, check_push, verdict};
    use crate::git::view::PushView;

    fn github_token() -> String {
        ["ghp_", &"A1b2".repeat(9)].concat()
    }

    fn blob_id(n: u8) -> gix::ObjectId {
        gix::ObjectId::from_bytes_or_panic(&[n; 20])
    }

    /// Blobs by id; reading any other blob fails.
    struct FakeBlobs(HashMap<gix::ObjectId, Vec<u8>>);

    impl BlobSource for FakeBlobs {
        fn read_blob(&self, id: gix::ObjectId) -> Result<Vec<u8>, BoxError> {
            self.0
                .get(&id)
                .cloned()
                .ok_or_else(|| format!("{id} missing").into())
        }
    }

    #[test]
    fn rule_matcher_reads_the_blob_from_its_source() {
        let rules = SecretRules::builtin().unwrap();
        let content = format!("TOKEN={}\n", github_token());
        let blobs = FakeBlobs(HashMap::from([(blob_id(1), content.into_bytes())]));
        let matcher = RuleMatcher {
            rules: &rules,
            blobs: &blobs,
        };
        let blob = AddedBlob {
            id: blob_id(1),
            size: 0,
            paths: vec!["config.py".to_owned()],
        };

        let found = matcher.find(&blob).unwrap();

        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rule, "betterleaks.github-pat");
    }

    #[test]
    fn rule_matcher_fails_for_a_blob_it_cannot_read() {
        let rules = SecretRules::builtin().unwrap();
        let blobs = FakeBlobs(HashMap::new());
        let matcher = RuleMatcher {
            rules: &rules,
            blobs: &blobs,
        };
        let blob = AddedBlob {
            id: blob_id(2),
            size: 0,
            paths: Vec::new(),
        };

        let error = matcher.find(&blob).err().unwrap();

        assert_eq!(error.blob, blob_id(2));
    }

    #[test]
    fn a_committed_api_key_rejects_the_push_with_only_the_masked_preview() {
        let rules = SecretRules::builtin().unwrap();
        let token = github_token();
        let content = format!("import os\n\nGITHUB_TOKEN = \"{token}\"\n");
        let blobs = FakeBlobs(HashMap::from([(blob_id(3), content.into_bytes())]));
        let matcher = RuleMatcher {
            rules: &rules,
            blobs: &blobs,
        };
        let view = PushView {
            commits: Vec::new(),
            blobs: vec![AddedBlob {
                id: blob_id(3),
                size: 60,
                paths: vec!["config.py".to_owned()],
            }],
        };
        let policy = CheckPolicy::new(&PushPolicy {
            secret_mode: CheckMode::Approval.into(),
            max_blob_bytes: 1 << 20,
            ..PushPolicy::default()
        })
        .unwrap();

        let findings = check_push(
            &view,
            &policy,
            &Identity {
                email: "agent@factory.test",
                signing_public_key: "",
            },
            Target::TaskBranch,
            &matcher,
        )
        .unwrap();

        assert_eq!(findings.len(), 1);
        let found = &findings[0];
        assert_eq!(found.check, Check::SecretScan);
        assert_eq!((found.path.as_str(), found.line), ("config.py", Some(3)));
        assert_eq!(found.detail, "betterleaks.github-pat ghp_********");
        assert_eq!(
            found.secret,
            Some(MaskedSecret {
                rule: "betterleaks.github-pat".to_owned(),
                masked: "ghp_********".to_owned(),
            })
        );
        assert_eq!(
            found.fingerprint,
            Some(format!("secret:betterleaks.github-pat:{}:3", blob_id(3)))
        );
        assert!(!format!("{findings:?}").contains(&token[4..]));
        assert!(matches!(
            verdict(findings, &[]),
            Verdict::Reject {
                approval_requested: true,
                ..
            }
        ));
    }

    #[test]
    fn a_repository_reads_its_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q", "--bare", "repo.git"])
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(init.success());
        let repo =
            gix::open_opts(dir.path().join("repo.git"), gix::open::Options::isolated()).unwrap();
        let id = repo.write_blob(b"\0binary\n").unwrap().detach();

        assert_eq!(repo.read_blob(id).unwrap(), b"\0binary\n");
        assert!(repo.read_blob(blob_id(4)).is_err());
    }
}
