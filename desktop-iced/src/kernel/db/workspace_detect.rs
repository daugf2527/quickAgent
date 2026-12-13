//! Cross-platform workspace database config auto-detection (`.env`, `config.yaml`, `docker-compose*.yml`)
//! and deterministic Unix-epoch timestamp humanizer for the DB Row Inspector.

use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DetectedDbProfile {
    pub source: String,
    pub name: String,
    pub driver: String,
    pub host: String,
    pub port: String,
    pub database: String,
    pub user: String,
    pub password: String,
    pub env: String,
}

const MAX_CONFIG_BYTES: usize = 128 * 1024;

fn read_bounded_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() as usize > MAX_CONFIG_BYTES {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// Scans standard backend configuration files in `workspace` (read-only) and extracts
/// candidate MySQL/PostgreSQL profiles so operators don't have to hand-type connection details.
pub fn detect_workspace_db_configs(workspace: &str) -> Vec<DetectedDbProfile> {
    let clean = crate::kernel::strip_verbatim_prefix(workspace);
    if clean.trim().is_empty() {
        return Vec::new();
    }
    let root = Path::new(&clean);
    if !root.is_dir() {
        return Vec::new();
    }

    let mut out = Vec::new();
    for name in [".env", ".env.local", ".env.development"] {
        let p = root.join(name);
        if let Some(content) = read_bounded_text(&p) {
            parse_dotenv_profiles(name, &content, &mut out);
        }
    }
    for name in [
        "config.yaml",
        "config.yml",
        "config.debug.yaml",
        "application.yml",
        "application.yaml",
    ] {
        let p = root.join(name);
        if let Some(content) = read_bounded_text(&p) {
            parse_yaml_db_profiles(name, &content, &mut out);
        }
    }
    for name in [
        "docker-compose.yml",
        "docker-compose.yaml",
        "docker-compose.mysql-redis.yml",
        "compose.yml",
    ] {
        let p = root.join(name);
        if let Some(content) = read_bounded_text(&p) {
            parse_compose_profiles(name, &content, &mut out);
        }
    }

    // Deduplicate by (driver, host, port, database, user)
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| {
        !p.database.is_empty()
            && seen.insert((
                p.driver.clone(),
                p.host.clone(),
                p.port.clone(),
                p.database.clone(),
                p.user.clone(),
            ))
    });
    out
}

fn unquote(raw: &str) -> String {
    let s = raw.trim();
    if (s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')) {
        if s.len() >= 2 {
            return s[1..s.len() - 1].to_owned();
        }
    }
    // Strip trailing inline YAML/env comment separated by whitespace + '#'
    if let Some(idx) = s.find(" #") {
        return s[..idx].trim().trim_matches('"').trim_matches('\'').to_owned();
    }
    s.to_owned()
}

fn parse_dsn(source: &str, raw: &str) -> Option<DetectedDbProfile> {
    let url = unquote(raw);
    let (driver, default_port, rest) = if let Some(r) = url.strip_prefix("mysql://") {
        ("mysql", "3306", r)
    } else if let Some(r) = url.strip_prefix("postgres://") {
        ("postgres", "5432", r)
    } else if let Some(r) = url.strip_prefix("postgresql://") {
        ("postgres", "5432", r)
    } else {
        return None;
    };
    let (auth_host, db_and_query) = rest.split_once('/')?;
    let database = db_and_query.split('?').next().unwrap_or("").trim();
    if database.is_empty() {
        return None;
    }
    let (user, password, host_port) = if let Some((auth, hp)) = auth_host.rsplit_once('@') {
        let (u, pw) = auth.split_once(':').unwrap_or((auth, ""));
        (u.to_owned(), pw.to_owned(), hp)
    } else {
        (String::new(), String::new(), auth_host)
    };
    let (host, port) = if let Some((h, p)) = host_port.rsplit_once(':') {
        (h.to_owned(), p.to_owned())
    } else {
        (host_port.to_owned(), default_port.to_owned())
    };
    Some(DetectedDbProfile {
        source: source.to_owned(),
        name: format!("{database} ({source})"),
        driver: driver.to_owned(),
        host: if host.is_empty() { "127.0.0.1".into() } else { host },
        port,
        database: database.to_owned(),
        user,
        password,
        env: "dev".into(),
    })
}

fn parse_dotenv_profiles(source: &str, content: &str, out: &mut Vec<DetectedDbProfile>) {
    let mut kv = std::collections::HashMap::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let cleaned = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        if let Some((k, v)) = cleaned.split_once('=') {
            let key = k.trim().to_ascii_uppercase();
            let val = unquote(v);
            if matches!(
                key.as_str(),
                "DATABASE_URL" | "DB_URL" | "MYSQL_URL" | "POSTGRES_URL" | "PG_URL"
            ) {
                if let Some(profile) = parse_dsn(source, &val) {
                    out.push(profile);
                }
            }
            kv.insert(key, val);
        }
    }
    for (driver, default_port, host_k, port_k, db_k, user_k, pass_k) in [
        (
            "mysql",
            "3306",
            &["MYSQL_HOST", "DB_HOST"][..],
            &["MYSQL_PORT", "DB_PORT"][..],
            &["MYSQL_DATABASE", "MYSQL_DB", "DB_DATABASE", "DB_NAME"][..],
            &["MYSQL_USER", "MYSQL_USERNAME", "DB_USER", "DB_USERNAME"][..],
            &["MYSQL_PASSWORD", "MYSQL_ROOT_PASSWORD", "DB_PASSWORD"][..],
        ),
        (
            "postgres",
            "5432",
            &["PGHOST", "POSTGRES_HOST"][..],
            &["PGPORT", "POSTGRES_PORT"][..],
            &["PGDATABASE", "POSTGRES_DB"][..],
            &["PGUSER", "POSTGRES_USER"][..],
            &["PGPASSWORD", "POSTGRES_PASSWORD"][..],
        ),
    ] {
        let pick = |keys: &[&str]| {
            keys.iter()
                .find_map(|k| kv.get(*k).filter(|v| !v.is_empty()).cloned())
        };
        if let Some(database) = pick(db_k) {
            out.push(DetectedDbProfile {
                source: source.to_owned(),
                name: format!("{database} ({source})"),
                driver: driver.to_owned(),
                host: pick(host_k).unwrap_or_else(|| "127.0.0.1".into()),
                port: pick(port_k).unwrap_or_else(|| default_port.into()),
                database,
                user: pick(user_k).unwrap_or_default(),
                password: pick(pass_k).unwrap_or_default(),
                env: "dev".into(),
            });
        }
    }
}

fn parse_yaml_db_profiles(source: &str, content: &str, out: &mut Vec<DetectedDbProfile>) {
    let mut section: Option<(&'static str, &'static str, usize)> = None;
    let mut host = String::new();
    let mut port = String::new();
    let mut database = String::new();
    let mut user = String::new();
    let mut password = String::new();

    let flush = |sec: &mut Option<(&'static str, &'static str, usize)>,
                 host: &mut String,
                 port: &mut String,
                 database: &mut String,
                 user: &mut String,
                 password: &mut String,
                 out: &mut Vec<DetectedDbProfile>| {
        if let Some((driver, default_port, _)) = sec.take()
            && !database.is_empty()
        {
            out.push(DetectedDbProfile {
                source: source.to_owned(),
                name: format!("{database} ({source})"),
                driver: driver.to_owned(),
                host: if host.is_empty() {
                    "127.0.0.1".into()
                } else {
                    host.clone()
                },
                port: if port.is_empty() {
                    default_port.to_owned()
                } else {
                    port.clone()
                },
                database: database.clone(),
                user: user.clone(),
                password: password.clone(),
                env: "dev".into(),
            });
        }
        host.clear();
        port.clear();
        database.clear();
        user.clear();
        password.clear();
    };

    for raw in content.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw.len() - raw.trim_start_matches(' ').len();
        if let Some((_, _, sec_indent)) = section
            && indent <= sec_indent
        {
            flush(&mut section, &mut host, &mut port, &mut database, &mut user, &mut password, out);
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = unquote(v);
            if val.is_empty() {
                if matches!(key.as_str(), "mysql") {
                    section = Some(("mysql", "3306", indent));
                    continue;
                }
                if matches!(key.as_str(), "pgsql" | "postgres" | "postgresql") {
                    section = Some(("postgres", "5432", indent));
                    continue;
                }
            }
            if section.is_some() {
                match key.as_str() {
                    "path" | "host" => host = val,
                    "port" => port = val,
                    "db-name" | "dbname" | "database" => database = val,
                    "username" | "user" => user = val,
                    "password" => password = val,
                    _ => {}
                }
            } else if key == "url" && val.contains("://") {
                if let Some(p) = parse_dsn(source, &val) {
                    out.push(p);
                }
            }
        }
    }
    flush(&mut section, &mut host, &mut port, &mut database, &mut user, &mut password, out);
}

fn parse_compose_profiles(source: &str, content: &str, out: &mut Vec<DetectedDbProfile>) {
    // Reuse dotenv key extraction on `KEY=VAL` or `KEY: VAL` lines inside docker-compose
    let mut normalized = String::new();
    for line in content.lines() {
        let t = line.trim().trim_start_matches('-').trim();
        if t.contains('=') {
            normalized.push_str(t);
            normalized.push('\n');
        } else if let Some((k, v)) = t.split_once(':') {
            let ku = k.trim().to_ascii_uppercase();
            if ku.starts_with("MYSQL_") || ku.starts_with("POSTGRES_") {
                normalized.push_str(&format!("{ku}={}\n", v.trim()));
            }
        }
    }
    parse_dotenv_profiles(source, &normalized, out);
}

/// Converts a 10-digit (seconds) or 13-digit (milliseconds) Unix epoch integer/string
/// into a human-readable `YYYY-MM-DD HH:MM:SS UTC` string for the DB Row Inspector.
pub fn format_unix_timestamp_hint(value: &Value) -> Option<String> {
    let raw: i64 = match value {
        Value::Number(n) => n.as_i64()?,
        Value::String(s) => {
            let t = s.trim();
            if !(t.len() == 10 || t.len() == 13) || !t.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            t.parse::<i64>().ok()?
        }
        _ => return None,
    };
    let (secs, ms) = if (1_500_000_000..=2_500_000_000).contains(&raw) {
        (raw, None)
    } else if (1_500_000_000_000..=2_500_000_000_000).contains(&raw) {
        (raw / 1000, Some((raw % 1000) as u32))
    } else {
        return None;
    };
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    let second = sod % 60;
    // Howard Hinnant's civil-from-days algorithm (days since 1970-01-01)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    if let Some(millis) = ms {
        Some(format!(
            "{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}:{second:02}.{millis:03} UTC"
        ))
    } else {
        Some(format!(
            "{year:04}-{m:02}-{d:02} {hour:02}:{minute:02}:{second:02} UTC"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_go_yaml_and_dotenv_database_profiles() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("config.yaml"),
            "mysql:\n  path: 127.0.0.1\n  port: 3306\n  db-name: gva\n  username: root\n  password: secret\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join(".env"),
            "DATABASE_URL=postgres://ops:pw@10.0.0.5:5432/analytics?sslmode=disable\n",
        )
        .unwrap();
        let found = detect_workspace_db_configs(&dir.path().to_string_lossy());
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|p| p.driver == "mysql" && p.database == "gva" && p.port == "3306"));
        assert!(found.iter().any(|p| p.driver == "postgres" && p.database == "analytics" && p.host == "10.0.0.5"));
    }

    #[test]
    fn formats_unix_seconds_and_millis_timestamps_deterministically() {
        assert_eq!(
            format_unix_timestamp_hint(&json!(1_700_000_000)).as_deref(),
            Some("2023-11-14 22:13:20 UTC")
        );
        assert_eq!(
            format_unix_timestamp_hint(&json!("1700000000123")).as_deref(),
            Some("2023-11-14 22:13:20.123 UTC")
        );
        assert_eq!(format_unix_timestamp_hint(&json!(42)), None);
    }
}
