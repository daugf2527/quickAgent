use axum::{body::Body, http::StatusCode};
use futures_util::StreamExt;
use std::{
    collections::HashMap,
    fs::File,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering::Relaxed},
        Arc,
    },
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, TempDir};
use tokio::{io::AsyncWriteExt, sync::Mutex};

pub(crate) const CHUNK_LIMIT: u64 = 16 * 1024 * 1024;
const TTL: Duration = Duration::from_secs(30 * 60);
const MAX_SESSIONS: usize = 512;

type Entry = Arc<Mutex<Option<Upload>>>;
pub(crate) type Failure = (StatusCode, &'static str);
const IO_ERROR: Failure = (
    StatusCode::INTERNAL_SERVER_ERROR,
    "temporary PDF storage error",
);
pub(crate) const MISSING: Failure = (StatusCode::NOT_FOUND, "PDF upload not found or expired");

pub(crate) struct UploadStore {
    root: TempDir,
    entries: Mutex<HashMap<String, Entry>>,
    used: Arc<AtomicU64>,
    ttl: Duration,
    quota: u64,
}
struct Upload {
    file: NamedTempFile,
    lease: Arc<Lease>,
    touched: Instant,
}
struct Lease {
    used: Arc<AtomicU64>,
    size: AtomicU64,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.used.fetch_sub(self.size.load(Relaxed), Relaxed);
    }
}
pub(crate) struct Input {
    pub file: File,
    pub size: u64,
    _lease: Arc<Lease>,
}

impl UploadStore {
    pub fn new(root: TempDir) -> Self {
        Self {
            root,
            entries: Mutex::default(),
            used: Arc::default(),
            ttl: TTL,
            quota: crate::HARD_MAX_PDF,
        }
    }
    pub fn path(&self) -> &Path {
        self.root.path()
    }
    fn expire(&self, entry: &mut Option<Upload>) {
        if entry
            .as_ref()
            .is_some_and(|u| u.touched.elapsed() >= self.ttl)
        {
            *entry = None;
        }
    }
    async fn sweep(&self) {
        self.entries.lock().await.retain(|_, item| {
            let Ok(mut upload) = item.try_lock() else {
                return true;
            };
            self.expire(&mut upload);
            upload.is_some()
        });
    }
    pub async fn create(&self) -> Result<String, Failure> {
        self.sweep().await;
        let mut entries = self.entries.lock().await;
        if entries.len() >= MAX_SESSIONS {
            return Err((
                StatusCode::INSUFFICIENT_STORAGE,
                "too many PDF upload sessions",
            ));
        }
        let id = loop {
            let mut raw = [0; 16];
            getrandom::fill(&mut raw).map_err(|_| IO_ERROR)?;
            raw[6] = (raw[6] & 0x0f) | 0x40;
            raw[8] = (raw[8] & 0x3f) | 0x80;
            let n = u128::from_be_bytes(raw);
            let id = format!(
                "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
                n >> 96,
                (n >> 80) & 0xffff,
                (n >> 64) & 0xffff,
                (n >> 48) & 0xffff,
                n & 0xffff_ffff_ffff
            );
            if !entries.contains_key(&id) {
                break id;
            }
        };
        let file = NamedTempFile::new_in(self.path()).map_err(|_| IO_ERROR)?;
        entries.insert(
            id.clone(),
            Arc::new(Mutex::new(Some(Upload {
                file,
                touched: Instant::now(),
                lease: Arc::new(Lease {
                    used: self.used.clone(),
                    size: AtomicU64::new(0),
                }),
            }))),
        );
        Ok(id)
    }
    async fn find(&self, id: &str) -> Result<Entry, Failure> {
        self.sweep().await;
        self.entries.lock().await.get(id).cloned().ok_or(MISSING)
    }
    pub async fn open(&self, id: &str) -> Result<Input, Failure> {
        let entry = self.find(id).await?;
        let mut guard = entry.lock().await;
        self.expire(&mut guard);
        let upload = guard.as_mut().ok_or(MISSING)?;
        let size = upload.lease.size.load(Relaxed);
        let file = upload.file.reopen().map_err(|_| IO_ERROR)?;
        upload.touched = Instant::now();
        Ok(Input {
            file,
            size,
            _lease: upload.lease.clone(),
        })
    }
    pub async fn delete(&self, id: &str) -> Result<(), Failure> {
        let entry = self.entries.lock().await.remove(id).ok_or(MISSING)?;
        entry.lock().await.take().ok_or(MISSING)?;
        Ok(())
    }
    pub async fn append(&self, id: &str, offset: u64, body: Body) -> Result<u64, Failure> {
        let entry = self.find(id).await?;
        let mut guard = entry.lock().await;
        self.expire(&mut guard);
        let upload = guard.as_mut().ok_or(MISSING)?;
        if offset != upload.lease.size.load(Relaxed) {
            return Err((
                StatusCode::CONFLICT,
                "X-Chunk-Offset does not match the current PDF size",
            ));
        }
        let mut opts = tokio::fs::OpenOptions::new();
        let mut file = opts
            .append(true)
            .open(upload.file.path())
            .await
            .map_err(|_| IO_ERROR)?;
        let mut stream = body.into_data_stream();
        let mut size = offset;
        let result = async {
            while let Some(chunk) = tokio::time::timeout(Duration::from_secs(60), stream.next())
                .await
                .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "PDF chunk timed out"))?
            {
                let chunk = chunk.map_err(|_| (StatusCode::BAD_REQUEST, "incomplete PDF chunk"))?;
                let count = chunk.len() as u64;
                let next = size + count;
                if next - offset > CHUNK_LIMIT {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, "PDF chunk exceeds 16 MiB"));
                }
                if next > crate::max_pdf_bytes() {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, "PDF exceeds PDF_MAX_BYTES"));
                }
                #[allow(deprecated)]
                self.used
                    .fetch_update(Relaxed, Relaxed, |used| {
                        (used + count <= self.quota).then_some(used + count)
                    })
                    .map_err(|_| {
                        (
                            StatusCode::INSUFFICIENT_STORAGE,
                            "PDF upload disk quota exceeded",
                        )
                    })?;
                size = next;
                file.write_all(&chunk).await.map_err(|_| IO_ERROR)?;
            }
            if size == offset {
                return Err((StatusCode::BAD_REQUEST, "empty PDF chunk"));
            }
            file.flush().await.map_err(|_| IO_ERROR)
        }
        .await;
        upload.touched = Instant::now();
        if let Err(err) = result {
            let reset = file.set_len(offset).await;
            if reset.is_err() {
                upload.lease.size.store(size, Relaxed);
                *guard = None;
                return Err(IO_ERROR);
            }
            self.used.fetch_sub(size - offset, Relaxed);
            return Err(err);
        }
        upload.lease.size.store(size, Relaxed);
        Ok(size)
    }
}

pub(crate) async fn spool(body: Body, root: &Path) -> Result<(File, u64), Failure> {
    let file = tempfile::tempfile_in(root).map_err(|_| IO_ERROR)?;
    let mut file = tokio::fs::File::from_std(file);
    let mut size = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(60), stream.next())
        .await
        .map_err(|_| (StatusCode::REQUEST_TIMEOUT, "PDF body timed out"))?
    {
        let chunk = chunk.map_err(|_| (StatusCode::BAD_REQUEST, "incomplete PDF body"))?;
        size += chunk.len() as u64;
        if size > crate::max_pdf_bytes() {
            return Err((StatusCode::PAYLOAD_TOO_LARGE, "PDF exceeds PDF_MAX_BYTES"));
        }
        file.write_all(&chunk).await.map_err(|_| IO_ERROR)?;
    }
    file.flush().await.map_err(|_| IO_ERROR)?;
    Ok((file.into_std().await, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn expired_sessions_release_files_and_readers_keep_their_quota() {
        let mut store = UploadStore::new(tempfile::tempdir().unwrap());
        store.quota = 10;
        let first = store.create().await.unwrap();
        let second = store.create().await.unwrap();
        assert_eq!(
            store
                .append(&first, 0, Body::from("12345678"))
                .await
                .unwrap(),
            8
        );
        let reader = store.open(&first).await.unwrap();
        store.delete(&first).await.unwrap();
        assert_eq!(
            store
                .append(&second, 0, Body::from("abcdef"))
                .await
                .unwrap_err()
                .0,
            StatusCode::INSUFFICIENT_STORAGE
        );
        drop(reader);
        assert_eq!(
            store
                .append(&second, 0, Body::from("abcdef"))
                .await
                .unwrap(),
            6
        );
        let entry = store.find(&second).await.unwrap();
        entry.lock().await.as_mut().unwrap().touched = Instant::now() - TTL;
        let replacement = store.create().await.unwrap();
        assert!(matches!(store.open(&second).await, Err(MISSING)));
        assert_eq!(store.used.load(Relaxed), 0);
        assert_eq!(std::fs::read_dir(store.path()).unwrap().count(), 1);
        store.delete(&replacement).await.unwrap();
        assert_eq!(std::fs::read_dir(store.path()).unwrap().count(), 0);
    }
}
