//! The checks of the two signature schemes. The static credential check is a copy of the plugin
//! host's (`df-plugins`, `credential.rs`): the receiver shares no crate with it.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use df_proto::webhook::v1::CredentialFormat;
use ring::digest::{SHA256, digest};
use ring::hmac;
use subtle::ConstantTimeEq as _;

/// Whether the header value `value` is `prefix` plus the hex HMAC-SHA256 of `body`.
pub(crate) fn signed(value: &str, prefix: &str, body: &[u8], secret: &str) -> bool {
    let signature = value
        .trim()
        .strip_prefix(prefix)
        .and_then(|hex| hex::decode(hex).ok());
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    // `ring` compares in constant time.
    signature.is_some_and(|signature| hmac::verify(&key, body, &signature).is_ok())
}

/// The bytes a static credential check compares, from the header value `value`.
pub(crate) fn presented(format: CredentialFormat, value: &str) -> Option<Vec<u8>> {
    let value = value.trim();
    match format {
        CredentialFormat::Raw => Some(value.as_bytes().to_vec()),
        CredentialFormat::Basic => value
            .split_once(' ')
            .filter(|(word, _)| word.eq_ignore_ascii_case("basic"))
            .and_then(|(_, encoded)| STANDARD.decode(encoded.trim()).ok()),
        CredentialFormat::Unspecified => None,
    }
}

pub(crate) fn digest_of(bytes: &[u8]) -> Vec<u8> {
    digest(&SHA256, bytes).as_ref().to_vec()
}

/// Whether `presented` is the digest of `credential`. Digests have one length, so the comparison
/// does not leak the credential's.
pub(crate) fn matches_digest(presented: &[u8], credential: &str) -> bool {
    presented.ct_eq(&digest_of(credential.as_bytes())).into()
}

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::STANDARD;

    use super::*;

    fn matches(format: CredentialFormat, value: &str, credential: &str) -> bool {
        presented(format, value)
            .is_some_and(|presented| matches_digest(&digest_of(&presented), credential))
    }

    #[test]
    fn a_raw_token_must_equal_the_trimmed_header_value() {
        let check = |value| matches(CredentialFormat::Raw, value, "t0ken");
        assert!(check("t0ken") && check("  t0ken "));
        for wrong in ["", "t0ke", "t0kenx", "Bearer t0ken", "T0KEN"] {
            assert!(!check(wrong), "{wrong}");
        }
    }

    #[test]
    fn a_basic_value_must_decode_to_the_credential() {
        let check = |value: &str| matches(CredentialFormat::Basic, value, "df:pa55");
        let encoded = STANDARD.encode("df:pa55");
        assert!(check(&format!("Basic {encoded}")));
        assert!(check(&format!("bAsIc  {encoded} ")));
        for wrong in [
            encoded.clone(),
            format!("Bearer {encoded}"),
            format!("Basic {}", STANDARD.encode("df:pa56")),
            "Basic not-base64!".to_string(),
            "Basic".to_string(),
            "df:pa55".to_string(),
        ] {
            assert!(!check(&wrong), "{wrong}");
        }
    }

    #[test]
    fn an_unspecified_format_matches_nothing() {
        assert!(!matches(CredentialFormat::Unspecified, "t0ken", "t0ken"));
    }

    #[test]
    fn a_signature_needs_the_prefix_and_the_hmac_of_the_body() {
        let good = crate::testing::hex_signature("s3cret", b"body");
        let check = |value: &str| signed(value, "sha256=", b"body", "s3cret");
        assert!(check(&format!("sha256={good}")));
        assert!(check(&format!(" sha256={good} ")));
        for wrong in [good.clone(), "sha256=".to_string(), "sha256=zz".to_string()] {
            assert!(!check(&wrong), "{wrong}");
        }
        assert!(!signed(
            &format!("sha256={good}"),
            "sha256=",
            b"other",
            "s3cret"
        ));
        assert!(signed(&good, "", b"body", "s3cret"));
    }
}
