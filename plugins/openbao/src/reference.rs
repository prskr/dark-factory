//! `<scheme>://<mount>/<path>[#<field>]` on a KV version 2 mount.

use crate::Failure;

/// The field a reference without `#<field>` means.
pub(crate) const DEFAULT_FIELD: &str = "value";

/// A secret and field of a KV version 2 mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reference {
    pub(crate) mount: String,
    /// The secret's path in the mount, segments joined by `/`.
    pub(crate) path: String,
    pub(crate) field: String,
}

impl Reference {
    /// Splits `reference` (already checked by the host against the shared grammar). The first
    /// path segment is the mount; a reference with only that is invalid.
    pub(crate) fn parse(reference: &str) -> Result<Self, Failure> {
        let (_scheme, rest) = reference
            .split_once("://")
            .ok_or_else(|| Failure::InvalidReference("not a reference".into()))?;
        let (location, field) = match rest.split_once('#') {
            Some((location, field)) => (location, field),
            None => (rest, DEFAULT_FIELD),
        };
        let (mount, path) = location.split_once('/').ok_or_else(|| {
            Failure::InvalidReference("a reference is `<mount>/<path>[#<field>]`".into())
        })?;
        if mount.is_empty() || path.is_empty() || field.is_empty() {
            return Err(Failure::InvalidReference(
                "a reference is `<mount>/<path>[#<field>]`".into(),
            ));
        }
        Ok(Self {
            mount: mount.to_owned(),
            path: path.to_owned(),
            field: field.to_owned(),
        })
    }

    /// The request path of the secret: `/v1/<mount>/<operation>/<path>`.
    pub(crate) fn api(&self, operation: &str) -> String {
        format!("/v1/{}/{operation}/{}", self.mount, self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mount_path_and_field_are_split_and_the_field_defaults_to_value() {
        let r = Reference::parse("bao://secret/forge/github#token").unwrap();
        assert_eq!(
            (r.mount.as_str(), r.path.as_str(), r.field.as_str()),
            ("secret", "forge/github", "token")
        );
        let r = Reference::parse("bao://secret/df/webhook-forgejo").unwrap();
        assert_eq!(r.field, "value");
        assert_eq!(r.api("data"), "/v1/secret/data/df/webhook-forgejo");
    }

    #[test]
    fn a_reference_with_only_the_mount_is_invalid() {
        for reference in ["bao://secret", "bao://secret#token", "nonsense"] {
            assert!(
                matches!(
                    Reference::parse(reference),
                    Err(Failure::InvalidReference(_))
                ),
                "{reference}"
            );
        }
    }
}
