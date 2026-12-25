//! The spool directory: one `SpoolRecord` file per event, named by its ULID, written to a
//! temporary file and renamed into place. The index holds names and sizes; a file's content is
//! read only when something needs it. All calls block on file I/O.

use std::collections::BTreeMap;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use df_proto::prost::Message as _;
use df_proto::webhook::v1::SpoolRecord;
use ulid::{Generator, Ulid};

use crate::metrics::{Limit, Metrics};

/// What bounds the spool (`retention.maxAge`, `retention.maxBytes`).
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_age: Duration,
    pub max_bytes: u64,
}

/// What routing and eviction need to know about an event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meta {
    pub plugin: String,
    pub unverified: bool,
}

#[derive(Debug, Default)]
pub struct Stats {
    pub events: u64,
    pub bytes: u64,
    /// When the oldest event arrived.
    pub oldest: Option<SystemTime>,
}

pub struct Spool {
    dir: PathBuf,
    corrupt: PathBuf,
    limits: Limits,
    metrics: Arc<Metrics>,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    entries: BTreeMap<Ulid, Entry>,
    bytes: u64,
    ids: Generator,
    #[cfg(test)]
    fail_writes: bool,
}

struct Entry {
    size: u64,
    /// `None` until the file was read.
    meta: Option<Meta>,
}

impl Spool {
    /// Opens `<data>/spool`: removes the temporary files of an interrupted write and indexes the
    /// events by file name.
    pub fn open(data: &Path, limits: Limits, metrics: Arc<Metrics>) -> io::Result<Self> {
        let dir = data.join("spool");
        std::fs::create_dir_all(&dir)?;
        let mut inner = Inner::default();
        for file in std::fs::read_dir(&dir)? {
            let file = file?;
            let path = file.path();
            let extension = path.extension().and_then(|e| e.to_str());
            if extension == Some("tmp") {
                std::fs::remove_file(&path)?;
                continue;
            }
            let id = path.file_stem().and_then(|s| s.to_str());
            let Some(Ok(id)) = id.map(str::parse::<Ulid>) else {
                continue;
            };
            if extension == Some("event") {
                let size = file.metadata()?.len();
                inner.bytes += size;
                inner.entries.insert(id, Entry { size, meta: None });
            }
        }
        Ok(Self {
            dir,
            corrupt: data.join("corrupt"),
            limits,
            metrics,
            inner: Mutex::new(inner),
        })
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn path(&self, id: Ulid) -> PathBuf {
        self.dir.join(format!("{id}.event"))
    }

    /// Writes a new event, durable on return. `None`: the limits dropped it at once.
    pub fn put(&self, record: SpoolRecord) -> io::Result<Option<Ulid>> {
        self.put_at(record, SystemTime::now())
    }

    /// [`Self::put`] at the time `now`.
    pub fn put_at(&self, mut record: SpoolRecord, now: SystemTime) -> io::Result<Option<Ulid>> {
        let mut inner = self.inner();
        self.expire_locked(&mut inner, now);
        let id = match inner.ids.generate_from_datetime(now) {
            Ok(id) => id,
            Err(overflow) => overflow.commit_overflow_increment(),
        };
        let event = record.event.get_or_insert_default();
        event.event_id = id.to_string();
        event.received_at = jiff::Timestamp::try_from(now)
            .ok()
            .map(df_proto::time::to_proto);
        let meta = Meta {
            plugin: event.plugin.clone(),
            unverified: record.unverified,
        };
        let size = self.write(&inner, id, &record)?;
        inner.bytes += size;
        inner.entries.insert(
            id,
            Entry {
                size,
                meta: Some(meta),
            },
        );
        self.shrink(&mut inner);
        Ok(inner.entries.contains_key(&id).then_some(id))
    }

    /// Temporary file, fsync, rename, fsync of the directory. Returns the file's size.
    fn write(&self, inner: &Inner, id: Ulid, record: &SpoolRecord) -> io::Result<u64> {
        let bytes = record.encode_to_vec();
        let tmp = self.dir.join(format!("{id}.tmp"));
        let written = (|| {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(&bytes)?;
            #[cfg(test)]
            if inner.fail_writes {
                return Err(io::ErrorKind::StorageFull.into());
            }
            file.sync_all()?;
            std::fs::rename(&tmp, self.path(id))?;
            std::fs::File::open(&self.dir)?.sync_all()
        })();
        #[cfg(not(test))]
        let _ = inner;
        if let Err(error) = written {
            // Ignored on purpose: the write error is the one to report; a leftover temporary
            // file is removed at the next start.
            std::fs::remove_file(&tmp).ok();
            return Err(error);
        }
        Ok(bytes.len() as u64)
    }

    /// The events, oldest first.
    pub fn ids(&self) -> Vec<Ulid> {
        self.inner().entries.keys().copied().collect()
    }

    pub fn meta(&self, id: Ulid) -> Option<Meta> {
        self.meta_locked(&mut self.inner(), id)
    }

    fn meta_locked(&self, inner: &mut Inner, id: Ulid) -> Option<Meta> {
        if let Some(meta) = &inner.entries.get(&id)?.meta {
            return Some(meta.clone());
        }
        let record = self.read_locked(inner, id)?;
        inner.entries.get(&id)?.meta.clone().or_else(|| {
            record.event.map(|event| Meta {
                plugin: event.plugin,
                unverified: record.unverified,
            })
        })
    }

    /// The record of `id`. A file that does not decode moves to `corrupt/` and is counted.
    pub fn read(&self, id: Ulid) -> Option<SpoolRecord> {
        self.read_locked(&mut self.inner(), id)
    }

    fn read_locked(&self, inner: &mut Inner, id: Ulid) -> Option<SpoolRecord> {
        if !inner.entries.contains_key(&id) {
            return None;
        }
        let bytes = match std::fs::read(self.path(id)) {
            Ok(bytes) => bytes,
            Err(error) => {
                // Not proof of a broken file: it stays for the next attempt.
                tracing::warn!(event_id = %id, %error, "spool file not readable");
                return None;
            }
        };
        let record = SpoolRecord::decode(bytes.as_slice())
            .ok()
            .filter(|record| record.event.is_some());
        let Some(record) = record else {
            self.quarantine(inner, id);
            return None;
        };
        if let (Some(entry), Some(event)) = (inner.entries.get_mut(&id), &record.event) {
            entry.meta = Some(Meta {
                plugin: event.plugin.clone(),
                unverified: record.unverified,
            });
        }
        Some(record)
    }

    fn quarantine(&self, inner: &mut Inner, id: Ulid) {
        let moved = std::fs::create_dir_all(&self.corrupt).and_then(|()| {
            std::fs::rename(self.path(id), self.corrupt.join(format!("{id}.event")))
        });
        if let Err(error) = moved {
            tracing::warn!(event_id = %id, %error, "corrupt spool file not moved");
        }
        forget(inner, id);
        self.metrics.dropped(Limit::Corrupt);
        tracing::warn!(event_id = %id, "corrupt spool file set aside");
    }

    /// Replaces the record of `id` the way it was written.
    pub fn rewrite(&self, id: Ulid, record: &SpoolRecord) -> io::Result<()> {
        let mut inner = self.inner();
        if !inner.entries.contains_key(&id) {
            return Ok(());
        }
        let size = self.write(&inner, id, record)?;
        let meta = record.event.as_ref().map(|event| Meta {
            plugin: event.plugin.clone(),
            unverified: record.unverified,
        });
        forget(&mut inner, id);
        inner.bytes += size;
        inner.entries.insert(id, Entry { size, meta });
        Ok(())
    }

    /// Deletes the event; `false` if it was not there.
    pub fn remove(&self, id: Ulid) -> bool {
        self.remove_locked(&mut self.inner(), id)
    }

    fn remove_locked(&self, inner: &mut Inner, id: Ulid) -> bool {
        if !forget(inner, id) {
            return false;
        }
        if let Err(error) = std::fs::remove_file(self.path(id)) {
            tracing::warn!(event_id = %id, %error, "spool file not removed");
        }
        true
    }

    /// Drops the events older than the age limit.
    pub fn expire(&self, now: SystemTime) {
        self.expire_locked(&mut self.inner(), now);
    }

    fn expire_locked(&self, inner: &mut Inner, now: SystemTime) {
        while let Some(&id) = inner.entries.keys().next() {
            let age = now.duration_since(id.datetime()).unwrap_or_default();
            // An ID carries its time in whole milliseconds.
            if age.as_millis() <= self.limits.max_age.as_millis() {
                return;
            }
            self.drop_event(inner, id, Limit::MaxAge);
        }
    }

    /// Drops events until the spool fits: unverified ones first, oldest first.
    fn shrink(&self, inner: &mut Inner) {
        while inner.bytes > self.limits.max_bytes {
            let ids: Vec<Ulid> = inner.entries.keys().copied().collect();
            let unverified = ids
                .iter()
                .find(|id| self.meta_locked(inner, **id).is_some_and(|m| m.unverified));
            let victim = unverified
                .copied()
                .or_else(|| inner.entries.keys().next().copied());
            let Some(victim) = victim else {
                return;
            };
            self.drop_event(inner, victim, Limit::MaxBytes);
        }
    }

    fn drop_event(&self, inner: &mut Inner, id: Ulid, limit: Limit) {
        if self.remove_locked(inner, id) {
            self.metrics.dropped(limit);
            tracing::warn!(event_id = %id, limit = limit.label(), "event dropped");
        }
    }

    pub fn stats(&self) -> Stats {
        let inner = self.inner();
        Stats {
            events: inner.entries.len() as u64,
            bytes: inner.bytes,
            oldest: inner.entries.keys().next().map(Ulid::datetime),
        }
    }

    #[cfg(test)]
    pub(crate) fn fail_writes(&self) {
        self.inner().fail_writes = true;
    }
}

/// Takes `id` out of the index.
fn forget(inner: &mut Inner, id: Ulid) -> bool {
    let Some(entry) = inner.entries.remove(&id) else {
        return false;
    };
    inner.bytes -= entry.size;
    true
}

#[cfg(test)]
mod tests;
