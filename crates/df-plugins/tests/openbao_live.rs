//! The `OpenBao` plugin against a real `OpenBao`. Ignored by default; run with
//! `cargo nextest run -p df-plugins --test openbao_live --run-ignored only` (or
//! `cargo test -p df-plugins --test openbao_live -- --ignored`) and these variables:
//!
//! - `BAO_ADDR`: the address of the server, e.g. `http://127.0.0.1:8200`
//! - `BAO_TOKEN`: a token that may use the KV version 2 mount `secret` (the root token of
//!   `bao server -dev`)
//!
//! A development server in a container:
//! `docker run -d -p 127.0.0.1:8200:8200 -e BAO_DEV_ROOT_TOKEN_ID=root openbao/openbao server -dev -dev-listen-address=0.0.0.0:8200`.
//! Each run writes below `secret/df-live-<id>` and removes its values at the end.

#![expect(clippy::unwrap_used, reason = "assertions of an integration test file")]

mod common;

use std::collections::BTreeMap;
use std::path::PathBuf;

use common::var;
use df_core::config::SecretStorePluginConfig;
use df_core::{SecretError, SecretRef, SecretStore};
use df_plugins::{PluginEngine, PluginSecretStore};
use secrecy::{ExposeSecret, SecretString};

fn r(text: &str) -> SecretRef {
    SecretRef::parse(text).unwrap()
}

#[tokio::test]
#[ignore = "needs an OpenBao server, see the module docs"]
async fn the_four_operations_work_against_a_real_openbao() -> anyhow::Result<()> {
    let config = SecretStorePluginConfig {
        path: PathBuf::from("/secret-stores/openbao/plugin.wasm"),
        scheme: "bao".into(),
        settings: BTreeMap::from([
            ("base-url".to_owned(), var("BAO_ADDR")?),
            ("auth-method".to_owned(), "token".to_owned()),
            ("token".to_owned(), var("BAO_TOKEN")?),
        ]),
        settings_dir: None,
        setting_files: BTreeMap::new(),
        extra_hosts: Vec::new(),
        call_timeout_seconds: 30,
        memory_mib: 64,
    };
    let store = PluginSecretStore::from_bytes(
        &PluginEngine::new()?,
        "openbao",
        &common::openbao(),
        &config,
    )?;
    let reference = r(&format!("bao://secret/df-live-{}/webhook", uuid_like()));
    let text = |value: SecretString| value.expose_secret().to_owned();

    assert!(matches!(
        store.get(&reference).await,
        Err(SecretError::NotFound(_))
    ));
    assert!(matches!(
        store.replace(&reference, &SecretString::from("x")).await,
        Err(SecretError::NotFound(_))
    ));

    // The first value wins, however often it is created.
    let first = store
        .create_if_absent(&reference, &SecretString::from("one"))
        .await?;
    let second = store
        .create_if_absent(&reference, &SecretString::from("two"))
        .await?;
    assert_eq!((text(first), text(second)), ("one".into(), "one".into()));

    store
        .replace(&reference, &SecretString::from("three"))
        .await?;
    assert_eq!(text(store.get(&reference).await?), "three");

    // Deleting the last field leaves an empty version: the field is gone, and a create works.
    store.delete(&reference).await?;
    store.delete(&reference).await?;
    assert!(matches!(
        store.get(&reference).await,
        Err(SecretError::NotFound(_))
    ));
    let again = store
        .create_if_absent(&reference, &SecretString::from("four"))
        .await?;
    assert_eq!(text(again), "four");
    store.delete(&reference).await?;
    Ok(())
}

/// A unique suffix without a dependency: the clock's nanoseconds.
fn uuid_like() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}
