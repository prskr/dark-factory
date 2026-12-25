use std::sync::Arc;
use std::time::{Duration, SystemTime};

use df_proto::webhook::v1::{Event, SpoolRecord};
use df_telemetry::testing::Probe;

use super::*;

const DAY: Duration = Duration::from_hours(24);

struct Fixture {
    dir: tempfile::TempDir,
    probe: Probe,
    metrics: Arc<Metrics>,
}

impl Fixture {
    fn new() -> Self {
        let probe = Probe::new();
        let metrics = Arc::new(Metrics::new(&probe.meter()));
        Self {
            dir: tempfile::tempdir().unwrap(),
            probe,
            metrics,
        }
    }

    fn open(&self, max_bytes: u64) -> Spool {
        let limits = Limits {
            max_age: 7 * DAY,
            max_bytes,
        };
        Spool::open(self.dir.path(), limits, self.metrics.clone()).unwrap()
    }

    fn files(&self, sub: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.path().join(sub))
            .into_iter()
            .flatten()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn dropped(&self, limit: &str) -> f64 {
        self.probe
            .total("df.webhook_receiver.events.dropped", &[("limit", limit)])
    }
}

fn record(body: &str, unverified: bool) -> SpoolRecord {
    SpoolRecord {
        event: Some(Event {
            plugin: "github".into(),
            body: body.to_owned().into(),
            ..Event::default()
        }),
        unverified,
        ..SpoolRecord::default()
    }
}

fn body(spool: &Spool, id: Ulid) -> String {
    let event = spool.read(id).unwrap().event.unwrap();
    String::from_utf8(event.body.to_vec()).unwrap()
}

fn bodies(spool: &Spool) -> Vec<String> {
    spool.ids().into_iter().map(|id| body(spool, id)).collect()
}

/// The size of one spool file of a one-character body.
fn one_size() -> u64 {
    let fixture = Fixture::new();
    let spool = fixture.open(u64::MAX);
    spool.put(record("a", false)).unwrap();
    spool.stats().bytes
}

#[test]
fn an_event_is_one_file_named_by_its_ulid_and_reads_back_after_a_restart() {
    let fixture = Fixture::new();
    let id = fixture
        .open(u64::MAX)
        .put(record("hello", false))
        .unwrap()
        .unwrap();

    assert_eq!(fixture.files("spool"), [format!("{id}.event")]);
    let spool = fixture.open(u64::MAX);
    let event = spool.read(id).unwrap().event.unwrap();
    assert_eq!(event.event_id, id.to_string());
    assert_eq!(event.body, "hello".as_bytes());
    assert!(event.received_at.is_some());
    assert_eq!(spool.stats().events, 1);
    let meta = spool.meta(id).unwrap();
    assert_eq!((meta.plugin.as_str(), meta.unverified), ("github", false));
}

#[test]
fn a_record_without_newer_fields_and_with_unknown_ones_reads_back() {
    let fixture = Fixture::new();
    let id = Ulid::from_parts(1, 1);
    let mut bytes = SpoolRecord {
        event: Some(Event {
            event_id: id.to_string(),
            plugin: "github".into(),
            ..Event::default()
        }),
        ..SpoolRecord::default()
    }
    .encode_to_vec();
    bytes.extend([0x78, 0x01]); // field 15, unknown to this version
    std::fs::create_dir_all(fixture.dir.path().join("spool")).unwrap();
    std::fs::write(fixture.dir.path().join(format!("spool/{id}.event")), bytes).unwrap();

    let read = fixture.open(u64::MAX).read(id).unwrap();

    assert!(!read.unverified && read.credential_digest.is_empty());
}

#[test]
fn a_temporary_file_of_a_crash_is_removed_at_start_and_is_no_event() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(fixture.dir.path().join("spool")).unwrap();
    let tmp = format!("spool/{}.tmp", Ulid::from_parts(1, 1));
    std::fs::write(fixture.dir.path().join(tmp), "half").unwrap();

    let spool = fixture.open(u64::MAX);

    assert!(spool.ids().is_empty());
    assert!(fixture.files("spool").is_empty());
}

#[test]
fn a_failed_write_leaves_no_partial_file() {
    let fixture = Fixture::new();
    let spool = fixture.open(u64::MAX);
    spool.fail_writes();

    let error = spool.put(record("hello", false)).unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::StorageFull);
    assert!(fixture.files("spool").is_empty());
    assert_eq!(spool.stats().events, 0);
}

#[test]
fn the_size_limit_drops_unverified_events_first_then_the_oldest() {
    let fixture = Fixture::new();
    let spool = fixture.open(3 * one_size() + 2);
    spool.put(record("a", false)).unwrap().unwrap();
    spool.put(record("b", true)).unwrap().unwrap();
    spool.put(record("c", false)).unwrap().unwrap();

    spool.put(record("d", false)).unwrap().unwrap();
    assert_eq!(
        bodies(&spool),
        ["a", "c", "d"],
        "the unverified one goes first"
    );

    spool.put(record("e", false)).unwrap().unwrap();
    assert_eq!(bodies(&spool), ["c", "d", "e"], "then the oldest");

    let flood = spool.put(record("f", true)).unwrap();
    assert_eq!(
        flood, None,
        "an unverified flood does not push out verified events"
    );
    assert_eq!(bodies(&spool), ["c", "d", "e"]);
    assert_eq!(fixture.dropped("maxBytes"), 3.0);
    assert_eq!(fixture.files("spool").len(), 3);
}

#[test]
fn the_size_limit_applies_to_events_found_at_start() {
    let fixture = Fixture::new();
    {
        let spool = fixture.open(u64::MAX);
        spool.put(record("a", false)).unwrap();
        spool.put(record("b", true)).unwrap();
    }
    let spool = fixture.open(2 * one_size() + 2);

    spool.put(record("c", false)).unwrap().unwrap();

    // A reopened spool's IDs may sort before older ones of the same millisecond.
    let mut kept = bodies(&spool);
    kept.sort();
    assert_eq!(kept, ["a", "c"]);
}

#[test]
fn events_older_than_the_age_limit_are_dropped_on_expiry_and_on_a_write() {
    let fixture = Fixture::new();
    let spool = fixture.open(u64::MAX);
    let start = SystemTime::now();
    spool.put_at(record("a", false), start).unwrap();
    spool.put_at(record("b", false), start + DAY).unwrap();

    spool.expire(start + 7 * DAY);
    assert_eq!(bodies(&spool), ["a", "b"], "not older than the limit yet");
    spool.expire(start + 7 * DAY + Duration::from_secs(1));
    assert_eq!(bodies(&spool), ["b"]);

    spool.put_at(record("c", false), start + 9 * DAY).unwrap();
    assert_eq!(bodies(&spool), ["c"]);
    assert_eq!(fixture.dropped("maxAge"), 2.0);
}

#[test]
fn a_corrupt_file_moves_to_corrupt_and_does_not_block_the_queue() {
    let fixture = Fixture::new();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap();
    let bad = Ulid::from_parts(u64::try_from(now.as_millis()).unwrap(), 1);
    std::fs::create_dir_all(fixture.dir.path().join("spool")).unwrap();
    let path = fixture.dir.path().join(format!("spool/{bad}.event"));
    std::fs::write(path, [0xff, 0xff, 0xff]).unwrap();
    let spool = fixture.open(u64::MAX);
    let good = spool.put(record("a", false)).unwrap().unwrap();

    assert_eq!(spool.read(bad), None);

    assert_eq!(spool.ids(), [good]);
    assert_eq!(fixture.files("corrupt"), [format!("{bad}.event")]);
    assert_eq!(fixture.dropped("corrupt"), 1.0);
}

#[test]
fn events_of_one_millisecond_keep_their_order() {
    let fixture = Fixture::new();
    let spool = fixture.open(u64::MAX);
    let now = SystemTime::now();

    let ids: Vec<Ulid> = (0..50)
        .map(|_| spool.put_at(record("a", false), now).unwrap().unwrap())
        .collect();

    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]), "{ids:?}");
    assert_eq!(spool.ids(), ids);
}

#[test]
fn a_rewrite_replaces_the_record_and_remove_deletes_the_file() {
    let fixture = Fixture::new();
    let spool = fixture.open(u64::MAX);
    let id = spool.put(record("a", true)).unwrap().unwrap();
    let mut verified = spool.read(id).unwrap();
    verified.unverified = false;

    spool.rewrite(id, &verified).unwrap();
    assert!(!spool.meta(id).unwrap().unverified);
    assert!(!fixture.open(u64::MAX).read(id).unwrap().unverified);

    assert!(spool.remove(id));
    assert!(!spool.remove(id));
    assert!(fixture.files("spool").is_empty());
    assert_eq!(spool.stats().bytes, 0);
}
