use anyhow::{Context, Result, bail, ensure};
use quickagent_iced_sdk::{
    cli::StudioLaunchArgs,
    client::{KernelStudioClient, normalize_posix_path, strip_verbatim_prefix},
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub const ROWS: usize = 1_048_576;
pub const COLS: usize = 16_384;
pub const PAGE_R: usize = 24;
pub const PAGE_C: usize = 16;
pub type Cell = (usize, usize);

pub fn col_name(mut c: usize) -> String {
    let mut s = String::new();
    loop {
        s.insert(0, (b'A' + (c % 26) as u8) as char);
        if c < 26 {
            return s;
        }
        c = c / 26 - 1;
    }
}
pub fn address((r, c): Cell) -> String {
    format!("{}{}", col_name(c), r + 1)
}
pub fn coord(s: &str) -> Option<Cell> {
    let s = s.trim().replace('$', "");
    let (a, b) = s.split_at(s.find(|c: char| !c.is_ascii_alphabetic())?);
    if a.is_empty() || a.len() > 3 || b.is_empty() || !b.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let c = a.bytes().fold(0, |x, c| {
        x * 26 + (c.to_ascii_uppercase() - b'A' + 1) as usize
    });
    let r: usize = b.parse().ok()?;
    (r > 0 && r <= ROWS && c <= COLS).then(|| (r - 1, c - 1))
}
pub fn bounds(a: Cell, b: Cell) -> (Cell, Cell) {
    ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)))
}
pub fn range(s: &str) -> Option<(Cell, Cell)> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    Some((coord(a)?, coord(b)?))
}
pub fn in_range(c: Cell, a: Cell, b: Cell) -> bool {
    let (lo, hi) = bounds(a, b);
    (lo.0..=hi.0).contains(&c.0) && (lo.1..=hi.1).contains(&c.1)
}
pub fn stats(sheet: &Value, a: Cell, b: Cell) -> (usize, f64) {
    let mut count = 0;
    let mut sum = 0.;
    if let Some(cells) = sheet["cells"].as_object() {
        for (key, cell) in cells {
            if coord(key).is_some_and(|c| in_range(c, a, b))
                && let Some(v) = cell["value"].as_f64()
            {
                count += 1;
                sum += v;
            }
        }
    }
    (count, sum)
}
pub fn find(book: &Value, query: &str, after: (usize, Cell)) -> Option<(usize, Cell)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    let mut first = None;
    let mut next = None;
    for (i, sheet) in book["sheets"].as_array()?.iter().enumerate() {
        if let Some(cells) = sheet["cells"].as_object() {
            for (key, v) in cells {
                let Some(c) = coord(key) else { continue };
                if !["display", "raw", "formula"]
                    .iter()
                    .any(|k| v[k].as_str().is_some_and(|s| s.to_lowercase().contains(&q)))
                {
                    continue;
                }
                let hit = (i, c);
                first = Some(first.map_or(hit, |h: (usize, Cell)| h.min(hit)));
                if hit > after {
                    next = Some(next.map_or(hit, |h: (usize, Cell)| h.min(hit)));
                }
            }
        }
    }
    next.or(first)
}

pub fn paths(root: &Path) -> Vec<String> {
    let mut pending = vec![root.to_owned()];
    let mut result = Vec::new();
    for _ in 0..2048 {
        let Some(dir) = pending.pop() else { break };
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(kind) = e.file_type() else { continue };
            let path = e.path();
            if kind.is_dir()
                && !e.file_name().to_string_lossy().starts_with('.')
                && !matches!(
                    e.file_name().to_str(),
                    Some("target" | "target-gpt" | "node_modules")
                )
            {
                pending.push(path);
            } else if kind.is_file()
                && is_xlsx(&path)
                && let Ok(rel) = path.strip_prefix(root)
            {
                result.push(normalize_posix_path(&rel.to_string_lossy()));
            }
            if result.len() == 1024 {
                result.sort();
                return result;
            }
        }
    }
    result.sort();
    result
}
fn is_xlsx(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("xlsx"))
}

pub fn workspace_file(root: &Path, raw: &str, exists: bool) -> Result<PathBuf> {
    let root = root.canonicalize().context("Workspace is unavailable")?;
    let input = strip_verbatim_prefix(Path::new(raw.trim()));
    let input = PathBuf::from(input.to_string_lossy().replace('\\', "/"));
    ensure!(is_xlsx(&input), "Choose an .xlsx file");
    ensure!(
        !input
            .components()
            .any(|c| c == std::path::Component::ParentDir),
        "Parent traversal is not allowed"
    );
    let candidate = if input.is_absolute() {
        input
    } else {
        root.join(input)
    };
    let parent = candidate
        .parent()
        .context("The file has no parent directory")?
        .canonicalize()?;
    let root = strip_verbatim_prefix(&root);
    let parent = strip_verbatim_prefix(&parent);
    ensure!(
        parent.starts_with(&root),
        "The file must be inside the workspace"
    );
    let file = parent.join(candidate.file_name().context("The file has no name")?);
    if exists {
        let meta = file.symlink_metadata()?;
        ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "Choose a regular .xlsx file"
        );
    }
    Ok(file)
}

#[derive(Clone)]
pub struct Backend {
    pub kernel: Option<String>,
    plugin: String,
    token: Option<String>,
    workspace: Option<String>,
}
impl Backend {
    pub fn new(args: &StudioLaunchArgs) -> Self {
        Self {
            kernel: args.kernel_url.clone(),
            plugin: args.plugin_id.clone(),
            token: args.auth_token.clone(),
            workspace: args.workspace.clone(),
        }
    }
    pub fn poll_actions(&self, after_seq: u64) -> (u64, Vec<Value>) {
        let Some(base) = self.kernel.as_deref() else {
            return (after_seq, Vec::new());
        };
        let url = format!(
            "{}/agent/skill-packages/{}/studio-actions?after_seq={after_seq}",
            base.trim_end_matches('/'),
            urlencoding::encode(&self.plugin)
        );
        let Ok(http) = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(2))
            .build()
        else {
            return (after_seq, Vec::new());
        };
        let mut req = http.get(url);
        if let Some(ref tok) = self.token {
            req = req.header("x-quickagent-token", tok);
        }
        let Ok(resp) = req.send() else {
            return (after_seq, Vec::new());
        };
        let Ok(val) = resp.json::<Value>() else {
            return (after_seq, Vec::new());
        };
        let latest = val["latest_seq"].as_u64().unwrap_or(after_seq);
        let actions = val["actions"].as_array().cloned().unwrap_or_default();
        (latest, actions)
    }
    fn client(&self) -> Result<KernelStudioClient> {
        KernelStudioClient::new(
            self.kernel
                .clone()
                .context("QuickAgent backend is not connected")?,
            self.plugin.clone(),
            self.workspace.clone(),
            self.token.clone(),
        )
    }
    pub fn parse(&self, path: &Path) -> Result<Value> {
        let file = fs::File::open(path)?;
        ensure!(
            file.metadata()?.len() <= 64 * 1024 * 1024,
            "Workbook exceeds 64 MiB"
        );
        let res = self
            .post("parse")?
            .header(
                "Content-Type",
                "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            )
            .body(file)
            .send()?;
        validate(response(res)?.json()?)
    }
    fn post(&self, op: &str) -> Result<reqwest::blocking::RequestBuilder> {
        let url = self.client()?.local_api_url(&format!("api/xlsx/{op}"));
        let req = self.http()?.post(url);
        Ok(self.auth(req))
    }
    fn http(&self) -> Result<reqwest::blocking::Client> {
        Ok(reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(60))
            .build()?)
    }
    fn auth(&self, req: reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder {
        if let Some(token) = &self.token {
            req.header("x-quickagent-token", token)
        } else {
            req
        }
    }
    pub fn mutate(&self, book: Value, operation: Option<Value>) -> Result<Value> {
        let (op, body) = match operation {
            Some(op) => ("operate", json!({"workbook":book,"operation":op})),
            None => ("recalc", book),
        };
        validate(response(self.post(op)?.json(&body).send()?)?.json()?)
    }
    pub fn export(&self, book: Value, root: &Path, target: &str) -> Result<String> {
        let path = workspace_file(root, target, false)?;
        let bytes = response(self.post("export")?.json(&book).send()?)?.bytes()?;
        ensure!(
            bytes.starts_with(b"PK\x03\x04"),
            "Backend did not return an XLSX package"
        );
        let mut tmp =
            tempfile::NamedTempFile::new_in(path.parent().context("Missing export directory")?)?;
        use std::io::Write;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(&path)
            .context("Export did not replace an existing file")?;
        Ok(normalize_posix_path(&path.to_string_lossy()))
    }
    pub fn sync(&self, badge: &str, detail: &str, prompt: &str) -> Result<()> {
        let base = self
            .kernel
            .as_deref()
            .context("QuickAgent backend is not connected")?
            .trim_end_matches('/');
        let id = urlencoding::encode(&self.plugin);
        let req = self
            .http()?
            .post(format!("{base}/agent/skill-packages/{id}/studio-context"));
        response(self.auth(req).json(&json!({"workspace_root":self.workspace,"badge":badge,"detail":detail,"prompt_text":prompt})).send()?)?;
        Ok(())
    }
}
fn response(res: reqwest::blocking::Response) -> Result<reqwest::blocking::Response> {
    let status = res.status();
    if !status.is_success() {
        let text = res.text().unwrap_or_default();
        let reason = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["error"].as_str().map(str::to_owned))
            .unwrap_or(text);
        bail!(
            "HTTP {status}: {}",
            reason.chars().take(220).collect::<String>()
        );
    }
    Ok(res)
}
fn validate(book: Value) -> Result<Value> {
    ensure!(
        book["sheets"].as_array().is_some_and(|s| !s.is_empty()
            && s.iter()
                .all(|v| v["name"].is_string() && v["cells"].is_object())),
        "Invalid workbook response"
    );
    Ok(book)
}

pub fn edited_cell(mut old: Value, raw: &str) -> Result<Value> {
    ensure!(
        raw.encode_utf16().count() <= 32767,
        "Cell content exceeds Excel's character limit"
    );
    ensure!(
        !raw.chars()
            .any(|c| c < ' ' && !matches!(c, '\t' | '\n' | '\r')),
        "Cell contains an unsupported control character"
    );
    let formula = raw.strip_prefix('=');
    let value = if formula.is_some() || raw.is_empty() {
        Value::Null
    } else if let Some(text) = raw.strip_prefix('\'') {
        json!(text)
    } else if raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("false") {
        json!(raw.eq_ignore_ascii_case("true"))
    } else if let Ok(num) = raw.trim().parse::<f64>()
        && num.is_finite()
    {
        json!(num)
    } else {
        json!(raw)
    };
    let display = match &value {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string().to_ascii_uppercase(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    if !old.is_object() {
        old = json!({"style": {}});
    }
    old["raw"] = json!(raw);
    old["formula"] = json!(formula);
    old["value"] = value;
    old["display"] = json!(display);
    old["error"] = Value::Null;
    Ok(old)
}

pub fn demo() -> Value {
    fn cell(raw: &str) -> Value {
        let n = raw.parse::<f64>().ok();
        json!({"raw":raw,"display":raw,"value":n.map_or(json!(raw),|x|json!(x))})
    }
    let mut cells = serde_json::Map::new();
    for (i, h) in [
        "Region",
        "Channel",
        "Owner",
        "Q1 Revenue",
        "Q2 Revenue",
        "Q3 Revenue",
        "Q4 Forecast",
        "FY Total",
        "Margin",
    ]
    .iter()
    .enumerate()
    {
        cells.insert(address((0, i)), cell(h));
    }
    let people = [
        "Avery Chen",
        "Morgan Lee",
        "Jamie Rivera",
        "Taylor Brooks",
        "Jordan Park",
        "Casey Patel",
    ];
    for r in 1..=22 {
        let region =
            ["North America", "Europe", "Asia Pacific", "Latin America"][((r - 1) / 6).min(3)];
        for (c, v) in [
            region,
            ["Direct", "Partner", "Online"][r % 3],
            people[(r - 1) % people.len()],
        ]
        .iter()
        .enumerate()
        {
            cells.insert(address((r, c)), cell(v));
        }
        let mut total = 0;
        for c in 3..7 {
            let v = 28_400 + (r * 1471 + c * 973) % 46_000;
            total += v;
            cells.insert(
                address((r, c)),
                json!({"raw":v.to_string(),"value":v,"display":commas(v)}),
            );
        }
        let formula = format!("SUM(D{}:G{})", r + 1, r + 1);
        cells.insert(address((r,7)),json!({"raw":format!("={formula}"),"formula":formula,"value":total,"display":commas(total)}));
        cells.insert(
            address((r, 8)),
            json!({"raw":format!("0.{}",29+r%9),"value":(29+r%9) as f64/100.,"display":format!("{}%",29+r%9)}),
        );
    }
    json!({"sheets":[{"name":"Revenue","cells":cells},{"name":"Forecast","cells":{"A1":cell("Scenario"),"B1":cell("Projected growth"),"A2":cell("Base case"),"B2":cell("12.5")}}, {"name":"Assumptions","cells":{"A1":cell("Variable"),"B1":cell("Value"),"A2":cell("Reporting currency"),"B2":cell("USD")}}]})
}
fn commas(v: usize) -> String {
    format!("{},{:03}", v / 1000, v % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edited_cell_sends_calculation_fields_without_losing_style() {
        let old = json!({"raw":"5","value":5,"style":{"bold":true},"origin":{"key":"keep"}});
        let f = edited_cell(old, "=SUM(A1:A2)").unwrap();
        assert_eq!(f["formula"], "SUM(A1:A2)");
        assert!(f["value"].is_null());
        assert_eq!(f["style"]["bold"], true);
        assert_eq!(f["origin"]["key"], "keep");
        assert_eq!(edited_cell(f.clone(), "12.50").unwrap()["value"], 12.5);
        assert_eq!(edited_cell(f.clone(), "'0042").unwrap()["value"], "0042");
        assert_eq!(edited_cell(f.clone(), "true").unwrap()["display"], "TRUE");
        assert!(edited_cell(f, "bad\0value").is_err());
    }
    #[test]
    fn a1_validation_and_normalization() {
        assert_eq!(coord("$xfd$1048576"), Some((ROWS - 1, COLS - 1)));
        assert_eq!(address((8, 26)), "AA9");
        for s in ["XFE1", "A0", "A1048577", "1A", "A+1", "ABCDE1"] {
            assert_eq!(coord(s), None);
        }
        assert_eq!(bounds((5, 5), (1, 2)), ((1, 2), (5, 5)));
    }
    #[test]
    fn selection_stats_include_offscreen_sparse_cells() {
        let book = json!({"sheets":[{"cells":{"A1":{"value":2},"XFD1048576":{"value":5},"B2":{"value":"9"}}}]});
        assert_eq!(
            stats(&book["sheets"][0], (0, 0), (ROWS - 1, COLS - 1)),
            (2, 7.)
        );
    }
    #[test]
    fn search_is_row_major_and_wraps() {
        let book = json!({"sheets":[{"cells":{"A9":{"display":"Needle"},"Z1":{"raw":"nEEDLE"}}},{"cells":{"A1":{"formula":"NEEDLE"}}}]});
        assert_eq!(find(&book, "needle", (0, (0, 0))), Some((0, (0, 25))));
        assert_eq!(find(&book, "needle", (1, (0, 0))), Some((0, (0, 25))));
    }
    #[test]
    fn paths_reject_escape_and_accept_backslashes() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("nested");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("book.xlsx"), []).unwrap();
        assert!(workspace_file(root.path(), r"nested\book.xlsx", true).is_ok());
        assert!(workspace_file(root.path(), r"nested\..\book.xlsx", false).is_err());
        assert!(workspace_file(root.path(), "book.pptx", false).is_err());
    }
}
