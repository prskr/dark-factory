//! The JWT a GitHub App authenticates with: RS256, built by hand for this one fixed shape.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{SignedDuration, Timestamp};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};
use rustls::pki_types::PrivateKeyDer;
use rustls::pki_types::pem::PemObject;

/// `iat` lies in the past against clock drift (GitHub's recommendation).
const BACKDATE: SignedDuration = SignedDuration::from_secs(60);
/// GitHub accepts at most 10 minutes; 9 leave a margin.
const LIFETIME: SignedDuration = SignedDuration::from_mins(9);
const HEADER: &str = r#"{"alg":"RS256","typ":"JWT"}"#;

/// Why a key or a JWT could not be made. Fixed texts: the parser's message could echo the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum JwtError {
    #[error("the value is not a PEM RSA private key")]
    NotAnRsaKey,
    #[error("signing failed")]
    Signing,
}

/// Loads an RSA private key from PEM, PKCS#1 (`RSA PRIVATE KEY`, what GitHub issues) or PKCS#8
/// (`PRIVATE KEY`).
pub(crate) fn load_key(pem: &str) -> Result<RsaKeyPair, JwtError> {
    let key =
        PrivateKeyDer::from_pem_slice(pem.as_bytes()).map_err(|_pem| JwtError::NotAnRsaKey)?;
    match key {
        PrivateKeyDer::Pkcs1(der) => RsaKeyPair::from_der(der.secret_pkcs1_der()),
        PrivateKeyDer::Pkcs8(der) => RsaKeyPair::from_pkcs8(der.secret_pkcs8_der()),
        _ => return Err(JwtError::NotAnRsaKey),
    }
    .map_err(|_key_rejected| JwtError::NotAnRsaKey)
}

/// The signed JWT of App `app_id` at `now`.
pub(crate) fn sign(key: &RsaKeyPair, app_id: u64, now: Timestamp) -> Result<String, JwtError> {
    let iat = (now - BACKDATE).as_second();
    let exp = (now + LIFETIME).as_second();
    let claims = format!(r#"{{"iat":{iat},"exp":{exp},"iss":"{app_id}"}}"#);
    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(HEADER),
        URL_SAFE_NO_PAD.encode(claims)
    );
    let mut signature = vec![0_u8; key.public().modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        signing_input.as_bytes(),
        &mut signature,
    )
    .map_err(|_unspecified| JwtError::Signing)?;
    Ok(format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(signature)
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::pkcs8::EncodePrivateKey;

    use super::*;

    /// A 2048-bit key, generated once per test process (seconds in an unoptimized build).
    pub(crate) fn test_key() -> &'static rsa::PrivateKey {
        static KEY: std::sync::LazyLock<rsa::PrivateKey> = std::sync::LazyLock::new(|| {
            rsa::PrivateKey::new(&mut getrandom::SysRng, 2048).unwrap()
        });
        &KEY
    }

    pub(crate) fn pkcs1_pem() -> String {
        test_key()
            .to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string()
    }

    fn pkcs8_pem() -> String {
        test_key()
            .to_pkcs8_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string()
    }

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(seconds).unwrap()
    }

    fn part(jwt: &str, index: usize) -> serde_json::Value {
        let raw = jwt.split('.').nth(index).unwrap();
        assert!(!raw.contains('='), "padding in {raw}");
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap()
    }

    #[test]
    fn jwt_has_three_unpadded_parts_with_rs256_issuer_and_a_short_lifetime() {
        let key = load_key(&pkcs1_pem()).unwrap();
        let jwt = sign(&key, 12345, at(1_000_000)).unwrap();

        assert_eq!(jwt.split('.').count(), 3);
        assert_eq!(
            part(&jwt, 0),
            serde_json::json!({"alg": "RS256", "typ": "JWT"})
        );
        let claims = part(&jwt, 1);
        assert_eq!(claims["iss"], "12345");
        let (iat, exp) = (
            claims["iat"].as_i64().unwrap(),
            claims["exp"].as_i64().unwrap(),
        );
        assert_eq!(iat, 1_000_000 - 60);
        assert!(exp - iat <= 600, "{}", exp - iat);
    }

    #[test]
    fn jwt_signature_verifies_with_the_public_key() {
        let key = load_key(&pkcs1_pem()).unwrap();
        let jwt = sign(&key, 12345, at(1_000_000)).unwrap();
        let (signing_input, signature) = jwt.rsplit_once('.').unwrap();

        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key.public().as_ref())
            .verify(
                signing_input.as_bytes(),
                &URL_SAFE_NO_PAD.decode(signature).unwrap(),
            )
            .unwrap();
    }

    #[test]
    fn pkcs8_key_signs_like_a_pkcs1_key() {
        let key = load_key(&pkcs8_pem()).unwrap();
        assert!(sign(&key, 1, at(0)).is_ok());
    }

    #[test]
    fn garbage_and_non_rsa_pem_are_refused_without_echoing_the_input() {
        let ec = "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIMZM0V2nCHnRb3ASvoHr8x4dNlbnAjUm7M0Ncm0S00eo\n-----END PRIVATE KEY-----\n";
        for input in ["not a key at all, marker-9f3", ec, ""] {
            let error = load_key(input).unwrap_err();
            assert_eq!(error, JwtError::NotAnRsaKey);
            assert!(!error.to_string().contains("marker-9f3"));
        }
    }
}
