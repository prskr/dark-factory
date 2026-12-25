//! Fixtures of the unit tests.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use df_proto::webhook::v1::{
    CredentialFormat, Header, HmacSha256, Route, SignatureScheme, SpoolRecord, StaticCredential,
    signature_scheme,
};
use df_telemetry::testing::Probe;
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P384_SHA384_FIXED_SIGNING, EcdsaKeyPair};

use crate::intake::Intake;
use crate::metrics::Metrics;
use crate::spool::Limits;

/// An [`Intake`] on a temporary data directory.
pub(crate) struct Harness {
    pub(crate) intake: Arc<Intake>,
    pub(crate) probe: Probe,
    pub(crate) dir: tempfile::TempDir,
}

impl Harness {
    /// With `routes` pushed; empty: nothing pushed yet.
    pub(crate) fn new(routes: Vec<Route>) -> Self {
        Self::with_limits(routes, u64::MAX)
    }

    pub(crate) fn with_limits(routes: Vec<Route>, max_bytes: u64) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let probe = Probe::new();
        let intake = open(dir.path(), &probe, max_bytes);
        if !routes.is_empty() {
            intake.apply_routes(routes).unwrap();
        }
        Self { intake, probe, dir }
    }

    /// A new process on the same data directory: route names are known, secrets are not.
    pub(crate) fn restart(self) -> Self {
        let Self { intake, probe, dir } = self;
        drop(intake);
        let intake = open(dir.path(), &probe, u64::MAX);
        Self { intake, probe, dir }
    }

    pub(crate) fn records(&self) -> Vec<SpoolRecord> {
        let spool = self.intake.spool();
        spool
            .ids()
            .into_iter()
            .filter_map(|id| spool.read(id))
            .collect()
    }

    pub(crate) fn accepted(&self) -> f64 {
        self.probe.total(crate::metrics::ACCEPTED, &[])
    }

    pub(crate) fn rejected(&self, reason: &str) -> f64 {
        self.probe
            .total(crate::metrics::REJECTED, &[("reason", reason)])
    }

    /// Whether any file below the data directory holds `needle`.
    pub(crate) fn data_contains(&self, needle: &str) -> bool {
        contains(self.dir.path(), needle.as_bytes())
    }
}

fn contains(path: &Path, needle: &[u8]) -> bool {
    if path.is_dir() {
        return std::fs::read_dir(path)
            .unwrap()
            .any(|entry| contains(&entry.unwrap().path(), needle));
    }
    let bytes = std::fs::read(path).unwrap();
    bytes.windows(needle.len()).any(|window| window == needle)
}

fn open(dir: &Path, probe: &Probe, max_bytes: u64) -> Arc<Intake> {
    let limits = Limits {
        max_age: Duration::from_hours(168),
        max_bytes,
    };
    let metrics = Arc::new(Metrics::new(&probe.meter()));
    Arc::new(Intake::open(dir, limits, metrics).unwrap())
}

fn route(plugin: &str, secret: &str, scheme: signature_scheme::Scheme) -> Route {
    Route {
        plugin: plugin.into(),
        scheme: Some(SignatureScheme {
            scheme: Some(scheme),
        }),
        secret: secret.into(),
    }
}

pub(crate) fn hmac_route(plugin: &str, secret: &str) -> Route {
    let scheme = signature_scheme::Scheme::HmacSha256(HmacSha256 {
        header: "X-Hub-Signature-256".into(),
        prefix: "sha256=".into(),
    });
    route(plugin, secret, scheme)
}

fn static_route(plugin: &str, header: &str, format: CredentialFormat, secret: &str) -> Route {
    let scheme = signature_scheme::Scheme::StaticCredential(StaticCredential {
        header: header.into(),
        format: format.into(),
    });
    route(plugin, secret, scheme)
}

pub(crate) fn raw_route(plugin: &str, header: &str, secret: &str) -> Route {
    static_route(plugin, header, CredentialFormat::Raw, secret)
}

pub(crate) fn basic_route(plugin: &str, credential: &str) -> Route {
    static_route(plugin, "Authorization", CredentialFormat::Basic, credential)
}

pub(crate) fn hex_signature(secret: &str, body: &[u8]) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    hex::encode(ring::hmac::sign(&key, body))
}

/// The signing key of a control plane.
pub(crate) struct ControlPlaneKey {
    key: EcdsaKeyPair,
    pub(crate) public_pem: String,
}

impl ControlPlaneKey {
    pub(crate) fn new() -> Self {
        let pair = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).unwrap();
        let key = EcdsaKeyPair::from_pkcs8(
            &ECDSA_P384_SHA384_FIXED_SIGNING,
            &pair.serialize_der(),
            &SystemRandom::new(),
        )
        .unwrap();
        Self {
            key,
            public_pem: pair.public_key_pem(),
        }
    }

    pub(crate) fn sign(&self, header: &str, claims: &str) -> String {
        let input = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header),
            URL_SAFE_NO_PAD.encode(claims)
        );
        let signature = self
            .key
            .sign(&SystemRandom::new(), input.as_bytes())
            .unwrap();
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature))
    }

    /// A token for the receiver `audience`, valid for five minutes from now.
    pub(crate) fn token(&self, audience: &str) -> String {
        let now = jiff::Timestamp::now().as_second();
        let claims = format!(
            r#"{{"iss":"df","aud":"{audience}","iat":{now},"exp":{}}}"#,
            now + 300
        );
        self.sign(r#"{"alg":"ES384","typ":"JWT"}"#, &claims)
    }
}

/// A correctly formed delivery to the `hmac-sha256` route of `plugin`.
pub(crate) fn deliver(harness: &Harness, plugin: &str, secret: &str, body: &str) {
    let header = Header {
        name: "x-hub-signature-256".into(),
        value: signed_headers(secret, body.as_bytes()),
    };
    harness
        .intake
        .receive(plugin, vec![header], body.to_owned().into())
        .unwrap();
}

/// The value of the signature header of [`hmac_route`].
pub(crate) fn signed_headers(secret: &str, body: &[u8]) -> String {
    format!("sha256={}", hex_signature(secret, body))
}
