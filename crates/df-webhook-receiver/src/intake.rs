//! What the webhook port and the control plane link share: the routes and the spool. All calls
//! block on file I/O. The route lock is held across a spool write, so a new route list never
//! misses an event that is being written.

use std::io;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};

use df_proto::prost::bytes::Bytes;
use df_proto::webhook::v1::{Event, Header, Route as WireRoute, SpoolRecord};
use tokio::sync::watch;
use ulid::Ulid;

use crate::metrics::{Metrics, Reason};
use crate::routes::{Route, Routes, Scheme};
use crate::spool::{Limits, Spool};
use crate::verify;

/// Why a delivery was not spooled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    UnknownRoute,
    Unauthorized,
    SpoolFailed,
    /// The size limit dropped the delivery at once; counted as dropped already.
    DroppedBySize,
}

pub struct Intake {
    spool: Spool,
    routes: RwLock<Routes>,
    pub(crate) metrics: Arc<Metrics>,
    /// Signals that there may be something new to deliver.
    changes: watch::Sender<()>,
}

impl Intake {
    pub fn open(data: &Path, limits: Limits, metrics: Arc<Metrics>) -> io::Result<Self> {
        std::fs::create_dir_all(data)?;
        Ok(Self {
            spool: Spool::open(data, limits, metrics.clone())?,
            routes: RwLock::new(Routes::load(data)?),
            metrics,
            changes: watch::channel(()).0,
        })
    }

    pub fn spool(&self) -> &Spool {
        &self.spool
    }

    pub(crate) fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }

    fn routes(&self) -> std::sync::RwLockReadGuard<'_, Routes> {
        self.routes.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn serves(&self, plugin: &str) -> bool {
        self.routes().get(plugin).is_some()
    }

    /// Checks a delivery and spools it.
    pub(crate) fn receive(
        &self,
        plugin: &str,
        headers: Vec<Header>,
        body: Bytes,
    ) -> Result<(), Refusal> {
        let routes = self.routes();
        let route = routes.get(plugin).ok_or(Refusal::UnknownRoute)?;
        let event = Event {
            plugin: plugin.to_owned(),
            headers,
            body,
            ..Event::default()
        };
        let record = check(route, event).ok_or(Refusal::Unauthorized)?;
        match self.spool.put(record) {
            Ok(Some(_)) => {}
            Ok(None) => return Err(Refusal::DroppedBySize),
            Err(error) => {
                tracing::warn!(%error, plugin, "spool write failed");
                return Err(Refusal::SpoolFailed);
            }
        }
        self.metrics.accepted();
        self.changes.send_replace(());
        Ok(())
    }

    /// Whether the event waits for delivery: verified, of a plugin with a route.
    pub(crate) fn deliverable(&self, id: Ulid) -> bool {
        self.spool
            .meta(id)
            .is_some_and(|meta| !meta.unverified && self.serves(&meta.plugin))
    }

    /// Replaces the routes with the list of the control plane, then settles the spool: events of
    /// a plugin that is gone are deleted, unverified events are checked now.
    pub(crate) fn apply_routes(&self, list: Vec<WireRoute>) -> io::Result<()> {
        let mut routes = self.routes.write().unwrap_or_else(PoisonError::into_inner);
        routes.replace(list)?;
        for id in self.spool.ids() {
            let Some(meta) = self.spool.meta(id) else {
                continue;
            };
            let Some(route) = routes.get(&meta.plugin) else {
                self.reject(id, Reason::RouteRemoved);
                continue;
            };
            if !meta.unverified {
                continue;
            }
            let Some(record) = self.spool.read(id) else {
                continue;
            };
            match verified(route, record) {
                Some(record) => self.spool.rewrite(id, &record)?,
                None => self.reject(id, Reason::UnverifiedInvalid),
            }
        }
        drop(routes);
        self.changes.send_replace(());
        Ok(())
    }

    /// Deletes a spooled event as rejected.
    pub(crate) fn reject(&self, id: Ulid, reason: Reason) {
        if self.spool.remove(id) {
            self.metrics.rejected(reason);
            tracing::info!(event_id = %id, ?reason, "event rejected");
        }
    }
}

/// The check deferred by [`check`], now that the secret is there.
fn verified(route: &Route, mut record: SpoolRecord) -> Option<SpoolRecord> {
    let secret = route.secret.as_ref()?;
    let event = record.event.as_mut()?;
    match &route.scheme {
        Scheme::HmacSha256 { header, prefix } => {
            let value = value_of(&event.headers, header)?;
            if !verify::signed(value, prefix, &event.body, secret) {
                return None;
            }
        }
        Scheme::StaticCredential { .. } => {
            if !verify::matches_digest(&record.credential_digest, secret) {
                return None;
            }
            event.verified_by_receiver = true;
            record.credential_digest.clear();
        }
    }
    record.unverified = false;
    Some(record)
}

/// The record to spool; `None` if the delivery fails the route's check. Without a secret the
/// check is deferred, and only what cannot pass it later is refused.
fn check(route: &Route, mut event: Event) -> Option<SpoolRecord> {
    let mut record = SpoolRecord {
        unverified: route.secret.is_none(),
        ..SpoolRecord::default()
    };
    match &route.scheme {
        Scheme::HmacSha256 { header, prefix } => {
            let value = value_of(&event.headers, header)?;
            value.trim().strip_prefix(prefix.as_str())?;
            if let Some(secret) = &route.secret
                && !verify::signed(value, prefix, &event.body, secret)
            {
                return None;
            }
        }
        Scheme::StaticCredential { header, format } => {
            let value = value_of(&event.headers, header)?;
            let digest = verify::digest_of(&verify::presented((*format).into(), value)?);
            // The credential never reaches the spool.
            event
                .headers
                .retain(|h| !h.name.eq_ignore_ascii_case(header));
            match &route.secret {
                Some(secret) if verify::matches_digest(&digest, secret) => {
                    event.verified_by_receiver = true;
                }
                Some(_) => return None,
                None => record.credential_digest = digest.into(),
            }
        }
    }
    record.event = Some(event);
    Some(record)
}

/// The first header of that name, as the plugins read it.
pub(crate) fn value_of<'a>(headers: &'a [Header], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

#[cfg(test)]
mod tests;
