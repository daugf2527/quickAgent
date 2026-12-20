//! Checkpoints are immutable byte-for-byte .qdesign backups, scoped to a workspace path.
use super::*;
use sha2::{Digest, Sha256};

pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn location(ws: &Workspace, key: &str) -> Result<PathBuf> {
    let rel = format!(".quickagent/design-review/{key}");
    let resolved = workspace_path(ws.root(), &rel)?;
    ensure!(
        relative_or_display(ws, &resolved) == rel,
        "review storage may not be redirected"
    );
    Ok(resolved)
}

pub(super) fn put(ws: &Workspace, key: &str, data: &[u8]) -> Result<PathBuf> {
    let path = location(ws, key)?;
    fs::create_dir_all(path.parent().context("missing storage directory")?)?;
    if let Some(old) = file_edit::snapshot(&path)? {
        ensure!(old == data, "review artifact already exists with different bytes");
    } else {
        file_edit::commit(&path, None, data)?;
    }
    Ok(path)
}

fn entries(ws: &Workspace, key: &str, extension: &str) -> Result<Vec<(u64, String)>> {
    let dir = location(ws, key)?;
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    let mut items = vec![];
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if valid_id(id)
            && path.extension().is_some_and(|ext| ext == extension)
            && entry.file_type()?.is_file()
        {
            let time = entry
                .metadata()?
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            items.push((time.as_millis() as u64, id.to_owned()));
        }
    }
    items.sort_unstable_by(|a, b| b.cmp(a));
    Ok(items)
}

pub(crate) fn load_checkpoint_document(
    ws: &Workspace,
    rel_path: &str,
    checkpoint_id: &str,
) -> Result<DesignDocument> {
    let id = checkpoint_id.trim();
    ensure!(valid_id(id), "invalid checkpoint_id `{id}`");
    let key = format!("checkpoints/{}/{id}.qdesign", digest(rel_path.as_bytes()));
    let raw = fs::read(location(ws, &key)?)
        .with_context(|| format!("checkpoint `{id}` not found for `{rel_path}`"))?;
    ensure!(digest(&raw) == id, "checkpoint integrity check failed");
    load_qdesign(std::str::from_utf8(&raw)?)
}

impl Project<'_> {
    fn folder(&self) -> String {
        format!("checkpoints/{}", digest(self.name.as_bytes()))
    }
    fn save(&self) -> Result<()> {
        put(
            self.ws,
            &format!("{}/{}.qdesign", self.folder(), self.version),
            &self.raw,
        )?;
        Ok(())
    }
    pub(super) fn checkpoint(&self) -> Result<Value> {
        self.save()?;
        Ok(
            json!({"path":self.name,"checkpoint_id":self.version,"version":self.version,"bytes":self.raw.len()}),
        )
    }
    pub(super) fn list(&self) -> Result<Value> {
        let items = entries(self.ws, &self.folder(), "qdesign")?;
        let checkpoints: Vec<_> = items
            .iter()
            .take(100)
            .map(|(time, id)| json!({"checkpoint_id":id,"saved_ms":time}))
            .collect();
        Ok(json!({"path":self.name,"version":self.version,"checkpoints":checkpoints,"total":items.len()}))
    }
    pub(super) fn snapshot(&self, id: &str) -> Result<Vec<u8>> {
        ensure!(valid_id(id), "invalid checkpoint_id");
        let raw = fs::read(location(self.ws, &format!("{}/{id}.qdesign", self.folder()))?)
            .context("checkpoint not found for this document")?;
        ensure!(digest(&raw) == id, "checkpoint integrity check failed");
        Ok(raw)
    }
    pub(super) fn restore(&self, args: &Value) -> Result<Value> {
        let id = text(args, "checkpoint_id")?;
        ensure!(
            text(args, "expected_version")? == self.version,
            "document changed; inspect before restoring"
        );
        let raw = self.snapshot(id)?;
        load_qdesign(std::str::from_utf8(&raw)?)?;
        self.save()?;
        let changed = file_edit::commit(&self.path, Some(&self.raw), &raw)?;
        Ok(
            json!({"path":self.name,"abs_path":display_path(&self.path).replace('\\',"/"),
            "changed":changed,"version":id,"undo_checkpoint_id":self.version}),
        )
    }
}

const FIELDS: [&str; 5] = ["style", "subject", "stage", "problem", "strategy"];
fn bounded<'a>(v: &'a Value, key: &str, max: usize) -> Result<&'a str> {
    let s = text(v, key)?;
    ensure!(s.chars().count() <= max, "{key} too long");
    Ok(s)
}

// Never trust caller-supplied numbers. Only the comparison computed for this call is recorded.
pub(super) fn record(p: &Project, trial: &Value, report: &Value) -> Result<String> {
    ensure!(
        text(trial, "expected_version")? == p.version,
        "candidate changed; repeat comparison"
    );
    ensure!(
        report["checkpoint_id"] != p.version,
        "candidate identical to checkpoint"
    );
    ensure!(
        text(trial, "expected_reference_version")?
            == report["reference"]["version"].as_str().unwrap_or_default(),
        "reference changed; repeat visual review"
    );
    let visual = text(trial, "visual_review")?;
    let decision = text(trial, "decision")?;
    ensure!(
        matches!(visual, "better" | "worse" | "mixed" | "unchanged"),
        "invalid visual_review"
    );
    ensure!(matches!(decision, "keep" | "revert"), "invalid decision");
    let mut case = json!({"path":p.name,"before":report["checkpoint_id"],"after":p.version,
        "reference":report["reference"],"rect":report["rect"],"visual_review":visual,"decision":decision,
        "note":bounded(trial,"note",512)?,"metrics_version":report["metrics_version"]});
    for key in FIELDS {
        case[key] = json!(bounded(trial, key, 96)?);
    }
    if trial.get("view").is_some() {
        case["view"] = json!(bounded(trial, "view", 96)?);
    }
    if let Some(tags) = proportions::features(trial)? {
        case["proportions"] = json!(tags);
    }
    let mut evidence = vec![];
    for level in report["levels"].as_array().context("missing levels")? {
        let mut deltas = json!({});
        for (k, v) in level["metrics"].as_object().context("missing metrics")? {
            deltas[k] = json!({"before":v["before_error"],"after":v["error"],"improvement":v["improvement"]});
        }
        evidence.push(json!({"scale":level["scale"],"metrics":deltas}));
    }
    case["evidence"] = Value::Array(evidence);
    let data = serde_json::to_vec(&case)?;
    let id = digest(&data);
    p.save()?;
    put(p.ws, &format!("cases/{id}.json"), &data)?;
    Ok(id)
}

fn read_case(ws: &Workspace, id: &str) -> Result<Value> {
    ensure!(valid_id(id), "invalid case_id");
    let raw = fs::read(location(ws, &format!("cases/{id}.json"))?)?;
    ensure!(digest(&raw) == id, "case integrity check failed");
    let mut case: Value = serde_json::from_slice(&raw)?;
    ensure!(case.is_object(), "invalid case");
    case["case_id"] = json!(id);
    Ok(case)
}

pub(super) fn feedback(ws: &Workspace, args: &Value) -> Result<Value> {
    let id = text(args, "case_id")?;
    read_case(ws, id)?;
    let opinion = text(args, "verdict")?;
    ensure!(
        matches!(opinion, "approved" | "rejected" | "mixed"),
        "invalid feedback"
    );
    let entry = json!({"verdict":opinion,"quote":bounded(args,"quote",512)?});
    let path = location(ws, &format!("feedback/{id}.json"))?;
    fs::create_dir_all(path.parent().context("missing feedback directory")?)?;
    let old = file_edit::snapshot(&path)?;
    file_edit::commit(&path, old.as_deref(), &serde_json::to_vec(&entry)?)?;
    Ok(json!({"case_id":id,"user_feedback":entry}))
}

pub(super) fn recall(ws: &Workspace, args: &Value) -> Result<Value> {
    let limit = args["limit"].as_u64().unwrap_or(8).clamp(1, 30) as usize;
    let query = proportions::features(args)?;
    ensure!(
        query.is_some() || args.get("max_proportion_distance").is_none(),
        "proportions required for distance filter"
    );
    let threshold = super::geometry::number(args, "max_proportion_distance", 1., 0., 1.)?;
    let mut shortlist = vec![];
    let mut skipped = 0;
    let mut matched = 0;
    let exact = args.get("case_id").map(|_| text(args, "case_id")).transpose()?;
    for (time, id) in entries(ws, "cases", "json")? {
        if exact.is_some_and(|s| s != id) {
            continue;
        }
        let Ok(mut item) = read_case(ws, &id) else {
            skipped += 1;
            continue;
        };
        if FIELDS
            .iter()
            .chain(["path", "decision", "view"].iter())
            .any(|&k| args.get(k).is_some_and(|v| v != &item[k]))
        {
            continue;
        }
        let distance = if let Some(query) = &query {
            let Some(distance) = proportions::distance(query, &item) else {
                continue;
            };
            if distance > threshold {
                continue;
            }
            item["proportion_distance"] = json!(distance);
            distance
        } else {
            0.
        };
        matched += 1;
        // Entries are newest first. Insert after ties and keep only the best `limit` cases.
        let rank = shortlist.partition_point(|(score, _, _, _)| *score <= distance);
        if rank < limit {
            shortlist.insert(rank, (distance, time, id, item));
            shortlist.truncate(limit);
        }
    }
    let mut cases = Vec::with_capacity(shortlist.len());
    for (_, time, id, mut item) in shortlist {
        let path = location(ws, &format!("feedback/{id}.json"))?;
        item["user_feedback"] = match file_edit::snapshot(&path)? {
            Some(bytes) => serde_json::from_slice(&bytes)?,
            None => Value::Null,
        };
        item["saved_ms"] = json!(time);
        if exact.is_none() && args["include_evidence"] != true {
            item.as_object_mut().unwrap().remove("evidence");
        }
        cases.push(item);
    }
    Ok(json!({"cases":cases,"matched":matched,"skipped_unreadable":skipped,"truncated":matched>cases.len()}))
}
