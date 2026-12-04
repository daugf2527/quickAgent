use crate::config::Kind;
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, File, OpenOptions};
use chrono::{DateTime, Utc};
use fs2::FileExt;
use serde::Serialize;
use std::{
    cell::RefCell,
    fs,
    future::Future,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use uuid::Uuid;

const ACTIVE: &str = "db-service.jsonl";
const ARCHIVES: [&str; 3] = ["db-service.jsonl.1", "db-service.jsonl.2", "db-service.jsonl.3"];
const MAX_BYTES: u64 = 1024 * 1024;
const QUEUE: usize = 512;
const BATCH: usize = 64;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum Operation {
    Query,
    Execute,
    Explain,
    InspectSchema,
    SaveConnection,
    TestConnection,
    ExportXlsx,
    ImportXlsx,
}
impl Operation {
    fn lookup(action: &str) -> Option<Self> {
        Some(match action {
            "query" => Self::Query,
            "execute" => Self::Execute,
            "explain" => Self::Explain,
            "inspect_schema" => Self::InspectSchema,
            "save_connection" => Self::SaveConnection,
            "test_connection" => Self::TestConnection,
            "export_xlsx" => Self::ExportXlsx,
            "import_xlsx" => Self::ImportXlsx,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Request,
    Resolve,
    Validate,
    Connect,
    Acquire,
    Sql,
    Encode,
    Finalize,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Category {
    InvalidRequest,
    TargetUnavailable,
    Connection,
    Timeout,
    Database,
    Encoding,
    Service,
    Cancelled,
}

#[derive(Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
enum Event {
    Start {
        timestamp: DateTime<Utc>,
        diagnostic_id: Uuid,
        operation: Operation,
    },
    Finish {
        timestamp: DateTime<Utc>,
        diagnostic_id: Uuid,
        operation: Operation,
        #[serde(skip_serializing_if = "Option::is_none")]
        driver: Option<Kind>,
        elapsed_ms: u128,
        #[serde(skip_serializing_if = "Option::is_none")]
        connect_ms: Option<u128>,
        #[serde(skip_serializing_if = "Option::is_none")]
        acquire_ms: Option<u128>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sql_ms: Option<u128>,
        #[serde(skip_serializing_if = "Option::is_none")]
        encode_ms: Option<u128>,
        #[serde(skip_serializing_if = "Option::is_none")]
        offset: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rows: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        rows_affected: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        response_bytes: Option<u64>,
        ok: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error_category: Option<Category>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error_phase: Option<Phase>,
    },
}

#[derive(Clone)]
pub(crate) struct Diagnostics(Option<Arc<Writer>>);

struct Writer {
    tx: Option<SyncSender<Event>>,
    worker: Option<JoinHandle<()>>,
}
impl Drop for Writer {
    fn drop(&mut self) {
        // Drain on orderly shutdown, including short-lived tool RPC processes.
        drop(self.tx.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Diagnostics {
    pub(crate) fn new(data_dir: &Path) -> Self {
        let path = data_dir.join("diagnostics");
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let worker = thread::Builder::new()
            .name("db-diagnostics".into())
            .spawn(move || write_events(path, rx))
            .ok();
        Self(worker.map(|worker| {
            Arc::new(Writer {
                tx: Some(tx),
                worker: Some(worker),
            })
        }))
    }

    fn send(&self, event: Event) {
        if let Some(tx) = self.0.as_ref().and_then(|writer| writer.tx.as_ref()) {
            let _ = tx.try_send(event);
        }
    }

    pub(crate) async fn run<T>(
        &self,
        action: &str,
        id: Option<Uuid>,
        future: impl Future<Output = T>,
    ) -> T {
        let Some(operation) = Operation::lookup(action).filter(|_| self.0.is_some()) else {
            return future.await;
        };
        let trace = Trace::new(self.clone(), operation, id.unwrap_or_else(Uuid::new_v4));
        CURRENT.scope(RefCell::new(trace), future).await
    }
}

pub(crate) async fn deadline<T>(
    duration: Duration,
    future: impl Future<Output = T>,
) -> anyhow::Result<T> {
    use anyhow::Context;
    let result = tokio::time::timeout(duration, future).await;
    if result.is_err() {
        fail(Category::Timeout);
    }
    result.context("database operation timed out")
}

pub(crate) fn parse_request_id(text: &str) -> Option<Uuid> {
    Uuid::parse_str(text).ok().filter(|id| id.to_string() == text)
}

pub(crate) fn request_id(supplied: Option<&str>) -> Uuid {
    supplied.and_then(parse_request_id).unwrap_or_else(Uuid::new_v4)
}

tokio::task_local! {
    static CURRENT: RefCell<Trace>;
}

struct Trace {
    sink: Diagnostics,
    operation: Operation,
    id: Uuid,
    start: Instant,
    phase_start: Instant,
    phase: Phase,
    times: [Option<Duration>; Phase::Finalize as usize + 1],
    driver: Option<Kind>,
    offset: Option<usize>,
    limit: Option<usize>,
    rows: Option<usize>,
    rows_affected: Option<u64>,
    response_bytes: Option<u64>,
    complete: bool,
    error: Option<(Category, Phase)>,
}
impl Trace {
    fn new(sink: Diagnostics, operation: Operation, id: Uuid) -> Self {
        let start = Instant::now();
        sink.send(Event::Start {
            timestamp: Utc::now(),
            diagnostic_id: id,
            operation,
        });
        Self {
            sink,
            operation,
            id,
            start,
            phase_start: start,
            phase: Phase::Request,
            times: Default::default(),
            driver: None,
            offset: None,
            limit: None,
            rows: None,
            rows_affected: None,
            response_bytes: None,
            complete: false,
            error: None,
        }
    }

    fn advance(&mut self, phase: Phase, now: Instant) {
        let total = &mut self.times[self.phase as usize];
        *total = Some(total.unwrap_or_default() + now.duration_since(self.phase_start));
        self.phase = phase;
        self.phase_start = now;
    }
}
impl Drop for Trace {
    fn drop(&mut self) {
        let now = Instant::now();
        self.advance(self.phase, now);
        let millis = |phase: Phase| self.times[phase as usize].map(|duration| duration.as_millis());
        let error = self.error.or_else(|| (!self.complete).then_some((Category::Cancelled, self.phase)));
        self.sink.send(Event::Finish {
            timestamp: Utc::now(),
            diagnostic_id: self.id,
            operation: self.operation,
            driver: self.driver,
            elapsed_ms: now.duration_since(self.start).as_millis(),
            connect_ms: millis(Phase::Connect),
            acquire_ms: millis(Phase::Acquire),
            sql_ms: millis(Phase::Sql),
            encode_ms: millis(Phase::Encode),
            offset: self.offset,
            limit: self.limit,
            rows: self.rows,
            rows_affected: self.rows_affected,
            response_bytes: self.response_bytes,
            ok: error.is_none(),
            error_category: error.map(|(category, _)| category),
            error_phase: error.map(|(_, phase)| phase),
        });
    }
}

fn update(f: impl FnOnce(&mut Trace)) {
    let _ = CURRENT.try_with(|trace| {
        if let Ok(mut trace) = trace.try_borrow_mut() {
            f(&mut trace);
        }
    });
}
pub(crate) fn phase(phase: Phase) {
    update(|trace| trace.advance(phase, Instant::now()));
}
pub(crate) fn driver(driver: Kind) {
    update(|trace| trace.driver = Some(driver));
}
pub(crate) fn window(offset: usize, limit: Option<usize>) {
    update(|trace| {
        trace.offset = Some(offset);
        trace.limit = limit;
    });
}
pub(crate) fn counts(rows: Option<usize>, affected: Option<u64>) {
    update(|trace| {
        trace.rows = rows;
        trace.rows_affected = affected;
    });
}
pub(crate) fn response_bytes(bytes: Option<u64>) {
    update(|trace| trace.response_bytes = bytes);
}
pub(crate) fn complete() {
    update(|trace| trace.complete = true);
}
pub(crate) fn fail(category: Category) {
    update(|trace| {
        trace.error.get_or_insert((category, trace.phase));
    });
}
pub(crate) fn fail_from(error: &anyhow::Error) {
    if error.is::<crate::drivers::QueryCancelled>() {
        fail(Category::Cancelled);
        return;
    }
    update(|trace| {
        let category = match error.downcast_ref::<sqlx::Error>() {
            Some(sqlx::Error::PoolTimedOut) => Category::Timeout,
            Some(sqlx::Error::Database(db)) if match trace.driver {
                Some(Kind::Postgres) => db.code().as_deref() == Some("57014"),
                Some(Kind::Sqlite) => db.code().as_deref() == Some("9"),
                Some(Kind::Mysql) => db.try_downcast_ref::<sqlx::mysql::MySqlDatabaseError>()
                    .is_some_and(|error| matches!(error.number(), 1205 | 3024)),
                None => false,
            } => Category::Timeout,
            _ => match trace.phase {
                Phase::Request | Phase::Validate => Category::InvalidRequest,
                Phase::Resolve => Category::TargetUnavailable,
                Phase::Connect | Phase::Acquire => Category::Connection,
                Phase::Sql => Category::Database,
                Phase::Encode => Category::Encoding,
                Phase::Finalize => Category::Service,
            },
        };
        trace.error.get_or_insert((category, trace.phase));
    });
}

fn write_events(path: PathBuf, rx: Receiver<Event>) {
    while let Ok(event) = rx.recv() {
        let events = std::iter::once(event).chain(rx.try_iter().take(BATCH - 1));
        let mut lines = Vec::new();
        for event in events {
            if let Ok(mut line) = serde_json::to_vec(&event) {
                line.push(b'\n');
                lines.push(line);
            }
        }
        let _ = persist(&path, &lines, MAX_BYTES);
    }
}

fn open_dir(path: &Path) -> io::Result<Dir> {
    // Do not put logs into a repository, even when the data directory is overridden.
    let mut ancestor = path;
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or(io::ErrorKind::NotFound)?;
    }
    let resolved = fs::canonicalize(ancestor)?;
    for candidate in [ancestor, resolved.as_path()] {
        if candidate.ancestors().any(|dir| dir.join(".git").exists()) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    }
    #[cfg(not(unix))]
    fs::create_dir_all(path)?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Dir::open_ambient_dir(path, cap_std::ambient_authority())
}

fn open_file(dir: &Dir, name: &str, append: bool) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true)
        .write(true)
        .create(true)
        .append(append)
        .follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = dir.open_with(name, &opts)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(unix)]
    {
        use cap_std::fs::{MetadataExt, PermissionsExt};
        if meta.nlink() != 1 || meta.permissions().mode() & 0o077 != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(file)
}

fn persist(path: &Path, lines: &[Vec<u8>], max_bytes: u64) -> io::Result<()> {
    let dir = open_dir(path)?;
    let lock = open_file(&dir, ".lock", false)?.into_std();
    // Brief contention between local processes is normal, but never stall shutdown on a held lock.
    for retry in 0.. {
        match FileExt::try_lock_exclusive(&lock) {
            Ok(()) => break,
            Err(error) if error.kind() == fs2::lock_contended_error().kind() && retry < 5 => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error),
        }
    }
    let mut file = open_file(&dir, ACTIVE, true)?;
    let mut len = file.metadata()?.len();
    for line in lines {
        let size = line.len() as u64;
        if size > max_bytes {
            continue;
        }
        if len.saturating_add(size) > max_bytes {
            file.sync_data()?;
            drop(file);
            remove_if_present(&dir, ARCHIVES[2])?;
            for (src, dst) in ARCHIVES.iter().zip(ARCHIVES.iter().skip(1)).rev() {
                match dir.rename(src, &dir, dst) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                    Err(error) => return Err(error),
                }
            }
            dir.rename(ACTIVE, &dir, ARCHIVES[0])?;
            file = open_file(&dir, ACTIVE, true)?;
            len = 0;
        }
        file.write_all(line)?;
        len += size;
    }
    file.sync_data()
}

fn remove_if_present(dir: &Dir, name: &str) -> io::Result<()> {
    match dir.remove_file(name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn request_id_only_accepts_canonical_uuids() {
        let canonical = "bc959577-94a1-4075-a6f6-207ce781de08";
        assert_eq!(request_id(Some(canonical)).to_string(), canonical);
        for invalid in ["workstation-local-name", "BC959577-94A1-4075-A6F6-207CE781DE08", "bc95957794a14075a6f6207ce781de08"] {
            let generated = request_id(Some(invalid));
            assert_eq!(generated.get_version_num(), 4);
            assert_ne!(generated.to_string(), canonical);
            assert_ne!(generated, request_id(Some(invalid)));
        }
    }

    #[tokio::test]
    async fn timeout_records_start_and_finish_with_phase_and_no_error_text() {
        let dir = tempfile::tempdir().unwrap();
        let log = Diagnostics::new(dir.path());
        let id = Uuid::new_v4();
        log.run("list_connections", None, async { complete() }).await;
        log.run("query", Some(id), async {
            driver(Kind::Postgres);
            window(3, Some(15));
            let result = deadline(Duration::from_millis(1), async {
                phase(Phase::Acquire);
                std::future::pending::<()>().await;
            })
            .await;
            assert!(result.is_err());
            phase(Phase::Encode);
            response_bytes(Some(43));
        })
        .await;
        log.run("execute", None, async {
            phase(Phase::Sql);
            fail_from(&anyhow::anyhow!("private host username parameters and raw database error"));
        })
        .await;
        drop(log);

        let output = fs::read_to_string(dir.path().join("diagnostics").join(ACTIVE)).unwrap();
        assert!(!output.contains("private"));
        let events: Vec<Value> = output.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(events.len(), 4);
        assert_eq!(events[0]["event"], "start");
        assert_eq!(events[1]["event"], "finish");
        assert_eq!(events[0]["diagnostic_id"], serde_json::json!(id));
        assert_eq!(events[1]["diagnostic_id"], events[0]["diagnostic_id"]);
        assert_eq!(events[1]["operation"], "query");
        assert_eq!(events[1]["driver"], "postgres");
        assert_eq!(events[1]["ok"], false);
        assert_eq!(events[1]["error_phase"], "acquire");
        assert_eq!(events[1]["error_category"], "timeout");
        assert_eq!(events[1]["response_bytes"], 43);
        assert_eq!(events[1]["offset"], 3);
        assert_eq!(events[1]["limit"], 15);
        assert!(events[1]["acquire_ms"].is_number());
        assert!(events[1]["encode_ms"].is_number());
        assert_eq!(events[3]["error_category"], "database");
    }

    #[tokio::test]
    async fn unwritable_diagnostics_does_not_affect_result() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("diagnostics"), b"keep existing file").unwrap();
        let log = Diagnostics::new(dir.path());
        let result = log.run("query", None, async {
            complete();
            42
        }).await;
        drop(log);
        assert_eq!(result, 42);
        assert_eq!(fs::read(dir.path().join("diagnostics")).unwrap(), b"keep existing file");
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_an_existing_log_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics");
        open_dir(&path).unwrap();
        let target = dir.path().join("other-file");
        fs::write(&target, b"untouched").unwrap();
        std::os::unix::fs::symlink(&target, path.join(ACTIVE)).unwrap();
        assert!(persist(&path, &[b"record\n".to_vec()], 50).is_err());
        assert_eq!(fs::read(target).unwrap(), b"untouched");
    }

    #[test]
    fn rotates_and_reopens_with_bounded_retention() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("diagnostics");
        for i in 0..10 {
            persist(&path, &[format!("{i}\n").into_bytes()], 4).unwrap();
        }
        let files = std::iter::once(ACTIVE).chain(ARCHIVES);
        for (name, expected) in files.zip(["8\n9\n", "6\n7\n", "4\n5\n", "2\n3\n"]) {
            assert_eq!(fs::read_to_string(path.join(name)).unwrap(), expected);
        }
        assert_eq!(fs::read_dir(path).unwrap().count(), 5);
    }
}
