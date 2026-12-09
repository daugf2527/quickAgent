//! Local, bounded troubleshooting records. Never serialize a request, response body, or error text.

use super::KernelClient;
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const ACTIVE: &str = "db-desktop.jsonl";
const MAX_BYTES: u64 = 1024 * 1024;

pub(crate) fn db_diagnostics_dir() -> PathBuf {
    let root = std::env::var_os("DB_STUDIO_DATA_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .or_else(|| std::env::var_os("USERPROFILE"))
                .filter(|v| !v.is_empty())
                .map(|p| PathBuf::from(p).join(".config/grow-db"))
        })
        .or_else(|| std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("grow-db")))
        .unwrap_or_else(super::desktop_data_dir);
    root.join("diagnostics")
}

#[derive(Debug)]
pub(crate) struct DbHttpError {
    pub status: u16,
    pub message: String,
    pub diagnostic_id: String,
}

impl std::fmt::Display for DbHttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "HTTP {}: {} (诊断编号 {})",
            self.status, self.message, self.diagnostic_id
        )
    }
}

impl std::error::Error for DbHttpError {}

pub(crate) fn ensure_db_diagnostics_dir() -> Result<PathBuf> {
    let dir = db_diagnostics_dir();
    prepare_dir(&dir)?;
    Ok(dir)
}

fn prepare_dir(dir: &std::path::Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)?;
    let metadata = fs::symlink_metadata(dir)?;
    anyhow::ensure!(metadata.is_dir(), "invalid DB diagnostics directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.mode() & 0o777 != 0o700 {
            // Repair directories created by older desktop builds, without chmod on an unverified path.
            let file = fs::File::open(dir)?;
            let current = file.metadata()?;
            anyhow::ensure!(
                current.is_dir()
                    && current.ino() == metadata.ino()
                    && current.dev() == metadata.dev(),
                "DB diagnostics directory changed"
            );
            file.set_permissions(fs::Permissions::from_mode(0o700))?;
        }
    }
    Ok(())
}

fn append_event(event: &Value) -> Result<()> {
    let dir = ensure_db_diagnostics_dir()?;
    let lock_path = dir.join("db-desktop.lock");
    let path = dir.join(ACTIVE);
    for candidate in [&dir, &lock_path, &path] {
        if fs::symlink_metadata(candidate).is_ok_and(|m| m.file_type().is_symlink()) {
            return Ok(());
        }
    }
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options.clone().read(true).open(lock_path)?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let mut bytes = serde_json::to_vec(event)?;
    bytes.push(b'\n');
    if fs::metadata(&path).is_ok_and(|m| m.len().saturating_add(bytes.len() as u64) > MAX_BYTES) {
        let old = dir.join(format!("{ACTIVE}.1"));
        let older = dir.join(format!("{ACTIVE}.2"));
        if older.exists() {
            fs::remove_file(&older)?;
        }
        if old.exists() {
            fs::rename(&old, &older)?;
        }
        fs::rename(&path, &old)?;
    }
    options.open(&path)?.write_all(&bytes)?;
    Ok(())
}

#[cfg(all(test, unix))]
#[test]
fn diagnostics_directory_is_private_and_repairs_old_desktop_mode() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("qa-db-diagnostic-test-{}", Uuid::new_v4()));
    fs::create_dir(&base).unwrap();
    let dir = base.join("diagnostics");
    prepare_dir(&dir).unwrap();
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    prepare_dir(&dir).unwrap();
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let link = base.join("alias");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    assert!(prepare_dir(&link).is_err());
    fs::remove_dir_all(base).unwrap();
}

impl KernelClient {
    pub(super) fn db_post_traced(
        &self,
        endpoint: &str,
        operation: &'static str,
        payload: &Value,
    ) -> Result<Value> {
        let id = payload["diagnostic_id"]
            .as_str()
            .and_then(|raw| Uuid::parse_str(raw).ok().filter(|id| id.to_string() == raw))
            .unwrap_or_else(Uuid::new_v4)
            .to_string();
        let mut body = payload.clone();
        body["diagnostic_id"] = json!(&id);
        let started = Instant::now();
        let mut status = None;
        let mut phase = "request";
        let mut size = None;
        let mut request_ms = None;
        let mut read_ms = None;
        let result = (|| -> Result<Value> {
            let response = self
                .http()?
                .post(format!("{}{endpoint}", self.base_url))
                .json(&body)
                .send()?;
            request_ms = Some(started.elapsed().as_millis());
            let code = response.status();
            status = Some(code.as_u16());
            phase = "response_body";
            let reading = Instant::now();
            let bytes = response.bytes()?;
            read_ms = Some(reading.elapsed().as_millis());
            size = Some(bytes.len());
            phase = "decode";
            if !code.is_success() {
                phase = "service_response";
                let message = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v["error"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| format!("HTTP {code}"));
                return Err(DbHttpError {
                    status: code.as_u16(),
                    message,
                    diagnostic_id: id.clone(),
                }
                .into());
            }
            let answer: Value = serde_json::from_slice(&bytes)?;
            phase = "complete";
            Ok(answer)
        })();
        let outcome = match &result {
            Ok(_) => "ok",
            Err(e)
                if e.downcast_ref::<reqwest::Error>()
                    .is_some_and(reqwest::Error::is_timeout) =>
            {
                "timeout"
            }
            Err(_) => "error",
        };
        let value = result.as_ref().ok();
        let event = json!({
            "timestamp_unix_ms": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
            "diagnostic_id":id, "operation":operation, "outcome":outcome, "phase":phase,
            "elapsed_ms":started.elapsed().as_millis(), "request_ms":request_ms, "read_ms":read_ms,
            "http_status":status, "response_bytes":size,
            "rows": value.and_then(|v| v["rows"].as_array()).map(Vec::len),
            "limit": payload["limit"].as_u64(), "offset":payload["offset"].as_u64(),
        });
        let _ = append_event(&event);
        result.map_err(|e| match phase {
            "service_response" => e,
            _ if outcome == "timeout" => anyhow!("数据库请求超时（诊断编号 {id}）"),
            "request" => anyhow!("无法连接数据库服务（诊断编号 {id}）"),
            _ => anyhow!("无法读取数据库服务响应（诊断编号 {id}）"),
        })
    }
}
