//! The check of a static credential (design D13 of webhook-receiver). The webhook receiver shares
//! no crate with the host, so it carries a copy of this function and its tests.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use df_core::webhooks::CredentialFormat;
use ring::digest::{SHA256, digest};
use subtle::ConstantTimeEq as _;

/// Whether `value`, the declared header, carries `credential`.
pub(crate) fn matches(format: CredentialFormat, value: &str, credential: &str) -> bool {
    let value = value.trim();
    let presented = match format {
        CredentialFormat::Raw => Some(value.as_bytes().to_vec()),
        CredentialFormat::Basic => value
            .split_once(' ')
            .filter(|(word, _)| word.eq_ignore_ascii_case("basic"))
            .and_then(|(_, encoded)| STANDARD.decode(encoded.trim()).ok()),
    };
    // Digests have one length, so the comparison does not leak the credential's.
    presented.is_some_and(|presented| {
        digest(&SHA256, &presented)
            .as_ref()
            .ct_eq(digest(&SHA256, credential.as_bytes()).as_ref())
            .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
