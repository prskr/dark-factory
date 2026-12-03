use super::*;

const ALGORITHMS: [Algorithm; 2] = [Algorithm::XChaCha20Poly1305, Algorithm::Aes256Gcm];
const PLACE: Place<'static> = Place {
    table: "oauth_grants",
    key: &["client-1", "instance"],
    column: "access_token",
};

fn id(n: u32) -> KeyId {
    KeyId::new(n).unwrap()
}

fn key(n: u32, algorithm: Algorithm) -> DataKey {
    let hex = SecretString::from("ab".repeat(32));
    DataKey::from_hex(id(n), algorithm, &hex).unwrap()
}

fn secret(text: &str) -> SecretString {
    SecretString::from(text)
}

#[test]
fn round_trips_with_both_algorithms() {
    for algorithm in ALGORITHMS {
        let key = key(1, algorithm);
        let sealed = key.seal(&PLACE, &secret("gho_abc")).unwrap();
        assert_eq!(
            key.open(&PLACE, &sealed).unwrap().expose_secret(),
            "gho_abc"
        );
    }
}

#[test]
fn stored_form_has_header_and_no_plaintext() {
    let sealed = key(1, Algorithm::XChaCha20Poly1305)
        .seal(&PLACE, &secret("gho_abc"))
        .unwrap();
    assert!(sealed.starts_with("$xchacha20poly1305$k=1$"), "{sealed}");
    assert!(!sealed.contains("gho_abc"));
}

#[test]
fn same_token_twice_gives_different_values() {
    let key = key(1, Algorithm::Aes256Gcm);
    let a = key.seal(&PLACE, &secret("t")).unwrap();
    let b = key.seal(&PLACE, &secret("t")).unwrap();
    assert_ne!(a, b);
}

#[test]
fn from_hex_rejects_anything_but_64_hex_characters() {
    for bad in ["", "ab", &"zz".repeat(32), &"ab".repeat(33)] {
        let result = DataKey::from_hex(id(1), Algorithm::Aes256Gcm, &secret(bad));
        assert_eq!(result.unwrap_err(), SealError::InvalidKey, "{bad}");
    }
}

#[test]
fn debug_shows_no_key_bytes() {
    let shown = format!("{:?}", key(1, Algorithm::Aes256Gcm));
    assert!(shown.contains("Aes256Gcm"));
    assert!(!shown.contains("171"), "{shown}");
    assert!(!shown.contains("abab"), "{shown}");
}

#[test]
fn nul_in_a_place_part_is_malformed() {
    let key = key(1, Algorithm::XChaCha20Poly1305);
    let place = Place {
        key: &["client\0", "instance"],
        ..PLACE
    };
    assert_eq!(
        key.seal(&place, &secret("t")).unwrap_err(),
        SealError::Malformed
    );
    let sealed = key.seal(&PLACE, &secret("t")).unwrap();
    assert_eq!(key.open(&place, &sealed).unwrap_err(), SealError::Malformed);
}

#[test]
fn another_column_does_not_open() {
    let key = key(1, Algorithm::XChaCha20Poly1305);
    let sealed = key.seal(&PLACE, &secret("t")).unwrap();
    let other = Place {
        column: "refresh_token",
        ..PLACE
    };
    assert_eq!(
        key.open(&other, &sealed).unwrap_err(),
        SealError::Unreadable
    );
}

#[test]
fn another_key_part_does_not_open() {
    let key = key(1, Algorithm::Aes256Gcm);
    let sealed = key.seal(&PLACE, &secret("t")).unwrap();
    let other = Place {
        key: &["client-1", "someone"],
        ..PLACE
    };
    assert_eq!(
        key.open(&other, &sealed).unwrap_err(),
        SealError::Unreadable
    );
}

#[test]
fn key_parts_do_not_run_into_each_other() {
    let key = key(1, Algorithm::Aes256Gcm);
    let sealed = key.seal(&PLACE, &secret("t")).unwrap();
    let other = Place {
        key: &["client-1instance"],
        ..PLACE
    };
    assert_eq!(
        key.open(&other, &sealed).unwrap_err(),
        SealError::Unreadable
    );
}

#[test]
fn algorithm_edited_in_the_header_does_not_open() {
    // The same key bytes under both algorithms: only the header differs.
    let chacha = key(1, Algorithm::XChaCha20Poly1305);
    let aes = key(1, Algorithm::Aes256Gcm);
    let sealed = chacha.seal(&PLACE, &secret("t")).unwrap();
    let edited = sealed.replace("$xchacha20poly1305$", "$aes-256-gcm$");
    assert!(aes.open(&PLACE, &edited).is_err());
    let aes_sealed = aes.seal(&PLACE, &secret("t")).unwrap();
    let edited = aes_sealed.replace("$aes-256-gcm$", "$xchacha20poly1305$");
    assert!(chacha.open(&PLACE, &edited).is_err());
}

#[test]
fn another_key_id_in_the_header_is_wrong_key() {
    let sealed = key(1, Algorithm::Aes256Gcm)
        .seal(&PLACE, &secret("t"))
        .unwrap();
    let error = key(2, Algorithm::Aes256Gcm)
        .open(&PLACE, &sealed)
        .unwrap_err();
    assert!(matches!(error, SealError::WrongKey { found_id, .. } if found_id == id(1)));
    // The same key bytes under another ID do not open it either: the header is authenticated.
    let edited = sealed.replace("k=1", "k=2");
    assert_eq!(
        key(2, Algorithm::Aes256Gcm)
            .open(&PLACE, &edited)
            .unwrap_err(),
        SealError::Unreadable
    );
}

#[test]
fn another_algorithm_with_the_same_id_is_wrong_key() {
    let sealed = key(1, Algorithm::Aes256Gcm)
        .seal(&PLACE, &secret("t"))
        .unwrap();
    let error = key(1, Algorithm::XChaCha20Poly1305)
        .open(&PLACE, &sealed)
        .unwrap_err();
    assert!(matches!(error, SealError::WrongKey { .. }));
}

#[test]
fn a_text_of_any_other_shape_than_a_sealed_value_is_malformed() {
    let nonce = STANDARD_NO_PAD.encode([0_u8; 24]);
    let ct = STANDARD_NO_PAD.encode([0_u8; 20]);
    let good = format!("$xchacha20poly1305$k=1${nonce}${ct}");
    assert!(header(&good).is_ok());
    let short_nonce = STANDARD_NO_PAD.encode([0_u8; 12]);
    let short_ct = STANDARD_NO_PAD.encode([0_u8; 15]);
    let huge = "A".repeat(MAX_SEALED_BYTES);
    let bad = [
        format!("x$xchacha20poly1305$k=1${nonce}${ct}"),
        format!("$xchacha20poly1305$k=1${nonce}"),
        format!("$xchacha20poly1305$k=1${nonce}${ct}$more"),
        format!("$aes-128-cbc$k=1${nonce}${ct}"),
        format!("$xchacha20poly1305$k=0${nonce}${ct}"),
        format!("$xchacha20poly1305$k=01${nonce}${ct}"),
        format!("$xchacha20poly1305$k=1000000000${nonce}${ct}"),
        format!("$xchacha20poly1305$k=+1${nonce}${ct}"),
        format!("$xchacha20poly1305$k=1${short_nonce}${ct}"),
        format!("$xchacha20poly1305$k=1${nonce}${short_ct}"),
        format!("$xchacha20poly1305$k=1${nonce}=${ct}"),
        format!("$xchacha20poly1305$k=1${nonce}${ct}="),
        format!("$xchacha20poly1305$k=1${nonce}${huge}"),
    ];
    for value in bad {
        assert_eq!(header(&value).unwrap_err(), SealError::Malformed, "{value}");
    }
}

#[test]
fn errors_never_contain_the_input() {
    let key = key(1, Algorithm::XChaCha20Poly1305);
    let hostile = "line\nbreak <script>alert(1)</script>";
    let inputs = [
        hostile.to_owned(),
        format!("$xchacha20poly1305$k=1${hostile}$AAAA"),
        key.seal(&PLACE, &secret(hostile)).unwrap(),
    ];
    let other = Place {
        column: "refresh_token",
        ..PLACE
    };
    for input in inputs {
        let error = key.open(&other, &input).unwrap_err().to_string();
        assert!(
            !error.contains("script") && !error.contains(&input),
            "{error}"
        );
    }
    let bad_key = DataKey::from_hex(id(1), Algorithm::Aes256Gcm, &secret(hostile)).unwrap_err();
    assert!(!bad_key.to_string().contains("script"));
}

#[test]
fn a_key_id_runs_from_1_to_999999999() {
    assert!(KeyId::new(0).is_err());
    assert!(KeyId::new(999_999_999).is_ok());
    assert!(KeyId::new(1_000_000_000).is_err());
}
