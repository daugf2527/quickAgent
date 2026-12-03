use crate::kernel::AgentEventItem;

/// The original event payload is only needed while projecting a batch. Keep a
/// small fingerprint per event to detect server-side history compaction, even
/// when the replacement batch ends at the same sequence number.
#[derive(Clone, Default)]
pub struct EventIndex {
    fingerprints: Vec<u64>,
    pub tail: Option<i64>,
    pub turn_start_time: Option<i64>,
    pub last_time: Option<i64>,
}

impl EventIndex {
    pub fn new(events: &[AgentEventItem]) -> Self {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let fingerprints = events
            .iter()
            .map(|event| {
                let mut h = DefaultHasher::new();
                event.hash(&mut h);
                h.finish()
            })
            .collect();
        Self {
            fingerprints,
            tail: events.last().map(|event| event.seq),
            turn_start_time: events
                .iter()
                .rev()
                .find(|event| matches!(event.event_type.as_str(), "turn/start" | "user/message"))
                .or_else(|| events.first())
                .map(|event| event.time),
            last_time: events.last().map(|event| event.time),
        }
    }

    pub fn fingerprint(&self) -> (usize, i64) {
        (self.fingerprints.len(), self.tail.unwrap_or(-1))
    }

    /// `None` is an unchanged or stale poll; `Some(0)` means rebuild.
    pub fn changed_from(&self, previous: &Self) -> Option<usize> {
        if self.tail < previous.tail || self.fingerprints == previous.fingerprints {
            return None;
        }
        Some(if self.fingerprints.starts_with(&previous.fingerprints) {
            previous.fingerprints.len()
        } else {
            0
        })
    }
}
