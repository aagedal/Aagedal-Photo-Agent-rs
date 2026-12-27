use super::*;
use crate::conflict_recovery::{ConflictEntry, ConflictOrigin};

#[derive(Debug, Clone)]
pub(super) struct ActivityLogEntry {
    pub(super) time: String,
    pub(super) message: String,
    pub(super) is_error: bool,
    pub(super) imported_folders: Vec<PathBuf>,
}

pub(super) struct MetadataWriteJob {
    pub(super) path: PathBuf,
    pub(super) metadata: PhotoMetadata,
    pub(super) edits: Option<EditSettings>,
    pub(super) origin: ConflictOrigin,
    pub(super) force_overwrite_baseline: bool,
    pub(super) force_embed_c2pa: bool,
}

pub(super) enum MetadataWriterMsg {
    Write(Box<MetadataWriteJob>),
    Flush(Sender<()>),
}

pub(super) fn spawn_metadata_writer_thread(
    last_error: Arc<Mutex<Option<String>>>,
    xmp_baselines: Arc<Mutex<HashMap<PathBuf, Option<FileRevision>>>>,
    conflict_inbox: Arc<Mutex<Vec<ConflictEntry>>>,
) -> Sender<MetadataWriterMsg> {
    let (tx, rx) = mpsc::channel::<MetadataWriterMsg>();
    std::thread::Builder::new()
        .name("apa-meta-writer".to_string())
        .spawn(move || {
            while let Ok(first) = rx.recv() {
                // Coalesce rapid back-to-back writes to the same path (e.g. fast slider/rating bursts)
                let mut latest_by_path: HashMap<PathBuf, MetadataWriteJob> = HashMap::new();
                let mut order: Vec<PathBuf> = Vec::new();
                let mut flush_waiters: Vec<Sender<()>> = Vec::new();

                let mut push_msg = |msg: MetadataWriterMsg| match msg {
                    MetadataWriterMsg::Write(job) => {
                        let mut job = *job;
                        if let Some(prev) = latest_by_path.get(&job.path) {
                            // Preserve explicit force-overwrite retries, force-embed flags, and pending edit payloads
                            // across coalesced bursts for the same path.
                            job.force_overwrite_baseline |= prev.force_overwrite_baseline;
                            job.force_embed_c2pa |= prev.force_embed_c2pa;
                            if job.edits.is_none() {
                                job.edits = prev.edits.clone();
                            }
                        } else {
                            order.push(job.path.clone());
                        }
                        latest_by_path.insert(job.path.clone(), job);
                    }
                    MetadataWriterMsg::Flush(ack) => flush_waiters.push(ack),
                };

                push_msg(first);
                while let Ok(next) = rx.try_recv() {
                    push_msg(next);
                }

                let mut batch_errors: Vec<String> = Vec::new();
                for path in order {
                    if let Some(job) = latest_by_path.remove(&path) {
                        // Detect external XMP sidecar modification since we loaded/wrote it
                        let current_rev = sidecar_xmp_revision(&job.path);
                        let baseline_entry = xmp_baselines
                            .lock()
                            .ok()
                            .and_then(|map| map.get(&job.path).copied());
                        let expected_rev = baseline_entry.flatten();
                        let baseline_mismatch = baseline_entry
                            .map(|expected| expected != current_rev)
                            .unwrap_or(false);

                        if baseline_mismatch && !job.force_overwrite_baseline {
                            let fname = job
                                .path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("photo");
                            let reason = format!(
                                "External XMP sidecar changed on disk for {fname} while edits were pending."
                            );
                            eprintln!("[apa-meta-writer] Conflict retained: {reason}");
                            if let Ok(mut inbox) = conflict_inbox.lock() {
                                inbox.push(ConflictEntry::new(
                                    job.origin,
                                    job.path.clone(),
                                    reason.clone(),
                                    job.metadata,
                                    job.edits,
                                    expected_rev,
                                    current_rev,
                                ));
                            }
                            batch_errors.push(reason);
                            continue;
                        }

                        let write_res = if job.force_embed_c2pa {
                            crate::metadata::write_metadata_force_embed(
                                &job.path,
                                &job.metadata,
                                job.edits.as_ref(),
                            )
                        } else {
                            write_metadata(&job.path, &job.metadata, job.edits.as_ref())
                        };
                        match write_res {
                            Ok(_) => {
                                let updated_rev = sidecar_xmp_revision(&job.path);
                                if let Ok(mut map) = xmp_baselines.lock() {
                                    map.insert(job.path.clone(), updated_rev);
                                }
                            }
                            Err(err) => {
                                let fname = job
                                    .path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("photo");
                                let msg = format!("Metadata write failed ({fname}): {err}");
                                eprintln!("[apa-meta-writer] {msg}");
                                if let Ok(mut inbox) = conflict_inbox.lock() {
                                    inbox.push(ConflictEntry::new(
                                        job.origin,
                                        job.path.clone(),
                                        msg.clone(),
                                        job.metadata,
                                        job.edits,
                                        expected_rev,
                                        current_rev,
                                    ));
                                }
                                batch_errors.push(msg);
                            }
                        }
                    }
                }
                if !batch_errors.is_empty()
                    && let Ok(mut guard) = last_error.lock()
                {
                    *guard = Some(if batch_errors.len() == 1 {
                        batch_errors.remove(0)
                    } else {
                        format!(
                            "{} (+{} more)",
                            batch_errors[0],
                            batch_errors.len() - 1
                        )
                    });
                }
                for ack in flush_waiters {
                    let _ = ack.send(());
                }
            }
        })
        .expect("spawn metadata writer thread");
    tx
}

