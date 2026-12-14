use super::*;
use std::{collections::HashMap, io::Read};

#[derive(Default)]
struct Segment {
    owner: String,
    parent: Option<String>,
    base: Option<(String, u64)>,
}

#[derive(Default)]
pub(super) struct History {
    segments: HashMap<PathBuf, Segment>,
    ids: HashMap<String, PathBuf>,
}

impl History {
    pub fn same_owner(&self, a: &Path, b: &Path) -> bool {
        self.segments
            .get(a)
            .zip(self.segments.get(b))
            .is_some_and(|(a, b)| a.owner == b.owner)
    }
    pub fn groups<'a>(&self, paths: &'a [PathBuf]) -> Vec<Vec<&'a Path>> {
        let obsolete = self.rolled_over();
        let mut groups: Vec<Vec<&Path>> = vec![];
        let mut by_owner = HashMap::new();
        for path in paths {
            if obsolete.contains(path) {
                continue;
            }
            if let Some(segment) = self.segments.get(path) {
                let i = *by_owner.entry(&segment.owner).or_insert_with(|| {
                    groups.push(vec![]);
                    groups.len() - 1
                });
                groups[i].push(path);
            } else {
                groups.push(vec![path]);
            }
        }
        groups
    }
    pub fn index(paths: &[PathBuf]) -> Self {
        let mut index = Self::default();
        for path in paths {
            let Ok(file) = fs::File::open(path) else {
                continue;
            };
            let Some(Ok(line)) = BufReader::new(file).lines().next() else {
                continue;
            };
            let Ok(row) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if row["type"] != "session_meta" {
                continue;
            }
            let p = &row["payload"];
            let Some(owner) = p["id"].as_str() else {
                continue;
            };
            let base = &p["history_base"];
            let segment = Segment {
                owner: owner.to_owned(),
                parent: p["forked_from_id"].as_str().map(str::to_owned),
                base: base["thread_id"]
                    .as_str()
                    .zip(base["end_byte_offset"].as_u64())
                    .map(|(k, n)| (k.to_owned(), n)),
            };
            // A rotated rollout keeps the session ID and adds a physical thread ID.
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let physical = stem
                .rsplit_once(&format!("{owner}_"))
                .map(|(_, id)| id)
                .unwrap_or(owner);
            index.ids.insert(physical.to_owned(), path.clone());
            index.segments.insert(path.clone(), segment);
        }
        index
    }

    fn predecessor(&self, path: &Path) -> Option<(&Path, u64)> {
        let child = self.segments.get(path)?;
        let (id, end) = child.base.as_ref()?;
        let prev = self.ids.get(id)?;
        let owner = &self.segments.get(prev)?.owner;
        if prev == path || (owner != &child.owner && child.parent.as_ref() != Some(owner)) {
            return None;
        }
        Some((prev, *end))
    }

    pub fn rolled_over(&self) -> BTreeSet<PathBuf> {
        self.segments
            .iter()
            .filter_map(|(path, s)| {
                let (prev, _) = self.predecessor(path)?;
                (self.segments.get(prev)?.owner == s.owner).then(|| prev.to_owned())
            })
            .collect()
    }

    pub fn parts<'a>(&'a self, path: &'a Path) -> Vec<(&'a Path, u64)> {
        let mut parts = vec![(path, u64::MAX)];
        let mut current = path;
        while let Some((prev, end)) = self.predecessor(current) {
            if parts.iter().any(|(p, _)| *p == prev) {
                break;
            }
            parts.push((prev, end));
            current = prev;
        }
        parts.reverse();
        parts
    }
}

pub fn displaced_input(path: &Path, end: u64) -> Option<(i64, String)> {
    use std::io::{Seek, SeekFrom};
    let mut file = fs::File::open(path).ok()?;
    file.seek(SeekFrom::Start(end)).ok()?;
    for line in BufReader::new(file).lines().take(32) {
        let row: Value = serde_json::from_str(&line.ok()?).ok()?;
        let p = &row["payload"];
        if row["type"] == "response_item" && p["role"] == "user" {
            let time = chrono::DateTime::parse_from_rfc3339(row["timestamp"].as_str()?).ok()?;
            return Some((
                time.timestamp_millis(),
                p["content"][0]["text"].as_str()?.to_owned(),
            ));
        }
    }
    None
}

pub fn rows(path: &Path, end: u64) -> impl Iterator<Item = Value> {
    fs::File::open(path).ok().into_iter().flat_map(move |file| {
        BufReader::new(file.take(end))
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str(&line).ok())
    })
}
