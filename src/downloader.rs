use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use grammers_client::{Client, InvocationError, SenderPool, tl};
use grammers_session::storages::MemorySession;
use grammers_session::types::DcOption;
use grammers_session::{Session, SessionData};
use indicatif::{ProgressBar, ProgressStyle};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{Mutex, mpsc};

use crate::telegram::{DocumentRef, EditionMatch, TelegramSession, extract_document_ref};

pub const CHUNK_SIZE: usize = 512 * 1024;
const MAX_CHUNK_RETRIES: u32 = 5;
const FILE_MIGRATE_CODE: i32 = 303;

/// Guards a temporary download file so it is always deleted on error or cancellation
/// unless explicitly defused after a successful rename.
struct TmpFileGuard {
    path: PathBuf,
    active: bool,
}

impl TmpFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, active: true }
    }

    fn defuse(&mut self) {
        self.active = false;
    }
}

impl Drop for TmpFileGuard {
    fn drop(&mut self) {
        if self.active && self.path.exists() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Shared mutable file location state for handling `FILE_REFERENCE_EXPIRED` and `FILE_MIGRATE`.
struct SharedDocState {
    doc: DocumentRef,
    generation: u64,
}

/// Authorise `target_dc` on the primary client and persist the resulting DC auth key
/// into the primary `SqliteSession`.
pub async fn ensure_dc_authorized(tg: &TelegramSession, target_dc: i32) -> Result<()> {
    let home_dc = tg
        .session
        .home_dc_id()
        .context("failed to read home_dc_id")?;
    if target_dc == home_dc {
        return Ok(());
    }

    // Probe target DC first; if already authorized this succeeds cheaply.
    let probe = tg
        .client
        .invoke_in_dc(target_dc, &tl::functions::help::GetConfig {})
        .await;

    let needs_auth = match probe {
        Ok(_) => false,
        Err(InvocationError::Rpc(ref err)) if err.name == "AUTH_KEY_UNREGISTERED" => true,
        Err(InvocationError::Rpc(ref err)) if err.code == 401 => true,
        Err(e) => {
            log::debug!(
                "DC {target_dc} probe returned {e}; attempting export/import authorization"
            );
            true
        }
    };

    if needs_auth {
        log::debug!("Authorizing DC {target_dc} via exportAuthorization/importAuthorization...");
        let exported = tg
            .client
            .invoke(&tl::functions::auth::ExportAuthorization { dc_id: target_dc })
            .await
            .with_context(|| format!("exportAuthorization failed for DC {target_dc}"))?;
        let tl::enums::auth::ExportedAuthorization::Authorization(auth) = exported;
        tg.client
            .invoke_in_dc(
                target_dc,
                &tl::functions::auth::ImportAuthorization {
                    id: auth.id,
                    bytes: auth.bytes,
                },
            )
            .await
            .with_context(|| format!("importAuthorization failed for DC {target_dc}"))?;
    }

    Ok(())
}

/// Build an independent `MemorySession` snapshot seeded with home DC and DC options
/// (including any exported/created auth keys) so each `SenderPool` gets its own
/// dedicated TCP connection with zero SQLite lock contention.
fn build_worker_client(
    home_dc: i32,
    dc_options: &HashMap<i32, DcOption>,
    api_id: i32,
) -> (Client, tokio::task::JoinHandle<()>) {
    let data = SessionData {
        home_dc,
        dc_options: dc_options.clone(),
        ..SessionData::default()
    };
    let mem_session = Arc::new(MemorySession::from(data));
    let SenderPool { runner, handle, .. } = SenderPool::new(mem_session, api_id);
    let client = Client::new(handle);
    let task = tokio::spawn(runner.run());
    (client, task)
}

/// Refresh a document's `file_reference` by refetching its message on the primary client.
async fn refresh_file_reference(
    primary: &Client,
    matched: &EditionMatch,
    shared: &Arc<Mutex<SharedDocState>>,
    seen_generation: u64,
) -> Result<(DocumentRef, u64)> {
    let mut guard = shared.lock().await;
    if guard.generation > seen_generation {
        return Ok((guard.doc.clone(), guard.generation));
    }

    log::debug!(
        "Refetching message {} to refresh expired file reference...",
        matched.message_id
    );
    let msgs = primary
        .get_messages_by_id(matched.peer, &[matched.message_id])
        .await
        .context("failed to refetch message for fresh file reference")?;
    let msg = msgs
        .into_iter()
        .flatten()
        .next()
        .ok_or_else(|| anyhow!("message {} no longer available", matched.message_id))?;
    let media = msg
        .media()
        .ok_or_else(|| anyhow!("refetched message {} has no media", matched.message_id))?;
    let (_, fresh_doc) = extract_document_ref(&media)
        .ok_or_else(|| anyhow!("refetched message {} has no document", matched.message_id))?;

    guard.doc = fresh_doc.clone();
    guard.generation += 1;
    Ok((fresh_doc, guard.generation))
}

fn make_progress_bar(save_path: &Path, total_size: u64) -> ProgressBar {
    let pb = ProgressBar::new(total_size);
    let name = save_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let style = ProgressStyle::with_template(
        "{spinner:.cyan} Downloading {msg} [{bar:36.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta})",
    )
    .unwrap_or_else(|_| ProgressStyle::default_bar())
    .progress_chars("=>-");
    pb.set_style(style);
    pb.set_message(name.to_string());
    pb
}

fn finalize_tmp_file(tmp_path: &Path, save_path: &Path, expected_size: u64) -> Result<()> {
    let actual_size = fs::metadata(tmp_path)
        .with_context(|| format!("failed to stat temp file '{}'", tmp_path.display()))?
        .len();
    if expected_size > 0 && actual_size != expected_size {
        return Err(anyhow!(
            "downloaded size mismatch: expected {expected_size} bytes, got {actual_size} bytes"
        ));
    }
    if actual_size == 0 {
        return Err(anyhow!("downloaded file is empty"));
    }

    if save_path.exists() {
        fs::remove_file(save_path).with_context(|| {
            format!(
                "failed to remove existing file before rename: '{}'",
                save_path.display()
            )
        })?;
    }
    fs::rename(tmp_path, save_path).with_context(|| {
        format!(
            "failed to rename '{}' to '{}'",
            tmp_path.display(),
            save_path.display()
        )
    })?;
    Ok(())
}

/// Download a matched Telegram document using custom parallel `upload.getFile`
/// over N `SenderPool`s, falling back to single-connection `upload.getFile` on failure.
/// Cleans up `.tmp` on any error or Ctrl+C.
pub async fn download_edition(
    tg: &TelegramSession,
    matched: &EditionMatch,
    save_path: &Path,
    connections: usize,
) -> Result<PathBuf> {
    if let Some(parent) = save_path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create download dir '{}'", parent.display()))?;
    }

    let tmp_path = save_path.with_extension("tmp");
    let _ = fs::remove_file(&tmp_path);

    let total_size = matched.document.size;
    let total_chunks = if total_size == 0 {
        0
    } else {
        (total_size as usize).div_ceil(CHUNK_SIZE)
    };
    let worker_count = connections.clamp(1, 20).min(total_chunks.max(1));

    if worker_count > 1 && total_size > CHUNK_SIZE as u64 {
        let parallel_res = download_parallel(tg, matched, &tmp_path, save_path, worker_count).await;
        match parallel_res {
            Ok(path) => return Ok(path),
            Err(e) if is_cancelled_error(&e) => return Err(e),
            Err(e) => {
                log::warn!(
                    "Parallel download failed ({e}); falling back to single-connection upload.getFile..."
                );
                let _ = fs::remove_file(&tmp_path);
            }
        }
    }

    download_single(tg, matched, &tmp_path, save_path).await
}

#[derive(Debug)]
struct CancelledError;

impl std::fmt::Display for CancelledError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("download cancelled by user (Ctrl+C)")
    }
}

impl std::error::Error for CancelledError {}

fn is_cancelled_error(err: &anyhow::Error) -> bool {
    err.downcast_ref::<CancelledError>().is_some()
}

/// Custom multi-connection downloader: N independent `SenderPool`s fetching 512 KiB
/// chunks via `upload.getFile` and writing at their exact offsets into a preallocated `.tmp`.
pub async fn download_parallel(
    tg: &TelegramSession,
    matched: &EditionMatch,
    tmp_path: &Path,
    save_path: &Path,
    connections: usize,
) -> Result<PathBuf> {
    let total_size = matched.document.size;
    let total_chunks = (total_size as usize).div_ceil(CHUNK_SIZE);
    let initial_dc = matched.document.dc_id;

    // Authorize target DC once on the primary client before starting worker pools.
    ensure_dc_authorized(tg, initial_dc).await?;
    let (home_dc, dc_options) = tg.snapshot_dc_options()?;

    let mut guard = TmpFileGuard::new(tmp_path.to_path_buf());

    let mut prealloc = tokio::fs::File::create(tmp_path)
        .await
        .with_context(|| format!("failed to create temp file '{}'", tmp_path.display()))?;
    prealloc
        .set_len(total_size)
        .await
        .context("failed to preallocate temp file")?;

    let pb = make_progress_bar(save_path, total_size);

    let (write_tx, mut write_rx) = mpsc::channel::<(u64, Vec<u8>)>(connections * 4);
    let pb_writer = pb.clone();
    let writer_handle = tokio::spawn(async move {
        let mut cursor = 0u64;
        while let Some((offset, bytes)) = write_rx.recv().await {
            if offset != cursor {
                prealloc
                    .seek(SeekFrom::Start(offset))
                    .await
                    .context("seek failed while writing chunk")?;
            }
            prealloc
                .write_all(&bytes)
                .await
                .context("write failed while writing chunk")?;
            let len = bytes.len() as u64;
            cursor = offset + len;
            pb_writer.inc(len);
        }
        prealloc
            .flush()
            .await
            .context("failed to flush temp file")?;
        drop(prealloc);
        Ok::<(), anyhow::Error>(())
    });

    let next_chunk = Arc::new(AtomicU64::new(0));
    let retry_queue = Arc::new(Mutex::new(VecDeque::<u64>::new()));
    let shared_doc = Arc::new(Mutex::new(SharedDocState {
        doc: matched.document.clone(),
        generation: 0,
    }));
    let cancel = Arc::new(AtomicBool::new(false));
    let dc_options = Arc::new(dc_options);

    let mut worker_clients = Vec::with_capacity(connections);
    let mut runner_tasks = Vec::with_capacity(connections);
    let mut worker_handles = Vec::with_capacity(connections);

    for worker_id in 0..connections {
        let (worker_client, runner_task) = build_worker_client(home_dc, &dc_options, tg.api_id);
        worker_clients.push(worker_client.clone());
        runner_tasks.push(runner_task);

        let primary = tg.client.clone();
        let matched_clone = matched.clone();
        let next_chunk = Arc::clone(&next_chunk);
        let retry_queue = Arc::clone(&retry_queue);
        let shared_doc = Arc::clone(&shared_doc);
        let cancel = Arc::clone(&cancel);
        let write_tx = write_tx.clone();

        let handle = tokio::spawn(async move {
            let (mut cur_doc, mut seen_gen) = {
                let s = shared_doc.lock().await;
                (s.doc.clone(), s.generation)
            };
            let mut cur_dc = cur_doc.dc_id;

            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Ok::<(), anyhow::Error>(());
                }

                // Prefer retrying previously failed chunks first.
                let chunk_idx = {
                    let mut rq = retry_queue.lock().await;
                    if let Some(idx) = rq.pop_front() {
                        idx
                    } else {
                        let idx = next_chunk.fetch_add(1, Ordering::Relaxed);
                        if idx >= total_chunks as u64 {
                            break;
                        }
                        idx
                    }
                };

                let offset = chunk_idx * CHUNK_SIZE as u64;
                let mut attempts = 0u32;

                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(());
                    }

                    let req = tl::functions::upload::GetFile {
                        precise: true,
                        cdn_supported: false,
                        location: cur_doc.to_input_location(),
                        offset: offset as i64,
                        limit: CHUNK_SIZE as i32,
                    };

                    match worker_client.invoke_in_dc(cur_dc, &req).await {
                        Ok(tl::enums::upload::File::File(file)) => {
                            if file.bytes.is_empty() && offset < total_size {
                                return Err(anyhow!(
                                    "worker {worker_id}: unexpected empty chunk at offset {offset}"
                                ));
                            }
                            write_tx
                                .send((offset, file.bytes))
                                .await
                                .map_err(|_| anyhow!("writer task stopped unexpectedly"))?;
                            break;
                        }
                        Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                            return Err(anyhow!(
                                "received unexpected CdnRedirect despite cdn_supported=false"
                            ));
                        }
                        Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                            let wait_secs = err.value.unwrap_or(1).max(1);
                            log::warn!(
                                "worker {worker_id}: FLOOD_WAIT {wait_secs}s at offset {offset}"
                            );
                            tokio::time::sleep(Duration::from_secs(wait_secs as u64)).await;
                        }
                        Err(InvocationError::Rpc(err)) if err.code == FILE_MIGRATE_CODE => {
                            let new_dc = err
                                .value
                                .ok_or_else(|| anyhow!("FILE_MIGRATE missing target DC"))?
                                as i32;
                            log::debug!(
                                "worker {worker_id}: migrating file DC {cur_dc} -> {new_dc}"
                            );
                            cur_dc = new_dc;
                        }
                        Err(InvocationError::Rpc(err))
                            if err.name.starts_with("FILE_REFERENCE_") =>
                        {
                            let (fresh, next_gen) = refresh_file_reference(
                                &primary,
                                &matched_clone,
                                &shared_doc,
                                seen_gen,
                            )
                            .await?;
                            cur_doc = fresh;
                            seen_gen = next_gen;
                            attempts += 1;
                            if attempts >= MAX_CHUNK_RETRIES {
                                return Err(anyhow!(
                                    "worker {worker_id}: file reference refresh exhausted at offset {offset}"
                                ));
                            }
                        }
                        Err(InvocationError::Rpc(err)) if err.name == "AUTH_KEY_UNREGISTERED" => {
                            // Export/import auth on this worker pool directly via primary client is
                            // not available for a separate auth_key, so abort parallel to trigger
                            // single-connection fallback or re-auth.
                            return Err(anyhow!(
                                "worker {worker_id}: AUTH_KEY_UNREGISTERED on DC {cur_dc}"
                            ));
                        }
                        Err(e) => {
                            attempts += 1;
                            if attempts >= MAX_CHUNK_RETRIES {
                                return Err(anyhow!(
                                    "worker {worker_id}: chunk at offset {offset} failed after {attempts} attempts: {e}"
                                ));
                            }
                            let backoff = Duration::from_millis(250 * (1u64 << (attempts - 1)));
                            log::debug!(
                                "worker {worker_id}: retrying offset {offset} in {backoff:?} ({e})"
                            );
                            tokio::time::sleep(backoff).await;
                        }
                    }
                }
            }
            Ok(())
        });
        worker_handles.push(handle);
    }
    drop(write_tx);

    let join_all_workers = async {
        let mut first_err: Option<anyhow::Error> = None;
        for h in worker_handles {
            match h.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    cancel.store(true, Ordering::Relaxed);
                    if first_err.is_none() {
                        first_err = Some(e);
                    }
                }
                Err(e) => {
                    cancel.store(true, Ordering::Relaxed);
                    if first_err.is_none() {
                        first_err = Some(anyhow!("worker task panicked: {e}"));
                    }
                }
            }
        }
        first_err
    };

    let worker_err = tokio::select! {
        err = join_all_workers => err,
        _ = tokio::signal::ctrl_c() => {
            cancel.store(true, Ordering::Relaxed);
            pb.abandon_with_message("Cancelled");
            for c in &worker_clients {
                c.disconnect();
            }
            for t in runner_tasks {
                let _ = t.await;
            }
            return Err(anyhow!(CancelledError));
        }
    };

    for c in &worker_clients {
        c.disconnect();
    }
    for t in runner_tasks {
        let _ = t.await;
    }

    let writer_res = writer_handle
        .await
        .map_err(|e| anyhow!("writer task panicked: {e}"))?;

    if let Some(err) = worker_err {
        pb.abandon_with_message("Failed");
        return Err(err);
    }
    writer_res?;

    pb.finish_and_clear();
    finalize_tmp_file(tmp_path, save_path, total_size)?;
    guard.defuse();
    Ok(save_path.to_path_buf())
}

/// Single-connection `upload.getFile` downloader (used for small files or fallback
/// if parallel download fails). Does not call `download_media`.
pub async fn download_single(
    tg: &TelegramSession,
    matched: &EditionMatch,
    tmp_path: &Path,
    save_path: &Path,
) -> Result<PathBuf> {
    let total_size = matched.document.size;
    let mut cur_doc = matched.document.clone();
    let mut cur_dc = cur_doc.dc_id;

    ensure_dc_authorized(tg, cur_dc).await?;

    let mut guard = TmpFileGuard::new(tmp_path.to_path_buf());
    let mut file = tokio::fs::File::create(tmp_path)
        .await
        .with_context(|| format!("failed to create temp file '{}'", tmp_path.display()))?;
    if total_size > 0 {
        file.set_len(total_size)
            .await
            .context("failed to preallocate temp file")?;
    }

    let pb = make_progress_bar(save_path, total_size);
    let shared_doc = Arc::new(Mutex::new(SharedDocState {
        doc: cur_doc.clone(),
        generation: 0,
    }));
    let mut seen_gen = 0u64;
    let mut offset = 0u64;

    while offset < total_size || (total_size == 0 && offset == 0) {
        let mut attempts = 0u32;
        let bytes = loop {
            let req = tl::functions::upload::GetFile {
                precise: true,
                cdn_supported: false,
                location: cur_doc.to_input_location(),
                offset: offset as i64,
                limit: CHUNK_SIZE as i32,
            };

            let res = tokio::select! {
                r = tg.client.invoke_in_dc(cur_dc, &req) => r,
                _ = tokio::signal::ctrl_c() => {
                    pb.abandon_with_message("Cancelled");
                    return Err(anyhow!(CancelledError));
                }
            };

            match res {
                Ok(tl::enums::upload::File::File(f)) => break f.bytes,
                Ok(tl::enums::upload::File::CdnRedirect(_)) => {
                    return Err(anyhow!(
                        "received unexpected CdnRedirect despite cdn_supported=false"
                    ));
                }
                Err(InvocationError::Rpc(err)) if err.name == "FLOOD_WAIT" => {
                    let wait_secs = err.value.unwrap_or(1).max(1);
                    log::warn!("FLOOD_WAIT {wait_secs}s at offset {offset}");
                    tokio::time::sleep(Duration::from_secs(wait_secs as u64)).await;
                }
                Err(InvocationError::Rpc(err)) if err.code == FILE_MIGRATE_CODE => {
                    let new_dc = err
                        .value
                        .ok_or_else(|| anyhow!("FILE_MIGRATE missing target DC"))?
                        as i32;
                    cur_dc = new_dc;
                    ensure_dc_authorized(tg, cur_dc).await?;
                }
                Err(InvocationError::Rpc(err)) if err.name == "AUTH_KEY_UNREGISTERED" => {
                    ensure_dc_authorized(tg, cur_dc).await?;
                    attempts += 1;
                    if attempts >= MAX_CHUNK_RETRIES {
                        return Err(anyhow!("AUTH_KEY_UNREGISTERED persisted on DC {cur_dc}"));
                    }
                }
                Err(InvocationError::Rpc(err)) if err.name.starts_with("FILE_REFERENCE_") => {
                    let (fresh, next_gen) =
                        refresh_file_reference(&tg.client, matched, &shared_doc, seen_gen).await?;
                    cur_doc = fresh;
                    seen_gen = next_gen;
                    attempts += 1;
                    if attempts >= MAX_CHUNK_RETRIES {
                        return Err(anyhow!(
                            "file reference refresh exhausted at offset {offset}"
                        ));
                    }
                }
                Err(e) => {
                    attempts += 1;
                    if attempts >= MAX_CHUNK_RETRIES {
                        return Err(anyhow!(
                            "single-connection download failed at offset {offset}: {e}"
                        ));
                    }
                    let backoff = Duration::from_millis(250 * (1u64 << (attempts - 1)));
                    tokio::time::sleep(backoff).await;
                }
            }
        };

        if bytes.is_empty() {
            break;
        }
        let len = bytes.len() as u64;
        file.write_all(&bytes)
            .await
            .context("failed to write chunk")?;
        offset += len;
        pb.inc(len);

        if total_size == 0 && len < CHUNK_SIZE as u64 {
            break;
        }
    }

    file.flush().await.context("failed to flush temp file")?;
    drop(file);

    pb.finish_and_clear();
    finalize_tmp_file(tmp_path, save_path, total_size)?;
    guard.defuse();
    Ok(save_path.to_path_buf())
}
