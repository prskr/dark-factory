//! The streamed zip archive (design D11, "Streaming"): the `zip` crate's writer is synchronous
//! and needs no seek when built with `ZipWriter::new_stream`, so it runs on a blocking thread
//! and forwards its output through a bounded channel. A full channel applies backpressure: a
//! slow client slows the export instead of growing the memory use, which stays independent of
//! the transcript size; a client that accepts no bytes for the stall timeout aborts the export
//! like a failed renewal (design D11). The async producer reads the content pages and asks the writer for one
//! entry at a time; an abort drops the writer without its central directory, so the download is
//! visibly broken, never a valid but incomplete archive.

use std::io::Write;

use axum::body::Bytes;
use df_db::task_export::{ExportAdmission, FORMAT_NAME, FORMAT_VERSION};
use jiff::Timestamp;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::SendTimeoutError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::conversation;
use super::{ExportHooks, FirstPageHold};

/// The transcript items of one read page (design D11).
pub(crate) const PAGE_SIZE: i64 = 1000;
/// The bounded channels between the producer, the blocking writer and the client.
pub(crate) const WORK_CAPACITY: usize = 2;
pub(crate) const BODY_CAPACITY: usize = 4;

/// A step of the archive the producer asks the blocking writer to write.
pub(crate) enum Work {
    /// Start the zip entry `name`; the previous entry ends with it.
    Entry(String),
    /// Append bytes to the current entry.
    Chunk(Bytes),
    /// Write the central directory and end the archive.
    Finish,
    /// Stop without the central directory: the download is visibly broken.
    Abort,
}

/// The error that ends an export. The body stream yields it, so the download breaks visibly
/// (design D11, "Consistency").
#[derive(Debug, thiserror::Error)]
pub(crate) enum ExportError {
    #[error(transparent)]
    Db(#[from] df_db::DbError),
    #[error(transparent)]
    Zip(#[from] zip::result::ZipError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("the export was aborted")]
    Aborted,
    #[error("{0}")]
    Content(String),
}

/// A `std::io::Write` that forwards every buffer into a bounded channel, the inner writer of
/// `ZipWriter::new_stream`. It never seeks; a send to a closed channel (the client went away)
/// fails the write with `BrokenPipe`, which stops the archive without its central directory. A
/// send that outlasts `stall_timeout` fails with `TimedOut`: the client accepts no bytes, and
/// the export aborts like a failed renewal (design D11). Once `discarded` is set, writes are
/// acknowledged but not sent: dropping the writer then finalizes into the void, so an aborted
/// download stays without its central directory — visibly broken, never a valid but incomplete
/// archive (design D11; `ZipWriter`'s Drop would otherwise finalize it).
pub(crate) struct ChannelWriter {
    tx: mpsc::Sender<Result<Bytes, ExportError>>,
    stall_timeout: std::time::Duration,
    /// Set when a send timed out: the client stalls and cannot receive the final error either.
    stalled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Set when the export aborted: further writes are discarded instead of sent.
    discarded: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Test seam ([`ExportHooks::send_gate`]): waited on before every send, so a test holds the
    /// writer with no send in flight and no stall timer running.
    send_gate: Option<tokio::sync::watch::Receiver<bool>>,
}

impl ChannelWriter {
    pub(crate) fn new(
        tx: mpsc::Sender<Result<Bytes, ExportError>>,
        stall_timeout: std::time::Duration,
        stalled: std::sync::Arc<std::sync::atomic::AtomicBool>,
        discarded: std::sync::Arc<std::sync::atomic::AtomicBool>,
        send_gate: Option<tokio::sync::watch::Receiver<bool>>,
    ) -> Self {
        Self {
            tx,
            stall_timeout,
            stalled,
            discarded,
            send_gate,
        }
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.discarded.load(std::sync::atomic::Ordering::Relaxed) {
            // The export aborted: acknowledge the bytes without sending them, so dropping the
            // writer finalizes into the void instead of into the download.
            return Ok(buf.len());
        }
        // Test seam: wait for the gate before the send, so no stall timer runs while the test
        // holds the writer. The sender being gone means the test is over; send anyway.
        if let Some(gate) = &mut self.send_gate {
            let _opened = tokio::runtime::Handle::current().block_on(gate.wait_for(|open| *open));
        }
        // `block_on` on the runtime handle: the zip writer runs on a `spawn_blocking` thread,
        // never inside the async runtime, and the timed send needs the runtime's timer.
        let chunk = Ok(Bytes::copy_from_slice(buf));
        match tokio::runtime::Handle::current()
            .block_on(self.tx.send_timeout(chunk, self.stall_timeout))
        {
            Ok(()) => Ok(buf.len()),
            Err(SendTimeoutError::Timeout(_)) => {
                self.stalled
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the client accepts no bytes",
                ))
            }
            Err(SendTimeoutError::Closed(_)) => Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the download ended",
            )),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The blocking writer of the archive: writes the steps of `work_rx` into a streaming
/// `ZipWriter` over the body channel. `Finish` writes the central directory; `Abort` and a
/// closed work channel drop the writer without it and yield an error into the body, so the
/// download breaks visibly. Runs on a `spawn_blocking` thread. `send_gate` is the test seam
/// ([`ExportHooks::send_gate`]).
pub(crate) fn write_archive(
    mut work_rx: mpsc::Receiver<Work>,
    body_tx: mpsc::Sender<Result<Bytes, ExportError>>,
    stall_timeout: std::time::Duration,
    send_gate: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<(), ExportError> {
    let stalled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let discarded = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let result = write_steps(
        &mut work_rx,
        &body_tx,
        stall_timeout,
        stalled.clone(),
        discarded,
        send_gate,
    );
    if let Err(error) = &result {
        // The body ends with an error: the download is visibly broken. A stalled client cannot
        // receive the error either; its stream ends without the central directory all the same.
        if !stalled.load(std::sync::atomic::Ordering::Relaxed) {
            let _sent = tokio::runtime::Handle::current().block_on(
                body_tx.send_timeout(Err(ExportError::Content(error.to_string())), stall_timeout),
            );
        }
    }
    result
}

fn write_steps(
    work_rx: &mut mpsc::Receiver<Work>,
    body_tx: &mpsc::Sender<Result<Bytes, ExportError>>,
    stall_timeout: std::time::Duration,
    stalled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    discarded: std::sync::Arc<std::sync::atomic::AtomicBool>,
    send_gate: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<(), ExportError> {
    let mut zip = ZipWriter::new_stream(ChannelWriter::new(
        body_tx.clone(),
        stall_timeout,
        stalled,
        discarded.clone(),
        send_gate,
    ));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    match write_entries(&mut zip, work_rx, options) {
        Ok(()) => zip.finish().map_err(ExportError::from).map(|_| ()),
        Err(error) => {
            // Discard the writer's output from here on: dropping it must not finalize the
            // archive into the download — an aborted download stays without its central
            // directory, visibly broken, never a valid but incomplete archive (design D11).
            discarded.store(true, std::sync::atomic::Ordering::Relaxed);
            Err(error)
        }
    }
}

/// Writes the entries until the producer sends `Finish`; an abort, a closed work channel or a
/// write error ends the loop with an error.
fn write_entries(
    zip: &mut ZipWriter<zip::write::StreamWriter<ChannelWriter>>,
    work_rx: &mut mpsc::Receiver<Work>,
    options: SimpleFileOptions,
) -> Result<(), ExportError> {
    loop {
        match work_rx.blocking_recv() {
            Some(Work::Entry(name)) => zip.start_file(name, options)?,
            Some(Work::Chunk(bytes)) => zip.write_all(&bytes)?,
            Some(Work::Finish) => return Ok(()),
            Some(Work::Abort) | None => return Err(ExportError::Aborted),
        }
    }
}

/// `manifest.json` (design D11, "Layout"): the format name and version, the export time and
/// exporting board member, and the task fields the admission read.
#[derive(serde::Serialize)]
struct ManifestFile<'a> {
    format: &'static str,
    version: u32,
    exported_at: Timestamp,
    exported_by: &'a str,
    task: TaskFile<'a>,
    runs: Vec<RunFile<'a>>,
}

#[derive(serde::Serialize)]
struct TaskFile<'a> {
    key: &'a str,
    kind: &'a str,
    title: &'a str,
    description: &'a str,
    persona: &'a str,
    project: &'a str,
    status: &'a str,
    created_at: Timestamp,
    closed_at: Option<Timestamp>,
    parent_key: Option<&'a str>,
    pr_url: Option<&'a str>,
}

#[derive(serde::Serialize)]
struct RunFile<'a> {
    number: i64,
    outcome: Option<&'a str>,
    started_at: Timestamp,
    ended_at: Option<Timestamp>,
    usage: Vec<UsageFile<'a>>,
}

#[derive(serde::Serialize)]
struct UsageFile<'a> {
    model: &'a str,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
}

/// One line of `transcript.jsonl` (design D11): the item columns and the stored canonical JSON
/// payload unchanged.
#[derive(serde::Serialize)]
struct JsonlLine<'a> {
    id: i64,
    run_number: i64,
    turn_id: &'a str,
    revision: i64,
    kind: &'a str,
    state: &'a str,
    occurred_at: Timestamp,
    schema_version: i32,
    payload: &'a serde_json::Value,
}

/// Sends one step to the writer; a closed channel means the download ended.
async fn send(work_tx: &mpsc::Sender<Work>, work: Work) -> Result<(), ExportError> {
    work_tx
        .send(work)
        .await
        .map_err(|_closed| ExportError::Content("the download ended".into()))
}

/// Produces the archive of the admitted export: asks the writer for `manifest.json`,
/// `transcript.jsonl` (pages of [`PAGE_SIZE`] items by id up to the bound, each in its current
/// state), `conversation.md`, the artifacts and the blobs, then `Finish`. Any missing content
/// aborts the export ([`Work::Abort`]), so the archive never opens incomplete. Returns the
/// error that aborted it. `hooks` are the test seams ([`ExportHooks`]).
pub(crate) async fn produce(
    pool: &df_db::PgPool,
    admission: &ExportAdmission,
    exported_by: &str,
    exported_at: Timestamp,
    persona: &str,
    work_tx: mpsc::Sender<Work>,
    hooks: &ExportHooks,
) -> Result<(), ExportError> {
    let result = produce_steps(
        pool,
        admission,
        exported_by,
        exported_at,
        persona,
        &work_tx,
        hooks,
    )
    .await;
    if let Err(error) = &result {
        tracing::warn!(%error, key = %admission.key, "export aborted");
        let _sent = work_tx.send(Work::Abort).await;
    }
    result
}

async fn produce_steps(
    pool: &df_db::PgPool,
    admission: &ExportAdmission,
    exported_by: &str,
    exported_at: Timestamp,
    persona: &str,
    work_tx: &mpsc::Sender<Work>,
    hooks: &ExportHooks,
) -> Result<(), ExportError> {
    let key = admission.key.to_string();
    write_manifest(admission, exported_by, exported_at, &key, work_tx).await?;
    let mut hashes = std::collections::HashSet::new();
    write_transcript(
        pool,
        admission,
        &key,
        work_tx,
        &mut hashes,
        hooks.first_page_hold.as_deref(),
    )
    .await?;
    write_conversation(pool, admission, &key, persona, work_tx).await?;
    write_artifacts(pool, admission, &key, work_tx).await?;
    write_blobs(pool, admission, &key, work_tx, hashes).await?;
    send(work_tx, Work::Finish).await
}

/// `manifest.json`: the data the admission read, so a deletion after it leaves the manifest
/// intact (design D11, "Admission").
async fn write_manifest(
    admission: &ExportAdmission,
    exported_by: &str,
    exported_at: Timestamp,
    key: &str,
    work_tx: &mpsc::Sender<Work>,
) -> Result<(), ExportError> {
    let manifest = ManifestFile {
        format: FORMAT_NAME,
        version: FORMAT_VERSION,
        exported_at,
        exported_by,
        task: TaskFile {
            key: &admission.manifest.key,
            kind: &admission.manifest.kind,
            title: &admission.manifest.title,
            description: &admission.manifest.description,
            persona: &admission.manifest.persona,
            project: &admission.manifest.project,
            status: &admission.manifest.status,
            created_at: admission.manifest.created_at,
            closed_at: admission.manifest.closed_at,
            parent_key: admission.manifest.parent_key.as_deref(),
            pr_url: admission.manifest.pr_url.as_deref(),
        },
        runs: admission
            .manifest
            .runs
            .iter()
            .map(|run| RunFile {
                number: run.number,
                outcome: run.outcome.as_deref(),
                started_at: run.started_at,
                ended_at: run.ended_at,
                usage: run
                    .usage
                    .iter()
                    .map(|u| UsageFile {
                        model: &u.model,
                        input_tokens: u.input_tokens,
                        output_tokens: u.output_tokens,
                        cache_read_tokens: u.cache_read_tokens,
                        cache_write_tokens: u.cache_write_tokens,
                    })
                    .collect(),
            })
            .collect(),
    };
    send(work_tx, Work::Entry(format!("{key}/manifest.json"))).await?;
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(df_db::DbError::from)?;
    send(work_tx, Work::Chunk(Bytes::from(bytes))).await
}

/// `transcript.jsonl`: every item with an id up to the bound, in id order, each in its state
/// when read; items added after the admission have a higher id and stay out. Collects the blob
/// hashes of the written payloads into `hashes`. `first_page_hold` is the test seam that holds
/// the producer after its first page is read, before its chunks are sent.
async fn write_transcript(
    pool: &df_db::PgPool,
    admission: &ExportAdmission,
    key: &str,
    work_tx: &mpsc::Sender<Work>,
    hashes: &mut std::collections::HashSet<String>,
    first_page_hold: Option<&FirstPageHold>,
) -> Result<(), ExportError> {
    send(work_tx, Work::Entry(format!("{key}/transcript.jsonl"))).await?;
    let mut after = 0;
    let mut first_page = true;
    loop {
        let page = df_db::task_export::export_items_page(
            pool,
            admission.task_id,
            after,
            admission.item_bound,
            PAGE_SIZE,
        )
        .await?;
        let Some(last) = page.last() else { break };
        if first_page {
            first_page = false;
            if let Some(hold) = first_page_hold {
                hold.wait().await;
            }
        }
        for item in &page {
            collect_hashes(&item.payload, hashes);
            let line = JsonlLine {
                id: item.id,
                run_number: item.run_number,
                turn_id: &item.turn_id,
                revision: item.revision,
                kind: &item.kind,
                state: &item.state,
                occurred_at: item.occurred_at,
                schema_version: item.schema_version,
                payload: &item.payload,
            };
            let mut line = serde_json::to_string(&line).map_err(df_db::DbError::from)?;
            line.push('\n');
            send(work_tx, Work::Chunk(Bytes::from(line))).await?;
        }
        after = last.id;
        if i64::try_from(page.len()).unwrap_or(i64::MAX) < PAGE_SIZE {
            break;
        }
    }
    Ok(())
}

/// `conversation.md`: the user and agent message items, rendered page by page so the memory
/// use stays bounded.
async fn write_conversation(
    pool: &df_db::PgPool,
    admission: &ExportAdmission,
    key: &str,
    persona: &str,
    work_tx: &mpsc::Sender<Work>,
) -> Result<(), ExportError> {
    send(work_tx, Work::Entry(format!("{key}/conversation.md"))).await?;
    let mut renderer = conversation::Renderer::new(persona);
    let mut after = 0;
    loop {
        let page = df_db::task_export::export_message_items_page(
            pool,
            admission.task_id,
            after,
            admission.item_bound,
            PAGE_SIZE,
        )
        .await?;
        let Some(last) = page.last() else { break };
        let mut markdown = String::new();
        renderer.push(&page, &mut markdown);
        if !markdown.is_empty() {
            send(work_tx, Work::Chunk(Bytes::from(markdown))).await?;
        }
        after = last.id;
        if i64::try_from(page.len()).unwrap_or(i64::MAX) < PAGE_SIZE {
            break;
        }
    }
    Ok(())
}

/// The artifacts of the admission's list; content gone meanwhile aborts the export (D13).
async fn write_artifacts(
    pool: &df_db::PgPool,
    admission: &ExportAdmission,
    key: &str,
    work_tx: &mpsc::Sender<Work>,
) -> Result<(), ExportError> {
    for artifact in &admission.artifacts {
        let content =
            df_db::task_export::read_export_artifact(pool, admission.task_id, artifact).await?;
        send(
            work_tx,
            Work::Entry(format!("{key}/artifacts/{}", artifact.name)),
        )
        .await?;
        send(work_tx, Work::Chunk(Bytes::from(content))).await?;
    }
    Ok(())
}

/// The blobs: the union of the task's `blob_refs` and the hashes in the written payloads, so a
/// reference the backfill skipped is still checked (design D11). A missing blob aborts.
async fn write_blobs(
    pool: &df_db::PgPool,
    admission: &ExportAdmission,
    key: &str,
    work_tx: &mpsc::Sender<Work>,
    hashes: std::collections::HashSet<String>,
) -> Result<(), ExportError> {
    let mut all: Vec<String> =
        df_db::task_export::export_blob_hashes(pool, admission.task_id).await?;
    all.extend(hashes);
    all.sort();
    all.dedup();
    let blobs = df_db::blobs::TranscriptBlobs::new(pool.clone());
    for sha256 in all {
        let blob = blobs
            .get(&sha256)
            .await?
            .ok_or_else(|| ExportError::Content(format!("the blob {sha256} is missing")))?;
        send(work_tx, Work::Entry(format!("{key}/blobs/{sha256}"))).await?;
        send(work_tx, Work::Chunk(Bytes::from(blob.data))).await?;
    }
    Ok(())
}

/// Collects the `sha256` string members of a payload at any depth, the same JSON path as the
/// `blob_refs` backfill (design D6, D11).
fn collect_hashes(value: &serde_json::Value, out: &mut std::collections::HashSet<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map {
                if key == "sha256"
                    && let serde_json::Value::String(hash) = value
                {
                    out.insert(hash.clone());
                }
                collect_hashes(value, out);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_hashes(item, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipArchive, ZipWriter};

    use super::ChannelWriter;

    /// The streaming writer API of `zip` 9 (`task-retention` 6.1): `ZipWriter::new_stream`
    /// writes a complete archive to a writer that never seeks, here the [`ChannelWriter`].
    #[tokio::test]
    async fn the_streaming_writer_writes_a_complete_archive_to_a_non_seekable_writer() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        let written = tokio::task::spawn_blocking(move || {
            let mut zip = ZipWriter::new_stream(ChannelWriter::new(
                tx,
                std::time::Duration::from_secs(60),
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                None,
            ));
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            zip.start_file("DF-1/manifest.json", options).unwrap();
            zip.write_all(b"{\"format\":\"dark-factory-task-export\"}")
                .unwrap();
            zip.start_file("DF-1/transcript.jsonl", options).unwrap();
            zip.write_all(b"{\"id\":1}\n{\"id\":2}\n").unwrap();
            zip.finish().unwrap();
        });
        let mut bytes = Vec::new();
        while let Some(chunk) = rx.recv().await {
            bytes.extend_from_slice(&chunk.unwrap());
        }
        written.await.unwrap();

        let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
        assert_eq!(archive.len(), 2);
        let mut manifest = String::new();
        archive
            .by_name("DF-1/manifest.json")
            .unwrap()
            .read_to_string(&mut manifest)
            .unwrap();
        assert_eq!(manifest, "{\"format\":\"dark-factory-task-export\"}");
        let mut transcript = String::new();
        archive
            .by_name("DF-1/transcript.jsonl")
            .unwrap()
            .read_to_string(&mut transcript)
            .unwrap();
        assert_eq!(transcript, "{\"id\":1}\n{\"id\":2}\n");
    }
}
