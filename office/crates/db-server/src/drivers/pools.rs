use super::*;
use sqlx::{Database, pool::PoolConnection};
use std::{
    collections::VecDeque,
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

const MAX_CONFIGS: usize = 16;
pub(super) const MAX_CONNECTIONS: u32 = 4;
pub(super) const ACQUIRE_TIMEOUT: Duration = Duration::from_secs(8);
pub(super) const IDLE_TIMEOUT: Duration = Duration::from_secs(120);

// Never format or serialize this key: it includes the effective profile password.
#[derive(PartialEq, Eq)]
struct PoolKey {
    root: PathBuf,
    profile: String,
    driver: Kind,
    env: crate::config::Environment,
    read_only: bool,
    host: Option<String>,
    port: u16,
    database: Option<String>,
    username: Option<String>,
    password: Option<String>,
    ssl_mode: String,
}

#[derive(Default)]
pub(crate) struct Pools(Mutex<VecDeque<(PoolKey, Driver)>>);

impl Pools {
    pub(crate) fn open(&self, workspace: &Workspace, p: &Profile) -> Result<Driver> {
        if p.driver == Kind::Sqlite {
            return Ok(Driver::Sqlite(sqlite::Sqlite::new(workspace, p)?));
        }
        let key = PoolKey {
            root: workspace.root.clone(),
            profile: p.id.clone(),
            driver: p.driver,
            env: p.env,
            read_only: p.read_only,
            host: p.host.clone(),
            port: p
                .port
                .unwrap_or(if p.driver == Kind::Mysql { 3306 } else { 5432 }),
            database: p.database.clone(),
            username: p.username.clone(),
            password: p.password.clone(),
            ssl_mode: p.ssl_mode.as_deref().unwrap_or("preferred").into(),
        };
        let mut pools = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = pools.iter().position(|(cached, _)| *cached == key) {
            let entry = pools.remove(at).expect("index returned by position");
            let driver = entry.1.clone_remote();
            pools.push_back(entry);
            return Ok(driver);
        }
        if pools.len() == MAX_CONFIGS {
            // Evict the least-recently-used pool not held by a request. No spillover pools.
            let at = pools.iter().position(|(_, d)| d.is_unclaimed());
            let at = at.ok_or_else(|| anyhow!("too many active database configurations"))?;
            pools.remove(at);
        }
        let driver = match p.driver {
            Kind::Mysql => Driver::Mysql(Arc::new(mysql::Mysql::new(p))),
            Kind::Postgres => Driver::Postgres(Arc::new(postgres::PgDriver::new(p))),
            Kind::Sqlite => unreachable!(),
        };
        pools.push_back((key, driver.clone_remote()));
        Ok(driver)
    }

    pub(crate) fn evict_profile(&self, root: &std::path::Path, profile: &str) {
        if profile.is_empty() {
            return;
        }
        let mut pools = self.0.lock().unwrap_or_else(|e| e.into_inner());
        pools.retain(|(key, _)| !(key.root == root && key.profile == profile));
    }
}

impl Driver {
    fn clone_remote(&self) -> Self {
        match self {
            Self::Mysql(d) => Self::Mysql(d.clone()),
            Self::Postgres(d) => Self::Postgres(d.clone()),
            Self::Sqlite(_) => unreachable!(),
        }
    }

    fn is_unclaimed(&self) -> bool {
        match self {
            Self::Mysql(d) => Arc::strong_count(d) == 1,
            Self::Postgres(d) => Arc::strong_count(d) == 1,
            Self::Sqlite(_) => unreachable!(),
        }
    }
}

const CANCEL_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) async fn until_cancelled<T>(
    cancel: Option<&ReadCancel>,
    operation: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = ReadCancel::wait(cancel) => Err(QueryCancelled.into()),
        result = operation => result,
    }
}

// The caller owns the original lease outside this function. Keep the read future alive but
// stop polling it while the control connection checks identity and attempts cancellation.
// A cancelled lease is discarded, so a late signal cannot hit a later read on that lease.
pub(super) async fn run_remote_read<T>(
    cancel: Option<&ReadCancel>,
    read: impl Future<Output = Result<T>>,
    cancel_remote: impl Future<Output = ()>,
) -> Result<T> {
    tokio::pin!(read);
    let result = until_cancelled(cancel, &mut read).await;
    if result.as_ref().is_err_and(|e| e.is::<QueryCancelled>()) {
        let _ = tokio::time::timeout(CANCEL_TIMEOUT, cancel_remote).await;
    }
    result
}

// Only a successfully rolled-back and cleaned-up read is eligible for reuse. Detaching
// and dropping closes the SQLx transport on cancellation, timeout, error, or handler drop.
pub(super) struct ReadConnection<DB: Database>(Option<PoolConnection<DB>>);

impl<DB: Database> ReadConnection<DB> {
    pub(super) fn new(conn: PoolConnection<DB>) -> Self {
        Self(Some(conn))
    }

    pub(super) fn connection(&mut self) -> &mut DB::Connection {
        &mut **self.0.as_mut().expect("connection is still checked out")
    }

    pub(super) fn release(mut self) {
        drop(self.0.take());
    }
}

impl<DB: Database> Drop for ReadConnection<DB> {
    fn drop(&mut self) {
        if let Some(conn) = self.0.take() {
            drop(conn.detach());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn remote_cancellation_keeps_the_inflight_read_alive_until_control_finishes() {
        use std::cell::Cell;

        struct DropMark<'a>(&'a Cell<bool>);
        impl Drop for DropMark<'_> {
            fn drop(&mut self) {
                self.0.set(true);
            }
        }

        let registry = crate::drivers::QueryRegistry::default();
        let id = uuid::Uuid::new_v4();
        let registration = registry.register(id).unwrap();
        let read_dropped = Cell::new(false);
        let control_ran = Cell::new(false);
        let result: Result<()> = run_remote_read(
            Some(registration.signal()),
            async {
                let _mark = DropMark(&read_dropped);
                assert!(registry.cancel(id));
                std::future::pending().await
            },
            async {
                assert!(!read_dropped.get());
                tokio::task::yield_now().await;
                assert!(!read_dropped.get());
                control_ran.set(true);
            },
        )
        .await;
        assert!(result.unwrap_err().is::<QueryCancelled>());
        assert!(control_ran.get());
        assert!(read_dropped.get());
    }

    #[tokio::test]
    async fn a_completed_read_does_not_send_a_remote_cancellation() {
        let signal = ReadCancel::default();
        let page = run_remote_read(Some(&signal), async { Ok(42) }, async {
            panic!("completed read should not issue cancellation");
        })
        .await
        .unwrap();
        assert_eq!(page, 42);
    }

    #[tokio::test]
    async fn an_abandoned_lease_is_not_given_to_the_next_query() {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .in_memory(true)
                    .shared_cache(false),
            )
            .await
            .unwrap();
        let mut successful = ReadConnection::new(pool.acquire().await.unwrap());
        sqlx::query("CREATE TABLE lease_marker (id INTEGER)")
            .execute(successful.connection())
            .await
            .unwrap();
        successful.release();

        let mut abandoned = ReadConnection::new(pool.acquire().await.unwrap());
        let marker = "SELECT count(*) FROM sqlite_master WHERE name = 'lease_marker'";
        let count: i64 = sqlx::query_scalar(marker)
            .fetch_one(abandoned.connection())
            .await
            .unwrap();
        assert_eq!(count, 1);
        drop(abandoned);

        let mut replacement = pool.acquire().await.unwrap();
        let count: i64 = sqlx::query_scalar(marker)
            .fetch_one(&mut *replacement)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn reuses_only_same_configuration_and_bounds_cache() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = Workspace::open(dir.path().to_str().unwrap()).unwrap();
        let pools = Pools::default();
        for kind in [Kind::Mysql, Kind::Postgres] {
            let mut p = Profile {
                driver: kind,
                password: Some("first".into()),
                ..Profile::default()
            };
            let one = pools.open(&workspace, &p).unwrap();
            p.last_used_at = Some("changed".into());
            let another = pools.open(&workspace, &p).unwrap();
            p.password = Some("second".into());
            let different = pools.open(&workspace, &p).unwrap();
            match (one, another, different) {
                (Driver::Mysql(a), Driver::Mysql(b), Driver::Mysql(c)) => {
                    assert!(Arc::ptr_eq(&a, &b));
                    assert!(!Arc::ptr_eq(&a, &c));
                }
                (Driver::Postgres(a), Driver::Postgres(b), Driver::Postgres(c)) => {
                    assert!(Arc::ptr_eq(&a, &b));
                    assert!(!Arc::ptr_eq(&a, &c));
                }
                _ => panic!("incorrect driver"),
            }
        }
        let mut held = Vec::new();
        let mut p = Profile {
            driver: Kind::Mysql,
            ..Profile::default()
        };
        for i in 0..MAX_CONFIGS {
            p.id = i.to_string();
            held.push(pools.open(&workspace, &p).unwrap());
        }
        p.id = "extra".into();
        assert!(pools.open(&workspace, &p).is_err());
        drop(held.pop());
        assert!(pools.open(&workspace, &p).is_ok());
        assert_eq!(pools.0.lock().unwrap().len(), MAX_CONFIGS);
        pools.evict_profile(&workspace.root, "extra");
        assert_eq!(pools.0.lock().unwrap().len(), MAX_CONFIGS - 1);
    }
}
