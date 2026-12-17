use crate::kernel::AgentEventItem;

/// The original event payload is only needed while projecting a batch. Keep a
/// small fingerprint per event to detect server-side history compaction, even
/// when the replacement batch ends at the same sequence number.
#[derive(Clone, Default)]
pub struct EventIndex {
    fingerprints: Vec<u64>,
    pub head: Option<i64>,
    pub tail: Option<i64>,
    pub high_water: Option<i64>,
    pub turn_start_time: Option<i64>,
    pub last_time: Option<i64>,
}

fn hash_event(event: &AgentEventItem) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    event.hash(&mut h);
    h.finish()
}

impl EventIndex {
    pub fn new(events: &[AgentEventItem]) -> Self {
        let fingerprints = events.iter().map(hash_event).collect();
        let head = events.first().map(|event| event.seq);
        let tail = events.last().map(|event| event.seq);
        Self {
            fingerprints,
            head,
            tail,
            high_water: tail,
            turn_start_time: events
                .iter()
                .rev()
                .find(|event| matches!(event.event_type.as_str(), "turn/start" | "user/message"))
                .or_else(|| events.first())
                .map(|event| event.time),
            last_time: events.last().map(|event| event.time),
        }
    }

    /// Best known server sequence cursor for incremental `?after_seq=` / SSE `since=` sync.
    pub fn cursor(&self) -> Option<i64> {
        match (self.tail, self.high_water) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn note_high_water(&mut self, high_water: Option<i64>) {
        if let Some(hw) = high_water {
            self.high_water = Some(self.high_water.map_or(hw, |cur| cur.max(hw)));
        }
    }

    /// Incrementally append strictly newer events without re-hashing existing history.
    pub fn extend(&mut self, delta: &[AgentEventItem], high_water: Option<i64>) {
        self.note_high_water(high_water);
        for event in delta {
            self.fingerprints.push(hash_event(event));
            if self.head.is_none() {
                self.head = Some(event.seq);
            }
            self.tail = Some(self.tail.map_or(event.seq, |cur| cur.max(event.seq)));
            self.high_water = Some(self.high_water.map_or(event.seq, |cur| cur.max(event.seq)));
            if matches!(event.event_type.as_str(), "turn/start" | "user/message")
                || self.turn_start_time.is_none()
            {
                self.turn_start_time = Some(event.time);
            }
            self.last_time = Some(event.time);
        }
    }

    /// Prepend strictly older history events (backward pagination) while preserving the
    /// current tail and `high_water` cursor for uninterrupted incremental SSE/polling.
    pub fn prepend(&mut self, older: &[AgentEventItem]) {
        if older.is_empty() {
            return;
        }
        let mut prefix: Vec<u64> = older.iter().map(hash_event).collect();
        prefix.extend_from_slice(&self.fingerprints);
        self.fingerprints = prefix;
        if let Some(first) = older.first() {
            self.head = Some(self.head.map_or(first.seq, |cur| cur.min(first.seq)));
        }
        if self.tail.is_none()
            && let Some(last) = older.last()
        {
            self.tail = Some(last.seq);
            self.last_time = Some(last.time);
        }
        if self.turn_start_time.is_none() {
            self.turn_start_time = older
                .iter()
                .rev()
                .find(|event| matches!(event.event_type.as_str(), "turn/start" | "user/message"))
                .or_else(|| older.first())
                .map(|event| event.time);
        }
    }

    pub fn fingerprint(&self) -> (usize, i64) {
        (self.fingerprints.len(), self.tail.unwrap_or(-1))
    }

    pub(super) fn extends(&self, old: &Self) -> bool {
        self.fingerprints.starts_with(&old.fingerprints)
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
