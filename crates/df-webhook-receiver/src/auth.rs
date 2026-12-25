//! The control plane's token: a JWT signed with ES384. The receiver holds public keys only.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{ECDSA_P384_SHA384_FIXED, UnparsedPublicKey};
use rustls::pki_types::SubjectPublicKeyInfoDer;
use rustls::pki_types::pem::PemObject as _;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use x509_parser::prelude::FromDer as _;
use x509_parser::x509::SubjectPublicKeyInfo;

/// Longest accepted lifetime of a token, in seconds.
const MAX_LIFETIME: i64 = 600;
/// Accepted difference of the two clocks, in seconds.
const SKEW: i64 = 60;
/// Length of an uncompressed P-384 point.
const POINT: usize = 97;

/// Why the public keys of the configuration cannot be used.
#[derive(Debug, thiserror::Error)]
#[error("public key {index} is not a PEM ECDSA P-384 public key")]
pub(crate) struct KeyError {
    index: usize,
}

/// Why a token was refused. Fixed texts: nothing of the token is echoed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum TokenError {
    #[error("not an ES384 JWT")]
    Malformed,
    #[error("signed with no configured key")]
    Signature,
    #[error("issued for another receiver")]
    Audience,
    #[error("expired or not yet valid")]
    Expired,
    #[error("lifetime over 10 minutes")]
    Lifetime,
}

#[derive(Deserialize)]
struct Header {
    alg: String,
}

#[derive(Deserialize)]
struct Claims {
    aud: String,
    iat: i64,
    exp: i64,
}

pub(crate) struct Verifier {
    /// The receiver ID, the expected audience.
    id: String,
    keys: Vec<Vec<u8>>,
}

impl Verifier {
    pub(crate) fn new(id: &str, public_keys: &[String]) -> Result<Self, KeyError> {
        let keys = public_keys
            .iter()
            .enumerate()
            .map(|(index, pem)| point(pem).ok_or(KeyError { index }))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            id: id.to_owned(),
            keys,
        })
    }

    /// Checks signature, audience and lifetime of `token` at the Unix time `now`.
    pub(crate) fn verify(&self, token: &str, now: i64) -> Result<(), TokenError> {
        let (input, signature) = token.rsplit_once('.').ok_or(TokenError::Malformed)?;
        let (header, claims) = input.split_once('.').ok_or(TokenError::Malformed)?;
        let header: Header = part(header)?;
        if header.alg != "ES384" {
            return Err(TokenError::Malformed);
        }
        let signature = URL_SAFE_NO_PAD
            .decode(signature)
            .map_err(|_not_base64| TokenError::Malformed)?;
        let signed = self.keys.iter().any(|key| {
            UnparsedPublicKey::new(&ECDSA_P384_SHA384_FIXED, key)
                .verify(input.as_bytes(), &signature)
                .is_ok()
        });
        if !signed {
            // A claim of an unsigned token decides nothing, but a token that is no JWT at all
            // says so.
            return Err(TokenError::Signature);
        }
        let claims: Claims = part(claims)?;
        if claims.aud != self.id {
            return Err(TokenError::Audience);
        }
        if claims.exp.saturating_add(SKEW) <= now || claims.iat > now.saturating_add(SKEW) {
            return Err(TokenError::Expired);
        }
        if claims.exp.saturating_sub(claims.iat) > MAX_LIFETIME {
            return Err(TokenError::Lifetime);
        }
        Ok(())
    }
}

/// The decoded JSON of one part of a JWT.
fn part<T: DeserializeOwned>(encoded: &str) -> Result<T, TokenError> {
    URL_SAFE_NO_PAD
        .decode(encoded)
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .ok_or(TokenError::Malformed)
}

/// The curve point of a PEM `PUBLIC KEY`.
fn point(pem: &str) -> Option<Vec<u8>> {
    let der = SubjectPublicKeyInfoDer::from_pem_slice(pem.as_bytes()).ok()?;
    let (_, info) = SubjectPublicKeyInfo::from_der(der.as_ref()).ok()?;
    let point = info.subject_public_key.data.as_ref();
    (point.len() == POINT).then(|| point.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ControlPlaneKey;

    const NOW: i64 = 1_800_000_000;

    fn claims(aud: &str, iat: i64, exp: i64) -> String {
        format!(r#"{{"iss":"df","aud":"{aud}","iat":{iat},"exp":{exp}}}"#)
    }

    #[test]
    fn a_token_is_accepted_only_for_this_receiver_and_within_its_short_lifetime() {
        let key = ControlPlaneKey::new();
        let verifier = Verifier::new("df-prod", std::slice::from_ref(&key.public_pem)).unwrap();
        let cases = [
            ("valid", claims("df-prod", NOW, NOW + 300), Ok(())),
            ("clock skew", claims("df-prod", NOW + 30, NOW + 330), Ok(())),
            ("ten minutes", claims("df-prod", NOW, NOW + 600), Ok(())),
            (
                "audience",
                claims("df-other", NOW, NOW + 300),
                Err(TokenError::Audience),
            ),
            (
                "expired",
                claims("df-prod", NOW - 400, NOW - 100),
                Err(TokenError::Expired),
            ),
            (
                "from the future",
                claims("df-prod", NOW + 120, NOW + 420),
                Err(TokenError::Expired),
            ),
            (
                "an hour",
                claims("df-prod", NOW, NOW + 3600),
                Err(TokenError::Lifetime),
            ),
            (
                "no expiry",
                r#"{"aud":"df-prod","iat":1}"#.to_string(),
                Err(TokenError::Malformed),
            ),
        ];
        for (case, claims, expected) in cases {
            let token = key.sign(r#"{"alg":"ES384"}"#, &claims);
            assert_eq!(verifier.verify(&token, NOW), expected, "{case}");
        }
    }

    #[test]
    fn another_algorithm_key_or_shape_is_refused() {
        let key = ControlPlaneKey::new();
        let verifier = Verifier::new("df-prod", std::slice::from_ref(&key.public_pem)).unwrap();
        let claims = claims("df-prod", NOW, NOW + 300);

        let none = key.sign(r#"{"alg":"none"}"#, &claims);
        assert_eq!(verifier.verify(&none, NOW), Err(TokenError::Malformed));
        let other = ControlPlaneKey::new().sign(r#"{"alg":"ES384"}"#, &claims);
        assert_eq!(verifier.verify(&other, NOW), Err(TokenError::Signature));
        for garbage in ["", "a.b", "a.b.c.d", "!.!.!"] {
            let result = verifier.verify(garbage, NOW);
            assert_eq!(result, Err(TokenError::Malformed), "{garbage}");
        }
    }

    #[test]
    fn a_key_rotates_through_a_list_of_two() {
        let (old, new) = (ControlPlaneKey::new(), ControlPlaneKey::new());
        let token = |key: &ControlPlaneKey| {
            key.sign(r#"{"alg":"ES384"}"#, &claims("df-prod", NOW, NOW + 300))
        };

        let both = [old.public_pem.clone(), new.public_pem.clone()];
        let verifier = Verifier::new("df-prod", &both).unwrap();
        assert_eq!(verifier.verify(&token(&old), NOW), Ok(()));
        assert_eq!(verifier.verify(&token(&new), NOW), Ok(()));

        let verifier = Verifier::new("df-prod", std::slice::from_ref(&new.public_pem)).unwrap();
        assert_eq!(
            verifier.verify(&token(&old), NOW),
            Err(TokenError::Signature)
        );
    }

    #[test]
    fn a_value_that_is_no_p384_public_key_is_refused_at_start() {
        let rsa_like = "-----BEGIN PUBLIC KEY-----\nMAA=\n-----END PUBLIC KEY-----\n";
        for pem in ["", "nonsense", rsa_like] {
            assert!(
                Verifier::new("df-prod", &[pem.to_string()]).is_err(),
                "{pem}"
            );
        }
    }
}
