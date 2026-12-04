use crate::model::{ActionBatch, Document, read_document};
use anyhow::{Context, Result, bail, ensure};
use quickagent_iced_sdk::cli::StudioLaunchArgs;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Debug, Clone)]
pub struct Workspace {
    pub root: PathBuf,
    server: Option<PathBuf>,
}

impl Workspace {
    pub fn new(args: &StudioLaunchArgs) -> Result<Option<Self>> {
        let root = match (&args.workspace, &args.file) {
            (Some(root), _) => PathBuf::from(normalize(root)?),
            (None, Some(file)) => {
                let file = PathBuf::from(normalize(file)?);
                if file.is_absolute() {
                    file.parent()
                        .context("Document has no parent directory")?
                        .to_owned()
                } else {
                    std::env::current_dir()?
                }
            }
            (None, None) => return Ok(None),
        };
        Ok(Some(Self {
            root: root.canonicalize().context("Open workspace directory")?,
            server: find_server(),
        }))
    }

    pub fn path(&self, raw: &str, existing: bool) -> Result<String> {
        workspace_path(&self.root, raw, existing)
    }

    pub fn files(&self) -> Vec<String> {
        let mut pending = vec![self.root.clone()];
        let mut files = Vec::new();
        while let Some(dir) = pending.pop() {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for e in entries.flatten() {
                let Ok(kind) = e.file_type() else { continue };
                let name = e.file_name();
                let name = name.to_string_lossy();
                if kind.is_dir()
                    && !matches!(name.as_ref(), ".git" | "node_modules" | "bundled_plugins")
                    && !name.starts_with("target")
                {
                    pending.push(e.path());
                } else if kind.is_file()
                    && !name.starts_with("~$")
                    && is_docx(&e.path())
                    && let Ok(rel) = e.path().strip_prefix(&self.root)
                    && let Ok(path) = normalize(&rel.to_string_lossy())
                {
                    files.push(path);
                }
            }
        }
        files.sort_by_cached_key(|s| s.to_lowercase());
        files
    }

    pub fn open(&self, raw: &str) -> Result<Document> {
        let path = self.path(raw, true)?;
        read_document(&path, |op, args| self.call(op, args))
    }

    pub fn call(&self, op: &str, args: Value) -> Result<Value> {
        let exe = self
            .server
            .as_ref()
            .context("word-server was not found next to Word Studio")?;
        let workspace = normalize(&self.root.to_string_lossy())?;
        let mut payload = serde_json::to_vec(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": format!("word__{op}"), "arguments": args, "workspace_root": workspace}
        }))?;
        payload.push(b'\n');
        let mut cmd = Command::new(exe);
        cmd.arg("--tool")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut child = cmd.spawn().context("Start word-server")?;
        let written = child
            .stdin
            .take()
            .context("No word-server stdin")?
            .write_all(&payload);
        // Reap even if the process exited before reading our request.
        let output = child.wait_with_output().context("Wait for word-server")?;
        let response: Value = serde_json::from_slice(&output.stdout).with_context(|| {
            let stderr = String::from_utf8_lossy(&output.stderr);
            format!(
                "word-server returned invalid JSON ({}): {}",
                output.status,
                stderr.chars().take(280).collect::<String>()
            )
        })?;
        if let Some(error) = response.get("error") {
            bail!(
                "{}",
                error["message"].as_str().unwrap_or("Word tool failed")
            );
        }
        written.context("Send Word tool request")?;
        ensure!(
            output.status.success() && response["jsonrpc"] == "2.0" && response["id"] == 1,
            "Invalid Word RPC response"
        );
        response
            .get("result")
            .filter(|v| !v.is_null())
            .cloned()
            .context("Missing Word tool result")
    }
}

fn find_server() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("QUICKAGENT_WORD_SERVER")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return path.canonicalize().ok();
    }
    let bin = if cfg!(windows) {
        "word-server.exe"
    } else {
        "word-server"
    };
    let exe = std::env::current_exe().ok();
    let cwd = std::env::current_dir().ok();
    exe.as_deref()
        .and_then(Path::parent)
        .map(|dir| dir.join(bin))
        .into_iter()
        .chain(cwd.iter().flat_map(|d| {
            [
                d.join("bin").join(bin),
                d.join("bundled_plugins/word/bin").join(bin),
            ]
        }))
        .find(|p| p.is_file())
}

fn is_docx(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("docx"))
}

pub fn normalize(raw: &str) -> Result<String> {
    let raw = raw.trim();
    let uri = raw
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case("file://"));
    let mut path = if uri {
        let value = urlencoding::decode(&raw[7..]).context("Invalid file URI")?;
        if let Some(s) = value.strip_prefix("localhost/") {
            format!("/{s}")
        } else if value.starts_with('/') {
            value.into_owned()
        } else {
            format!("//{value}")
        }
    } else {
        raw.to_owned()
    }
    .replace('\\', "/");
    if let Some(rest) = path.strip_prefix("//?/") {
        path = if rest
            .get(..4)
            .is_some_and(|s| s.eq_ignore_ascii_case("UNC/"))
        {
            format!("//{}", &rest[4..])
        } else {
            rest.to_owned()
        };
    }
    if path.as_bytes().get(2) == Some(&b':')
        && path.starts_with('/')
        && path.as_bytes().get(1).is_some_and(u8::is_ascii_alphabetic)
        && path.as_bytes().get(3) == Some(&b'/')
    {
        path.remove(0);
    }
    ensure!(
        !path.contains('\0') && !path.starts_with("//./"),
        "Invalid document path"
    );
    Ok(path)
}

pub fn workspace_path(root: &Path, raw: &str, existing: bool) -> Result<String> {
    let normalized = normalize(raw)?;
    ensure!(
        !normalized.ends_with('/') && !normalized.split('/').any(|c| c == ".."),
        "Invalid .docx path or parent traversal"
    );
    let mut parts = normalized.split('/');
    let first = parts.next().unwrap_or_default();
    let drive =
        first.len() == 2 && first.ends_with(':') && first.as_bytes()[0].is_ascii_alphabetic();
    ensure!(
        (!first.contains(':') || (drive && normalized.as_bytes().get(2) == Some(&b'/')))
            && parts.all(|s| !s.contains(':')),
        "Invalid path prefix or alternate data stream"
    );
    if !cfg!(windows) {
        ensure!(
            !drive && !normalized.starts_with("//"),
            "Windows absolute paths require Windows"
        );
    }
    let name = Path::new(&normalized);
    ensure!(is_docx(name), "Choose a .docx file");
    let root = root.canonicalize().context("Resolve workspace")?;
    let mut candidate = if name.is_absolute() {
        name.to_owned()
    } else {
        root.join(name)
    };
    let input_name = candidate.file_name().context("No filename")?.to_owned();
    let parent = candidate
        .parent()
        .context("No parent directory")?
        .canonicalize()
        .context("Resolve document directory")?;
    ensure!(
        parent.starts_with(&root),
        "The document must be inside the workspace"
    );
    candidate = parent.join(input_name);
    match fs::symlink_metadata(&candidate) {
        Ok(meta) if existing => ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "Choose a regular .docx file"
        ),
        Ok(_) => bail!("A file with this name already exists"),
        Err(e) if !existing && e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(e).context("Open document file"),
    }
    let rel = candidate.strip_prefix(root)?;
    normalize(rel.to_str().context("Filename is not Unicode")?)
}

#[derive(Clone)]
pub struct Kernel {
    base: String,
    plugin: String,
    token: Option<String>,
    workspace: Option<String>,
    http: reqwest::Client,
}

impl Kernel {
    pub fn new(args: &StudioLaunchArgs, workspace: Option<&Workspace>) -> Option<Self> {
        Some(Self {
            base: args.kernel_url.as_ref()?.trim_end_matches('/').to_owned(),
            plugin: args.plugin_id.clone(),
            token: args.auth_token.clone(),
            workspace: workspace.and_then(|w| normalize(&w.root.to_string_lossy()).ok()),
            http: reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(4))
                .build()
                .ok()?,
        })
    }

    fn url(&self, endpoint: &str) -> String {
        format!(
            "{}/agent/skill-packages/{}/{endpoint}",
            self.base,
            urlencoding::encode(&self.plugin)
        )
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        if let Some(token) = &self.token {
            req.header("x-quickagent-token", token)
        } else {
            req
        }
    }

    pub async fn poll(&self, after: u64) -> Option<ActionBatch> {
        self.auth(self.http.get(self.url("studio-actions")))
            .query(&[("after_seq", after)])
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()
    }

    pub async fn sync(&self, badge: String, detail: String, prompt: String) -> Result<()> {
        self.auth(self.http.post(self.url("studio-context")))
            .json(&json!({
                "plugin_id": self.plugin, "workspace_root": self.workspace,
                "badge": badge, "detail": detail, "prompt_text": prompt
            }))
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires QUICKAGENT_WORD_SERVER pointing to the bundled word-server"]
    fn bundled_server_round_trip_including_unicode_fragments() {
        let dir = tempfile::tempdir().unwrap();
        let ws = Workspace {
            root: dir.path().to_owned(),
            server: find_server(),
        };
        let long = "漢".repeat(100_000);
        let seed = json!({"path":"Report.docx","overwrite":false,"blocks":[
            {"id":"h","type":"heading","level":1,"runs":[{"text":"Risk review"}]},
            {"id":"p","type":"paragraph","runs":[{"text":"Alpha ","bold":true},{"text":"status","italic":true}]},
            {"id":"t","type":"table","rows":[{"id":"r","cells":[{"id":"c","blocks":[
                {"id":"cp","type":"paragraph","runs":[{"text":"Open"}]},
                {"id":"cp2","type":"paragraph","runs":[{"text":"Retained note"}]}
            ]}]}]},
            {"id":"long","type":"paragraph","runs":[{"text":long}]},
            {"id":"tail","type":"paragraph","runs":[{"text":"Tail"}]}
        ]});
        assert_eq!(
            ws.call("create_docx", seed.clone()).unwrap()["created"],
            true
        );
        assert!(ws.call("create_docx", seed).is_err());
        let doc = ws.open("Report.docx").unwrap();
        assert_eq!(doc.outline[0].id, "h");
        assert_eq!(doc.blocks.len(), 5);
        assert_eq!(doc.blocks[3].text(), long);
        assert_eq!(doc.blocks[4].id, "tail");
        let mut args = doc.block("p").unwrap().replacement("Alpha progress");
        args["path"] = json!("Report.docx");
        args["block_id"] = json!("p");
        ws.call("replace_block", args).unwrap();
        ws.call(
            "update_table_cell",
            json!({"path":"Report.docx","table_id":"t","row":0,"col":0,"text":"Ready"}),
        )
        .unwrap();
        ws.call(
            "insert_blocks",
            json!({"path":"Report.docx","after_block_id":"h","blocks":[
                {"id":"intro","type":"paragraph","runs":[{"text":"Draft text"}]}
            ]}),
        )
        .unwrap();
        let mut search =
            json!({"path":"Report.docx","query":"Draft","replacement":"Final","dry_run":true});
        assert_eq!(
            ws.call("search_replace", search.clone()).unwrap()["matches"],
            1
        );
        assert_eq!(
            ws.open("Report.docx")
                .unwrap()
                .block("intro")
                .unwrap()
                .text(),
            "Draft text"
        );
        search["dry_run"] = json!(false);
        ws.call("search_replace", search).unwrap();
        ws.call(
            "delete_blocks",
            json!({"path":"Report.docx","block_ids":["tail"]}),
        )
        .unwrap();
        let doc = ws.open("Report.docx").unwrap();
        assert_eq!(doc.blocks[1].id, "intro");
        assert_eq!(doc.blocks[1].text(), "Final text");
        assert_eq!(doc.cell("t", 0, 0).unwrap().text(), "Ready\nRetained note");
        assert_eq!(doc.block("long").unwrap().text(), long);
        assert!(doc.block("tail").is_none());
        let para = doc.block("p").unwrap();
        assert_eq!(para.text(), "Alpha progress");
        assert_eq!(para.runs[0].style["bold"], true);
        assert_eq!(para.runs[1].style["italic"], true);
    }

    #[tokio::test]
    async fn kernel_poll_tolerates_404_and_context_checks_http_status() {
        use std::{
            io::{BufRead, BufReader, Read},
            net::TcpListener,
        };
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = server.local_addr().unwrap();
        let mut args = StudioLaunchArgs::default_for("word");
        args.kernel_url = Some(format!("http://{addr}"));
        args.auth_token = Some("test-token".to_owned());
        let kernel = Kernel::new(&args, None).unwrap();
        let join = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for (status, body) in [
                ("404 Not Found", "{}"),
                (
                    "200 OK",
                    r#"{"latest_seq":7,"actions":[{"seq":7,"action":"focus_view","params":{"block_id":"p"}}]}"#,
                ),
                ("200 OK", "{}"),
            ] {
                let (mut conn, _) = server.accept().unwrap();
                conn.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut read = BufReader::new(&mut conn);
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    read.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    headers.push_str(&line);
                }
                let size = headers
                    .lines()
                    .find_map(|l| {
                        l.to_ascii_lowercase()
                            .strip_prefix("content-length:")?
                            .trim()
                            .parse::<usize>()
                            .ok()
                    })
                    .unwrap_or(0);
                let mut request = vec![0; size];
                read.read_exact(&mut request).unwrap();
                requests.push((headers, request));
                write!(conn, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            requests
        });
        assert!(kernel.poll(0).await.is_none());
        let batch = kernel.poll(4).await.unwrap();
        assert_eq!(batch.latest_seq, 7);
        assert_eq!(batch.actions[0].params["block_id"], "p");
        kernel
            .sync("Report".to_owned(), "p".to_owned(), "Excerpt".to_owned())
            .await
            .unwrap();
        let requests = join.join().unwrap();
        assert!(
            requests[0]
                .0
                .starts_with("GET /agent/skill-packages/word/studio-actions?after_seq=0 ")
        );
        assert!(
            requests[1]
                .0
                .starts_with("GET /agent/skill-packages/word/studio-actions?after_seq=4 ")
        );
        assert!(
            requests[2]
                .0
                .starts_with("POST /agent/skill-packages/word/studio-context ")
        );
        assert!(
            requests
                .iter()
                .all(|(headers, _)| headers.contains("x-quickagent-token: test-token"))
        );
        let context: Value = serde_json::from_slice(&requests[2].1).unwrap();
        assert_eq!(context["prompt_text"], "Excerpt");
    }

    #[test]
    fn windows_paths_and_file_uris_are_normalized() {
        assert_eq!(
            normalize(r"\\?\c:\Docs\Report.docx").unwrap(),
            "c:/Docs/Report.docx"
        );
        assert_eq!(
            normalize(r"\\?\UNC\host\share\Report.docx").unwrap(),
            "//host/share/Report.docx"
        );
        assert_eq!(
            normalize("file:///C:/Docs/Quarter%201.docx").unwrap(),
            "C:/Docs/Quarter 1.docx"
        );
        assert_eq!(
            normalize("file://host/share/Report.docx").unwrap(),
            "//host/share/Report.docx"
        );
    }

    #[test]
    fn workspace_validation_and_scan() {
        let root = tempfile::tempdir().unwrap();
        for name in [
            "Docs",
            "target-gpt",
            "bundled_plugins",
            "node_modules",
            ".git",
        ] {
            fs::create_dir(root.path().join(name)).unwrap();
            fs::write(root.path().join(name).join("A.DOCX"), []).unwrap();
        }
        let ws = Workspace {
            root: root.path().to_owned(),
            server: None,
        };
        assert_eq!(ws.files(), ["Docs/A.DOCX"]);
        assert_eq!(ws.path(r"Docs\A.DOCX", true).unwrap(), "Docs/A.DOCX");
        assert!(ws.path(r"Docs\..\A.docx", false).is_err());
        assert!(ws.path(r"C:Docs\A.docx", false).is_err());
        assert!(ws.path(r"Docs\A.docx:stream.docx", false).is_err());
        assert!(ws.path("Docs/A.DOCX", false).is_err());
        assert!(ws.path("Docs/New.docx", false).is_ok());
        let outside = tempfile::tempdir().unwrap();
        assert!(
            ws.path(&outside.path().join("New.docx").to_string_lossy(), false)
                .is_err()
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path(), root.path().join("link")).unwrap();
            assert!(ws.path("link/New.docx", false).is_err());
        }
    }
}
