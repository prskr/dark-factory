//! The control plane's side of the webhook receiver (`webhook-receiver` design D10): the signing
//! key of its tokens and the stream the leader holds to it.

mod link;

use std::sync::Arc;

use anyhow::Context as _;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use df_core::{DefaultSecretStore, InstanceConfig, SecretRef, SecretStore, SecretStores};
use df_db::PgPool;
use df_plugins::ForgeRouter;
use df_web::webhook_receiver::ReceiverSettings;
use df_web::webhooks::Webhooks;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P384_SHA384_FIXED_SIGNING, EcdsaKeyPair, KeyPair as _};
use rustls::pki_types::PrivatePkcs8KeyDer;
use rustls::pki_types::pem::PemObject as _;
use secrecy::{ExposeSecret as _, SecretString};

use crate::forge::ForgePlugins;

pub(crate) use link::Link;

/// The secrets of the webhooks, read at startup and never from the cache: the webhook secrets
/// of `plugins`, and with `webhookReceiver` the signing key it returns, which is created if
/// needed so that a bad key stops the start.
pub(crate) async fn startup_secrets(
    cfg: &InstanceConfig,
    plugins: &mut ForgePlugins,
    secrets: &SecretStores,
) -> anyhow::Result<Option<SecretString>> {
    plugins
        .resolve_webhook_secrets(secrets.direct.as_ref())
        .await?;
    let Some(receiver) = &cfg.webhook_receiver else {
        return Ok(None);
    };
    let configured = receiver.signing_key.as_ref().map(|key| &key.reference);
    let key = signing_key(configured, &secrets.default_store, secrets.direct.as_ref()).await?;
    Ok(Some(key))
}

/// What the control plane does with webhooks.
pub(crate) struct Wiring {
    pub(crate) webhooks: Webhooks,
    /// The stream to the receiver; `None` without `webhookReceiver`, which then nothing dials.
    pub(crate) link: Option<Link>,
    /// What the UI shows of the receiver.
    pub(crate) receiver: Option<Arc<ReceiverSettings>>,
}

pub(crate) fn wire(
    cfg: &InstanceConfig,
    key: Option<&SecretString>,
    forge: &Arc<ForgeRouter>,
    pool: &PgPool,
) -> anyhow::Result<Wiring> {
    let webhooks = crate::forge::webhooks(forge, pool, &cfg.plugins);
    let (Some(config), Some(key)) = (&cfg.webhook_receiver, key) else {
        return Ok(Wiring {
            webhooks,
            link: None,
            receiver: None,
        });
    };
    let schemes = crate::forge::receiver_schemes(forge, &cfg.plugins);
    let link = Link::new(
        config,
        &cfg.instance_name,
        key,
        crate::forge::receiver_routes(forge, &schemes),
        webhooks.clone(),
        pool.clone(),
    )?;
    let receiver = ReceiverSettings {
        id: config.id.clone(),
        address: config.address.clone(),
        public_url: config.public_url.clone(),
        retention: config.retention,
        public_key: public_key_pem(&key_pair(key)?),
        routes: schemes,
    };
    Ok(Wiring {
        webhooks,
        link: Some(link),
        receiver: Some(Arc::new(receiver)),
    })
}

/// The PEM private key of the receiver tokens: the operator's key at `configured`, which is only
/// read, or the generated one of the default secret store, created if absent.
async fn signing_key(
    configured: Option<&SecretRef>,
    default_store: &DefaultSecretStore,
    store: &dyn SecretStore,
) -> anyhow::Result<SecretString> {
    let (default, generated) = default_store.webhook_receiver_key();
    let reference = configured.unwrap_or(&generated);
    let context = || format!("cannot use `webhookReceiver.signingKey`: secret `{reference}`");
    let key = if let Some(configured) = configured {
        store.get(configured).await
    } else {
        let fresh = generate().with_context(context)?;
        default.create_if_absent(&generated, &fresh).await
    }
    .with_context(context)?;
    key_pair(&key).with_context(context)?;
    Ok(key)
}

/// A new ES384 private key as PKCS#8 PEM.
pub(crate) fn generate() -> anyhow::Result<SecretString> {
    let der = EcdsaKeyPair::generate_pkcs8(&ECDSA_P384_SHA384_FIXED_SIGNING, &SystemRandom::new())
        .map_err(|_unspecified| anyhow::anyhow!("cannot generate an ES384 key"))?;
    Ok(SecretString::from(pem("PRIVATE KEY", der.as_ref())))
}

fn pem(label: &str, der: &[u8]) -> String {
    let mut pem = format!("-----BEGIN {label}-----\n");
    for (index, c) in STANDARD.encode(der).chars().enumerate() {
        if index > 0 && index % 64 == 0 {
            pem.push('\n');
        }
        pem.push(c);
    }
    pem + "\n-----END " + label + "-----\n"
}

/// The `PUBLIC KEY` the receiver checks the tokens with.
fn public_key_pem(key: &EcdsaKeyPair) -> String {
    // The DER of a P-384 `SubjectPublicKeyInfo` up to the point, which `ring` returns alone.
    const P384_SPKI: [u8; 23] = [
        0x30, 0x76, 0x30, 0x10, 0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x05,
        0x2b, 0x81, 0x04, 0x00, 0x22, 0x03, 0x62, 0x00,
    ];
    let der = [&P384_SPKI[..], key.public_key().as_ref()].concat();
    pem("PUBLIC KEY", &der)
}

fn key_pair(pem: &SecretString) -> anyhow::Result<EcdsaKeyPair> {
    // The errors say nothing about the content of the key.
    let der = PrivatePkcs8KeyDer::from_pem_slice(pem.expose_secret().as_bytes())
        .map_err(|_content| anyhow::anyhow!("not a PKCS#8 PEM private key"))?;
    EcdsaKeyPair::from_pkcs8(
        &ECDSA_P384_SHA384_FIXED_SIGNING,
        der.secret_pkcs8_der(),
        &SystemRandom::new(),
    )
    .map_err(|_rejected| anyhow::anyhow!("not an ECDSA P-384 private key"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use df_core::routing::RoutingTable;
    use df_core::testing::FakeSecretStore;
    use df_core::{GeneratedSecrets, SecretError};

    use super::*;

    fn reference(text: &str) -> SecretRef {
        SecretRef::parse(text).unwrap()
    }

    fn default_store(store: &FakeSecretStore) -> DefaultSecretStore {
        DefaultSecretStore::for_tests(Arc::new(store.clone()), GeneratedSecrets::Kubernetes)
    }

    async fn resolve(
        configured: Option<&SecretRef>,
        store: &FakeSecretStore,
    ) -> anyhow::Result<SecretString> {
        signing_key(configured, &default_store(store), store).await
    }

    struct NoProjects;

    #[async_trait::async_trait]
    impl df_plugins::ProjectDirectory for NoProjects {
        async fn forge_target(
            &self,
            project: &df_core::ProjectId,
        ) -> Result<df_plugins::ForgeTarget, df_core::IntegrationError> {
            Err(df_core::IntegrationError::NotFound(project.to_string()))
        }
    }

    #[tokio::test]
    async fn without_a_configured_receiver_nothing_is_dialled() {
        let cfg = InstanceConfig::from_yaml_str(
            "database: {host: h, database: d, user: u, passwordFile: /p}\n\
             runs: {chatKeepAliveSeconds: 1800}\n\
             sandbox: {runtimeImage: r, issuerName: i, readOnlyDataSizeLimit: 10Gi, \
             gitNetworkTimeoutSeconds: 1800, sharedDirSizeLimit: 1Gi, sidecarDefaultResources: {}}\n",
        )
        .unwrap();
        let forge = Arc::new(ForgeRouter::new(
            Arc::new(NoProjects),
            RoutingTable::default(),
            BTreeMap::new(),
        ));
        let pool = PgPool::connect_lazy("postgres://localhost/unused").unwrap();
        let key = generate().unwrap();

        let wiring = wire(&cfg, Some(&key), &forge, &pool).unwrap();

        assert!(wiring.link.is_none() && wiring.receiver.is_none());
    }

    #[tokio::test]
    async fn first_start_without_configuration_creates_the_key_once() {
        let store = FakeSecretStore::new();

        let first = resolve(None, &store).await.unwrap();
        let second = resolve(None, &store).await.unwrap();

        let [(created, value)] = store.created().try_into().unwrap();
        assert_eq!(created, reference("k8s://df-webhook-receiver-key/key"));
        assert_eq!(first.expose_secret(), value.expose_secret());
        assert_eq!(second.expose_secret(), value.expose_secret());
        assert!(key_pair(&first).is_ok(), "an ES384 private key");
    }

    #[tokio::test]
    async fn an_operator_managed_key_is_only_read() {
        let store = FakeSecretStore::new();
        let configured = reference("bao://kv/df#receiver-key");
        let generated = resolve(None, &FakeSecretStore::new()).await.unwrap();
        store.insert(&configured, generated.expose_secret());

        let key = resolve(Some(&configured), &store).await.unwrap();

        assert_eq!(key.expose_secret(), generated.expose_secret());
        assert!(store.created().is_empty());
    }

    #[tokio::test]
    async fn a_key_that_cannot_be_used_fails_naming_setting_and_reference() {
        let configured = reference("bao://kv/df#receiver-key");
        let missing = FakeSecretStore::new();
        let refused = FakeSecretStore::new();
        refused.insert_error(&configured, SecretError::Backend("forbidden".into()));
        let garbage = FakeSecretStore::new();
        garbage.insert(&configured, "not a key");

        for (case, store) in [
            ("missing", missing),
            ("refused", refused),
            ("no key", garbage),
        ] {
            let error = resolve(Some(&configured), &store).await.unwrap_err();
            let message = format!("{error:#}");
            assert!(
                message.contains("webhookReceiver.signingKey")
                    && message.contains("bao://kv/df#receiver-key"),
                "{case}: {message}"
            );
            assert!(store.created().is_empty(), "{case}");
        }
    }
}
