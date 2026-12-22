use super::{Desk, MainDraftKey, PreviewNote, span};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Read;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct RagHit {
    pub origin: String,
    pub doc: String,
    pub chunk: String,
    pub name: String,
    pub location: String,
    pub snippet: String,
    pub previous: String,
    pub next: String,
    pub hash: String,
    pub version: u64,
    pub page: u64,
    pub review: bool,
}
#[derive(Clone, Debug)]
pub enum RagAction {
    List(Option<Box<PreviewNote>>),
    Candidates(String, Vec<RagHit>, bool),
    Open(Box<PreviewNote>, Vec<RagHit>, usize),
    Back,
    Bind(usize),
    Remove(usize),
    Loaded(String, Result<Current, String>),
    Page,
    Image(String, Result<iced::widget::image::Handle, String>),
}
#[derive(Default)]
pub struct RagState {
    pub job: String,
    pub owner: Option<MainDraftKey>,
    pub hits: Vec<RagHit>,
    pub missing: bool,
    pub selected: Vec<RagHit>,
    pub index: usize,
    pub now: Option<Result<Current, String>>,
    pub image: Option<Result<iced::widget::image::Handle, String>>,
    pub loading: bool,
}
impl RagState {
    pub fn clear(&mut self) {
        *self = Self::default()
    }
}
#[derive(Debug, Clone)]
pub struct Current {
    pub text: String,
    pub changed: bool,
    pub page: u64,
    pub version: u64,
}
fn field(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().trim().to_string()
}
pub fn configured() -> String {
    ["RAG_V2_BASE_URL", "RAG_BASE_URL"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:9100".into())
        .trim_end_matches('/')
        .to_owned()
}
impl RagHit {
    pub fn excerpt(&self) -> Value {
        serde_json::json!({"文件":self.name,"位置":self.location,"摘录":self.snippet,"片段":self.chunk,"版本":self.version})
    }
    pub fn from_tool(v: &Value) -> Vec<Self> {
        let v = if v.get("text_matches").is_some() {
            v
        } else if v.get("data").is_some() {
            &v["data"]
        } else {
            &v["result"]
        };
        if v["ok"] == false || v["evidence_status"] == "blocked" {
            return vec![];
        }
        let origin = field(v, "base_url").trim_end_matches('/').to_string();
        v["text_matches"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let doc = field(r, "doc_id");
                let chunk = field(r, "chunk_id");
                let snippet = ["snippet", "content", "text"]
                    .iter()
                    .map(|k| field(r, k))
                    .find(|s| !s.is_empty())?;
                if doc.is_empty() || chunk.is_empty() || r["retrieval_enabled"] == false {
                    return None;
                }
                let page = r["page_start"].as_u64().unwrap_or_default();
                let end = r["page_end"].as_u64().unwrap_or_default();
                let mut at = vec![];
                for key in ["library_name", "section_path", "section_title"] {
                    if let Some(items) = r[key].as_array() {
                        at.extend(items.iter().filter_map(|x| x.as_str().map(String::from)))
                    } else if !field(r, key).is_empty() {
                        at.push(field(r, key))
                    }
                }
                if page > 0 {
                    at.push(if end > page {
                        format!("第 {page} 至 {end} 页")
                    } else {
                        format!("第 {page} 页")
                    })
                }
                if at.is_empty() {
                    at.push(format!("片段 {chunk}"))
                }
                Some(Self {
                    origin: origin.clone(),
                    doc: doc.clone(),
                    chunk,
                    name: r["filename"].as_str().unwrap_or(&doc).into(),
                    location: at.join(" · "),
                    snippet,
                    previous: field(r, "prev_snippet"),
                    next: field(r, "next_snippet"),
                    hash: field(r, "content_hash"),
                    version: r["content_version"].as_u64().unwrap_or_default(),
                    page,
                    review: v["verification_incomplete"] == true
                        || v["block_auto_signoff"] == true
                        || v["evidence_status"] != "sufficient"
                        || r["needs_human_review"] == true,
                })
            })
            .collect()
    }
    fn fetch(&self, page: bool, base: &str) -> Result<Vec<u8>> {
        ensure!(
            !self.origin.is_empty() && self.origin == base,
            "检索来源与当前知识库不一致，仅显示当时摘录"
        );
        let mut url = reqwest::Url::parse(base)?;
        ensure!(
            matches!(url.scheme(), "http" | "https")
                && url.host_str() != Some("10.83.252.3")
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "知识库地址不可用"
        );
        for key in [&self.doc, &self.chunk] {
            ensure!(
                !matches!(key.as_str(), "" | "." | "..")
                    && !key.contains(['/', '\\', '?', '#', '%']),
                "资料编号无效"
            );
        }
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| anyhow::anyhow!("地址无效"))?;
            path.pop_if_empty()
                .extend(["api", "v1", "documents", &self.doc]);
            if page {
                ensure!(self.page > 0, "缺少页码");
                path.extend(["pages", &self.page.to_string(), "evidence"]);
            } else {
                path.extend(["chunks", &self.chunk]);
            }
        }
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(12))
            .build()?;
        let mut req = client.get(url);
        if base == configured()
            && let Some(k) = ["RAG_V2_API_KEY", "RAG_API_KEY"]
                .iter()
                .filter_map(|k| std::env::var(k).ok())
                .find(|s| !s.trim().is_empty())
        {
            req = req.bearer_auth(k.trim());
        }
        let resp = req
            .send()
            .map_err(|_| anyhow::anyhow!("知识库连接失败，保留检索快照"))?;
        ensure!(
            resp.status().is_success(),
            "知识库返回 {}，资料可能未归档或无权查看",
            resp.status().as_u16()
        );
        let mut buf = vec![];
        resp.take(16 * 1024 * 1024 + 1).read_to_end(&mut buf)?;
        ensure!(buf.len() <= 16 * 1024 * 1024, "原文超过预览大小限制");
        Ok(buf)
    }
    pub fn image(&self) -> Result<iced::widget::image::Handle> {
        let data = self.fetch(true, &configured())?;
        ensure!(
            data.starts_with(&[255, 216, 255]) || data.starts_with(b"\x89PNG"),
            "没有可用的原页图"
        );
        Ok(iced::widget::image::Handle::from_bytes(data))
    }
    pub fn current(&self, base: &str) -> Result<Current> {
        let data = self.fetch(false, base)?;
        self.verify(&serde_json::from_slice(&data)?)
    }
    pub fn verify(&self, v: &Value) -> Result<Current> {
        ensure!(
            v["doc_id"] == self.doc && v["chunk_id"] == self.chunk,
            "返回的资料编号不符"
        );
        ensure!(v["retrieval_enabled"] == true, "本片段当前不可检索，请核实");
        let text = v["content"]
            .as_str()
            .filter(|x| !x.trim().is_empty())
            .context("未返回原文")?
            .to_owned();
        let version = v["content_version"].as_u64().unwrap_or_default();
        let page = v["page_start"].as_u64().unwrap_or_default();
        let changed = (!self.hash.is_empty() && self.hash != field(v, "content_hash"))
            || (self.version > 0 && self.version != version)
            || text.trim() != self.snippet.trim()
            || (self.page > 0 && page != self.page);
        Ok(Current {
            text,
            version,
            page,
            changed,
        })
    }
}
impl Desk {
    pub fn cited(&self, n: &PreviewNote, body: Option<&str>) -> Vec<RagHit> {
        self.journal
            .citations
            .iter()
            .filter(|(a, _)| {
                a.quote.path == n.quote.path
                    && a.quote.version == n.quote.version
                    && ((a.anchor == n.anchor && a.quote.text==n.quote.text)
                        || body
                            .is_some_and(|s| matches!((span(s,a),span(s,n)),(Ok(x),Ok(y)) if x==y || (a.id.starts_with("auto-") && x.start<=y.start && y.end<=x.end))))
            })
            .map(|(_, c)| c.clone())
            .collect()
    }
}
