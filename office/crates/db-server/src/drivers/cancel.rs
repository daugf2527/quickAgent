use anyhow::{Result, ensure};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use uuid::Uuid;

const MAX_RUNNING: usize = 128;
const RECENT_IDS: usize = 4096;
const EARLY_CANCEL_TTL: Duration = Duration::from_secs(65);

#[derive(Debug)]
pub(crate) struct QueryCancelled;

impl std::fmt::Display for QueryCancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("query cancelled")
    }
}
impl std::error::Error for QueryCancelled {}

#[derive(Clone, Default)]
pub struct ReadCancel(Arc<Signal>);

#[derive(Default)]
struct Signal {
    cancelled: AtomicBool,
    notify: Notify,
}

impl ReadCancel {
    fn cancel(&self) {
        self.0.cancelled.store(true, Ordering::Release);
        // Each request awaits this from at most one async operation at a time.
        self.0.notify.notify_one();
    }

    pub(super) fn is_cancelled(&self) -> bool {
        self.0.cancelled.load(Ordering::Acquire)
    }

    pub(crate) async fn wait(cancel: Option<&Self>) {
        match cancel {
            Some(cancel) if !cancel.is_cancelled() => cancel.0.notify.notified().await,
            Some(_) => {}
            None => std::future::pending().await,
        }
    }
}

#[derive(Default)]
pub(crate) struct QueryRegistry(Mutex<RegistryState>);

#[derive(Default)]
struct RegistryState {
    running: HashMap<Uuid, ReadCancel>,
    recent: HashSet<Uuid>,
    recent_order: VecDeque<Uuid>,
    pending: HashMap<Uuid, Instant>,
}

pub(crate) struct QueryRegistration<'a> {
    registry: &'a QueryRegistry,
    id: Uuid,
    signal: ReadCancel,
    finished: bool,
}

impl QueryRegistry {
    pub(crate) fn register(&self, id: Uuid) -> Result<QueryRegistration<'_>> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !state.running.contains_key(&id) && !state.recent.contains(&id),
            "diagnostic_id already used for a query"
        );
        ensure!(state.running.len() < MAX_RUNNING, "too many active queries");
        let signal = ReadCancel::default();
        if state.pending.remove(&id).is_some_and(|since| since.elapsed() < EARLY_CANCEL_TTL) {
            signal.cancel();
        }
        state.running.insert(id, signal.clone());
        Ok(QueryRegistration {
            registry: self,
            id,
            signal,
            finished: false,
        })
    }

    // Allow an explicit cancellation to arrive just before its HTTP request.
    pub(crate) fn cancel_early(&self, id: Uuid) -> bool {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(signal) = state.running.get(&id) {
            signal.cancel();
            return true;
        }
        state.pending.retain(|_, since| since.elapsed() < EARLY_CANCEL_TTL);
        if state.recent.contains(&id) || state.pending.len() >= MAX_RUNNING {
            return false;
        }
        state.pending.insert(id, Instant::now());
        true
    }

    pub(crate) fn cancel(&self, id: Uuid) -> bool {
        let state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(signal) = state.running.get(&id) {
            signal.cancel();
            true
        } else {
            false
        }
    }
}

impl QueryRegistration<'_> {
    pub(crate) fn signal(&self) -> &ReadCancel {
        &self.signal
    }

    // Serialize completion with cancellation and retire the ID even if the handler is dropped.
    pub(crate) fn finish(&mut self) -> bool {
        let mut state = self.registry.0.lock().unwrap_or_else(|e| e.into_inner());
        state.running.remove(&self.id);
        if state.recent_order.len() == RECENT_IDS
            && let Some(old) = state.recent_order.pop_front()
        {
            state.recent.remove(&old);
        }
        state.recent.insert(self.id);
        state.recent_order.push_back(self.id);
        self.finished = true;
        self.signal.is_cancelled()
    }
}

impl Drop for QueryRegistration<'_> {
    fn drop(&mut self) {
        if !self.finished {
            // A dropped HTTP handler must also stop any SQLite VM still on its worker.
            self.signal.cancel();
            self.finish();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_can_arrive_before_the_query_without_reusing_retired_ids() {
        let registry = QueryRegistry::default();
        let id = Uuid::new_v4();
        assert!(registry.cancel_early(id));
        let mut query = registry.register(id).unwrap();
        assert!(query.signal().is_cancelled());
        assert!(query.finish());
        assert!(!registry.cancel_early(id));
    }

    #[tokio::test]
    async fn cancel_only_signals_the_registered_query() {
        let registry = QueryRegistry::default();
        let id = Uuid::new_v4();
        let other = Uuid::new_v4();
        assert!(!registry.cancel(id));
        let mut query = registry.register(id).unwrap();
        let unrelated = registry.register(other).unwrap();
        assert!(registry.register(id).is_err());
        assert!(registry.cancel(id));
        assert!(registry.cancel(id));
        ReadCancel::wait(Some(query.signal())).await;
        assert!(!unrelated.signal().is_cancelled());
        assert!(query.finish());
        assert!(!registry.cancel(id));
        assert!(registry.register(id).is_err());
        let signal = unrelated.signal().clone();
        drop(unrelated);
        assert!(signal.is_cancelled());
        assert!(!registry.cancel(other));
    }
}
