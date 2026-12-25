//! Built-in ACME with the TLS-ALPN-01 challenge (RFC 8737), which the webhook port answers
//! itself. Account and certificate are kept in `<data>/acme/<directory>/`, so a restart orders
//! nothing new.

use std::collections::HashMap;
use std::io::{self, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use df_tls::TlsSource;
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, ChallengeType, Identifier, NewAccount,
    NewOrder, OrderStatus, RetryPolicy,
};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use x509_parser::prelude::{FromDer as _, GeneralName, X509Certificate};

use crate::config::{self, Config, Tls};

const ACME_ALPN: &[u8] = b"acme-tls/1";
/// How often the certificate is looked at.
const CHECK: Duration = Duration::from_hours(12);
const FIRST_RETRY: Duration = Duration::from_secs(60);
const MAX_RETRY: Duration = Duration::from_secs(3600);

type Error = Box<dyn std::error::Error + Send + Sync>;

/// Picks the certificate of a handshake: the challenge one for the CA's validation, else the
/// issued one.
#[derive(Debug, Default)]
struct Resolver {
    issued: RwLock<Option<Arc<CertifiedKey>>>,
    challenges: RwLock<HashMap<String, Arc<CertifiedKey>>>,
}

impl ResolvesServerCert for Resolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let validation = hello
            .alpn()
            .is_some_and(|mut offered| offered.any(|protocol| protocol == ACME_ALPN));
        if validation {
            let challenges = self.challenges.read();
            let challenges = challenges.unwrap_or_else(PoisonError::into_inner);
            return challenges.get(hello.server_name()?).cloned();
        }
        let issued = self.issued.read();
        issued.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

pub(crate) struct Acme {
    settings: config::Acme,
    dir: PathBuf,
    resolver: Arc<Resolver>,
}

/// The ACME setup when a port uses it, with the certificate of an earlier run installed.
pub(crate) fn start(config: &Config) -> Result<Option<Acme>, String> {
    let used = [&config.webhook, &config.grpc]
        .iter()
        .any(|port| port.tls == Some(Tls::Acme));
    let Some(settings) = config.acme.clone().filter(|_| used) else {
        return Ok(None);
    };
    // The HTTPS client of the ACME library uses the process's provider.
    // Ignored on purpose: an already installed provider is fine.
    df_tls::ring_provider().install_default().ok();
    let directory = ring::digest::digest(&ring::digest::SHA256, settings.directory.as_bytes());
    let name = hex::encode(directory.as_ref().get(..8).unwrap_or_default());
    let dir = config.data_dir.join("acme").join(name);
    std::fs::create_dir_all(&dir).map_err(|error| format!("dataDir: {error}"))?;
    let acme = Acme {
        settings,
        dir,
        resolver: Arc::default(),
    };
    if acme.certificate_path().exists()
        && let Err(error) = acme.install()
    {
        tracing::warn!(%error, "stored ACME certificate not usable");
    }
    Ok(Some(acme))
}

impl Acme {
    pub(crate) fn source(&self, alpn: &[&[u8]]) -> Result<TlsSource, String> {
        let mut server =
            rustls::ServerConfig::builder_with_provider(Arc::new(df_tls::ring_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|error| error.to_string())?
                .with_no_client_auth()
                .with_cert_resolver(self.resolver.clone());
        server.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
        server.alpn_protocols.push(ACME_ALPN.to_vec());
        Ok(TlsSource::Config(Arc::new(server)))
    }

    /// Orders a certificate when one is due, for as long as the receiver runs.
    pub(crate) fn renew(self) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut retry = FIRST_RETRY;
            loop {
                tokio::time::sleep(self.renew_once(&mut retry).await).await;
            }
        })
    }

    /// Orders if due; how long to wait until the next look.
    async fn renew_once(&self, retry: &mut Duration) -> Duration {
        if !self.due() {
            return CHECK;
        }
        match self.order().await {
            Ok(()) => {
                tracing::info!("ACME certificate installed");
                *retry = FIRST_RETRY;
                CHECK
            }
            Err(error) => {
                tracing::warn!(%error, "ACME order failed");
                let wait = *retry;
                *retry = (wait * 2).min(MAX_RETRY);
                wait
            }
        }
    }

    fn certificate_path(&self) -> PathBuf {
        self.dir.join("certificate.pem")
    }

    /// No certificate yet, one that misses a domain, or less than a third of its life left.
    fn due(&self) -> bool {
        let Ok(pem) = std::fs::read(self.certificate_path()) else {
            return true;
        };
        let Some(Ok(der)) = CertificateDer::pem_slice_iter(&pem).next() else {
            return true;
        };
        let Ok((_, certificate)) = X509Certificate::from_der(&der) else {
            return true;
        };
        let validity = certificate.validity();
        let (from, to) = (
            validity.not_before.timestamp(),
            validity.not_after.timestamp(),
        );
        let left = to - jiff::Timestamp::now().as_second();
        let names = certificate.subject_alternative_name().ok().flatten();
        let covered = self.settings.domains.iter().all(|domain| {
            names.as_ref().is_some_and(|names| {
                names
                    .value
                    .general_names
                    .iter()
                    .any(|name| matches!(name, GeneralName::DNSName(dns) if dns == domain))
            })
        });
        !covered || left < (to - from) / 3
    }

    /// Hands the stored certificate to the resolver.
    fn install(&self) -> Result<(), Error> {
        let chain = std::fs::read(self.certificate_path())?;
        let key = std::fs::read(self.dir.join("key.pem"))?;
        let chain = CertificateDer::pem_slice_iter(&chain).collect::<Result<Vec<_>, _>>()?;
        let key = PrivateKeyDer::from_pem_slice(&key)?;
        let certified = CertifiedKey::from_der(chain, key, &df_tls::ring_provider())?;
        *self
            .resolver
            .issued
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(certified));
        Ok(())
    }

    async fn account(&self) -> Result<Account, Error> {
        let builder = match &self.settings.ca {
            Some(ca) => Account::builder_with_root(ca)?,
            None => Account::builder()?,
        };
        let stored = self.dir.join("account.json");
        match std::fs::read(&stored) {
            Ok(json) => {
                let credentials: AccountCredentials = serde_json::from_slice(&json)?;
                Ok(builder.from_credentials(credentials).await?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let contact = self
                    .settings
                    .contact
                    .as_ref()
                    .map(|c| format!("mailto:{c}"));
                let contact: Vec<&str> = contact.iter().map(String::as_str).collect();
                let new = NewAccount {
                    contact: &contact,
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                };
                let (account, credentials) = builder
                    .create(&new, self.settings.directory.clone(), None)
                    .await?;
                write_private(&stored, &serde_json::to_vec(&credentials)?)?;
                Ok(account)
            }
            Err(error) => Err(error.into()),
        }
    }

    async fn order(&self) -> Result<(), Error> {
        let account = self.account().await?;
        let identifiers: Vec<Identifier> = self
            .settings
            .domains
            .iter()
            .map(|domain| Identifier::Dns(domain.clone()))
            .collect();
        let mut order = account.new_order(&NewOrder::new(&identifiers)).await?;
        let mut authorizations = order.authorizations();
        while let Some(authorization) = authorizations.next().await {
            let mut authorization = authorization?;
            if authorization.status == AuthorizationStatus::Valid {
                continue;
            }
            let mut challenge = authorization
                .challenge(ChallengeType::TlsAlpn01)
                .ok_or("the ACME server offers no tls-alpn-01 challenge")?;
            let domain = challenge.identifier().to_string();
            let certified = challenge_certificate(&domain, challenge.key_authorization().digest())?;
            self.resolver
                .challenges
                .write()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(domain, Arc::new(certified));
            challenge.set_ready().await?;
        }
        let status = order.poll_ready(&RetryPolicy::default()).await?;
        if status != OrderStatus::Ready {
            return Err(format!("the order ended as {status:?}").into());
        }
        let key = order.finalize().await?;
        let chain = order.poll_certificate(&RetryPolicy::default()).await?;
        write_private(&self.dir.join("key.pem"), key.as_bytes())?;
        write_private(&self.certificate_path(), chain.as_bytes())?;
        self.resolver
            .challenges
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.install()
    }
}

/// The self-signed certificate that answers the validation of `domain`.
fn challenge_certificate(domain: &str, digest: impl AsRef<[u8]>) -> Result<CertifiedKey, Error> {
    let mut params = rcgen::CertificateParams::new(vec![domain.to_owned()])?;
    params.custom_extensions = vec![rcgen::CustomExtension::new_acme_identifier(digest.as_ref())];
    let key = rcgen::KeyPair::generate()?;
    let certificate = params.self_signed(&key)?;
    let key = PrivateKeyDer::try_from(key.serialize_der())?;
    // Not `from_der`: it parses the certificate and rejects the critical ACME extension.
    let key = df_tls::ring_provider().key_provider.load_private_key(key)?;
    Ok(CertifiedKey::new(vec![certificate.der().clone()], key))
}

/// Writes a file only the receiver's user can read, replacing it in one step.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests;
