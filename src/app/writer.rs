use super::*;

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
}

pub(super) enum MetadataWriterMsg {
    Write(Box<MetadataWriteJob>),
    Flush(Sender<()>),
}

pub(super) fn spawn_metadata_writer_thread(
    last_error: Arc<Mutex<Option<String>>>,
    xmp_baselines: Arc<Mutex<HashMap<PathBuf, Option<FileRevision>>>>,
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
                        let job = *job;
                        if !latest_by_path.contains_key(&job.path) {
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

                let mut batch_err: Option<String> = None;
                for path in order {
                    if let Some(job) = latest_by_path.remove(&path) {
                        // Detect external XMP sidecar modification since we loaded/wrote it
                        let current_rev = sidecar_xmp_revision(&job.path);
                        let baseline_mismatch = xmp_baselines
                            .lock()
                            .ok()
                            .and_then(|map| map.get(&job.path).copied())
                            .map(|expected| expected != current_rev)
                            .unwrap_or(false);
                        if baseline_mismatch {
                            eprintln!(
                                "[apa-meta-writer] External XMP sidecar changed on disk for {}; preserving unknown XMP tags during merge",
                                job.path.display()
                            );
                        }
                        match write_metadata(&job.path, &job.metadata, job.edits.as_ref()) {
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
                                batch_err = Some(msg);
                            }
                        }
                    }
                }
                if let Some(msg) = batch_err
                    && let Ok(mut guard) = last_error.lock()
                {
                    *guard = Some(msg);
                }
                for ack in flush_waiters {
                    let _ = ack.send(());
                }
            }
        })
        .expect("spawn metadata writer thread");
    tx
}

