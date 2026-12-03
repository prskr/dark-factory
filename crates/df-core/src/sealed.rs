//! Sealed values: secrets Dark Factory obtained, encrypted for the database (ADR-0066, design D2
//! and D3). Pure functions, no I/O.
//!
//! A sealed value is one string `$<algorithm>$k=<key id>$<nonce>$<ciphertext>`, nonce and
//! ciphertext in base64 without padding. The associated data binds it to its header and its place
//! (table, key parts, column), so a value moved elsewhere does not open.

use std::fmt;
use std::num::NonZeroU32;

use aes_gcm::Aes256Gcm;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use chacha20poly1305::XChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Nonce, Payload};
use secrecy::{ExposeSecret, SecretBox, SecretString};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Longest sealed value accepted by the parser.
const MAX_SEALED_BYTES: usize = 64 * 1024;
/// Largest key ID.
const MAX_KEY_ID: u32 = 999_999_999;
/// Length of the AEAD tag both algorithms append to the ciphertext.
const TAG_BYTES: usize = 16;
const KEY_BYTES: usize = 32;

/// The cipher of a data key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Algorithm {
    #[serde(rename = "xchacha20poly1305")]
    XChaCha20Poly1305,
    #[serde(rename = "aes-256-gcm")]
    Aes256Gcm,
}

impl Algorithm {
    /// The name as written in a sealed value and in the configuration.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::XChaCha20Poly1305 => "xchacha20poly1305",
            Self::Aes256Gcm => "aes-256-gcm",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::XChaCha20Poly1305, Self::Aes256Gcm]
            .into_iter()
            .find(|a| a.as_str() == name)
    }

    fn nonce_bytes(self) -> usize {
        match self {
            Self::XChaCha20Poly1305 => 24,
            Self::Aes256Gcm => 12,
        }
    }
}

impl fmt::Display for Algorithm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A data key ID, 1 to 999999999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u32", into = "u32")]
pub struct KeyId(NonZeroU32);

/// A key ID outside 1 to 999999999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("a key ID is a number from 1 to {MAX_KEY_ID}")]
pub struct KeyIdError;

impl KeyId {
    pub fn new(id: u32) -> Result<Self, KeyIdError> {
        match NonZeroU32::new(id) {
            Some(id) if id.get() <= MAX_KEY_ID => Ok(Self(id)),
            _ => Err(KeyIdError),
        }
    }

    pub fn get(self) -> u32 {
        self.0.get()
    }
}

impl TryFrom<u32> for KeyId {
    type Error = KeyIdError;

    fn try_from(id: u32) -> Result<Self, KeyIdError> {
        Self::new(id)
    }
}

impl From<KeyId> for u32 {
    fn from(id: KeyId) -> Self {
        id.get()
    }
}

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Why a value could not be sealed or opened. Never carries the sealed text or the plaintext.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SealError {
    /// The data key is not 64 hex characters.
    #[error("a data key is 64 hexadecimal characters")]
    InvalidKey,
    /// The text is not a sealed value, or a part of its place contains NUL.
    #[error("not a sealed value")]
    Malformed,
    /// The value names another key ID or algorithm than this key.
    #[error(
        "sealed with key ID {found_id} ({found_algorithm}), not with key ID {key_id} ({algorithm})"
    )]
    WrongKey {
        key_id: KeyId,
        algorithm: Algorithm,
        found_id: KeyId,
        found_algorithm: Algorithm,
    },
    /// Authentication failed: a wrong key, a value moved to another place, or damage.
    #[error("the value does not decrypt with this key in this place")]
    Unreadable,
    #[error("no random numbers: {0}")]
    Random(String),
}

/// Where a value belongs, the associated data of its encryption. No part may contain NUL.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub table: &'a str,
    pub key: &'a [&'a str],
    pub column: &'a str,
}

/// The header of a sealed value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub algorithm: Algorithm,
    pub key_id: KeyId,
}

impl fmt::Display for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "${}$k={}", self.algorithm, self.key_id)
    }
}

/// 32 key bytes of one key ID and algorithm. Zeroized on drop; `Debug` shows no bytes.
pub struct DataKey {
    id: KeyId,
    algorithm: Algorithm,
    bytes: SecretBox<[u8; KEY_BYTES]>,
}

impl fmt::Debug for DataKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DataKey")
            .field("id", &self.id)
            .field("algorithm", &self.algorithm)
            .finish_non_exhaustive()
    }
}

impl DataKey {
    /// The key from its secret-store value: 64 hexadecimal characters.
    pub fn from_hex(
        id: KeyId,
        algorithm: Algorithm,
        hex: &SecretString,
    ) -> Result<Self, SealError> {
        let mut bytes = [0_u8; KEY_BYTES];
        hex::decode_to_slice(hex.expose_secret(), &mut bytes)
            .map_err(|_error| SealError::InvalidKey)?;
        Ok(Self {
            id,
            algorithm,
            bytes: SecretBox::new(Box::new(bytes)),
        })
    }

    pub fn id(&self) -> KeyId {
        self.id
    }

    pub fn algorithm(&self) -> Algorithm {
        self.algorithm
    }

    fn header(&self) -> Header {
        Header {
            algorithm: self.algorithm,
            key_id: self.id,
        }
    }

    /// Encrypts `plaintext` for `place` with a fresh random nonce.
    pub fn seal(&self, place: &Place<'_>, plaintext: &SecretString) -> Result<String, SealError> {
        let aad = associated_data(self.header(), place)?;
        let mut nonce = vec![0_u8; self.algorithm.nonce_bytes()];
        getrandom::fill(&mut nonce).map_err(|e| SealError::Random(e.to_string()))?;
        let ciphertext =
            self.crypt(Op::Seal, &nonce, plaintext.expose_secret().as_bytes(), &aad)?;
        Ok(format!(
            "{}${}${}",
            self.header(),
            STANDARD_NO_PAD.encode(&nonce),
            STANDARD_NO_PAD.encode(&ciphertext)
        ))
    }

    /// Decrypts `sealed`, which must have been sealed with this key for `place`.
    pub fn open(&self, place: &Place<'_>, sealed: &str) -> Result<SecretString, SealError> {
        let parsed = parse(sealed)?;
        if parsed.header != self.header() {
            return Err(SealError::WrongKey {
                key_id: self.id,
                algorithm: self.algorithm,
                found_id: parsed.header.key_id,
                found_algorithm: parsed.header.algorithm,
            });
        }
        let aad = associated_data(parsed.header, place)?;
        let plaintext = self.crypt(Op::Open, &parsed.nonce, &parsed.ciphertext, &aad)?;
        String::from_utf8(plaintext)
            .map(SecretString::from)
            .map_err(|_error| SealError::Unreadable)
    }

    fn crypt(&self, op: Op, nonce: &[u8], msg: &[u8], aad: &[u8]) -> Result<Vec<u8>, SealError> {
        let payload = Payload { msg, aad };
        let key = self.bytes.expose_secret();
        // `nonce` has the algorithm's length: `seal` makes it so, `parse` checks it.
        match self.algorithm {
            Algorithm::XChaCha20Poly1305 => run::<XChaCha20Poly1305>(op, key, nonce, payload),
            Algorithm::Aes256Gcm => run::<Aes256Gcm>(op, key, nonce, payload),
        }
    }
}

/// The header of a sealed value, without checking nonce and ciphertext.
pub fn header(sealed: &str) -> Result<Header, SealError> {
    parse(sealed).map(|p| p.header)
}

/// The header from the algorithm and key parts of a sealed value (`$<algorithm>$k=<key id>$...`),
/// as SQL's `split_part(value, '$', 2)` and `split_part(value, '$', 3)` give them.
pub fn header_from_parts(algorithm: &str, key: &str) -> Result<Header, SealError> {
    Ok(Header {
        algorithm: Algorithm::from_name(algorithm).ok_or(SealError::Malformed)?,
        key_id: parse_key_id(key)?,
    })
}

#[derive(Clone, Copy)]
enum Op {
    Seal,
    Open,
}

/// One AEAD operation with cipher `C`.
fn run<C: Aead + KeyInit>(
    op: Op,
    key: &[u8],
    nonce: &[u8],
    payload: Payload<'_, '_>,
) -> Result<Vec<u8>, SealError> {
    let cipher = C::new_from_slice(key).map_err(|_error| SealError::InvalidKey)?;
    let nonce = Nonce::<C>::try_from(nonce).map_err(|_error| SealError::Malformed)?;
    match op {
        Op::Seal => cipher.encrypt(&nonce, payload),
        Op::Open => cipher.decrypt(&nonce, payload),
    }
    .map_err(|_error| SealError::Unreadable)
}

/// `<header> NUL <table> NUL <key part>... NUL <column>`.
fn associated_data(header: Header, place: &Place<'_>) -> Result<Vec<u8>, SealError> {
    let parts = std::iter::once(place.table)
        .chain(place.key.iter().copied())
        .chain(std::iter::once(place.column));
    let mut aad = header.to_string().into_bytes();
    for part in parts {
        if part.contains('\0') {
            return Err(SealError::Malformed);
        }
        aad.push(0);
        aad.extend_from_slice(part.as_bytes());
    }
    Ok(aad)
}

struct Parsed {
    header: Header,
    nonce: Vec<u8>,
    ciphertext: Vec<u8>,
}

fn parse(sealed: &str) -> Result<Parsed, SealError> {
    if sealed.len() > MAX_SEALED_BYTES {
        return Err(SealError::Malformed);
    }
    let parts: Vec<&str> = sealed.split('$').collect();
    let [empty, algorithm, key, nonce, ciphertext] = parts.as_slice() else {
        return Err(SealError::Malformed);
    };
    if !empty.is_empty() {
        return Err(SealError::Malformed);
    }
    let algorithm = Algorithm::from_name(algorithm).ok_or(SealError::Malformed)?;
    let key_id = parse_key_id(key)?;
    let nonce = STANDARD_NO_PAD
        .decode(nonce)
        .map_err(|_error| SealError::Malformed)?;
    let ciphertext = STANDARD_NO_PAD
        .decode(ciphertext)
        .map_err(|_error| SealError::Malformed)?;
    if nonce.len() != algorithm.nonce_bytes() || ciphertext.len() < TAG_BYTES {
        return Err(SealError::Malformed);
    }
    Ok(Parsed {
        header: Header { algorithm, key_id },
        nonce,
        ciphertext,
    })
}

/// `k=<digits>`, no sign, no leading zero.
fn parse_key_id(part: &str) -> Result<KeyId, SealError> {
    let digits = part.strip_prefix("k=").ok_or(SealError::Malformed)?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(SealError::Malformed);
    }
    digits
        .parse::<u32>()
        .ok()
        .and_then(|id| KeyId::new(id).ok())
        .ok_or(SealError::Malformed)
}

#[cfg(test)]
mod tests;
