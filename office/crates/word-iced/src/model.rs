use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub text: String,
    #[serde(flatten)]
    pub style: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Block {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub runs: Vec<Run>,
    #[serde(default)]
    pub align: String,
    #[serde(default)]
    pub level: usize,
    #[serde(default)]
    pub ordered: bool,
    #[serde(default)]
    pub rows: Vec<Row>,
    #[serde(default)]
    pub alt: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Row {
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Cell {
    pub blocks: Vec<Block>,
}

impl Block {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }

    pub fn editable(&self) -> bool {
        matches!(self.kind.as_str(), "paragraph" | "heading" | "list_item")
    }

    pub fn label(&self) -> &'static str {
        match self.kind.as_str() {
            "heading" => "Heading",
            "paragraph" => "Paragraph",
            "list_item" => "List item",
            "table" => "Table",
            "image" => "Image",
            "page_break" => "Page break",
            _ => "Document block",
        }
    }

    // Keep original formatting on unchanged characters and inherit the first
    // affected run's style for the changed span. Plain text delegates the common
    // single-style case to the backend, which can keep native OOXML properties.
    pub fn replacement(&self, edited: &str) -> Value {
        if self.runs.len() < 2 || self.runs.windows(2).all(|r| r[0].style == r[1].style) {
            return json!({"text": edited});
        }
        let original = self.text();
        let prefix: usize = original
            .chars()
            .zip(edited.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let suffix: usize = original[prefix..]
            .chars()
            .rev()
            .zip(edited[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let end = original.len() - suffix;
        let mut pos = 0;
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut inherited = None;
        for run in &self.runs {
            let next = pos + run.text.len();
            if pos < prefix {
                before.push(styled(run, &run.text[..next.min(prefix) - pos]));
            }
            if next > prefix && inherited.is_none() {
                inherited = Some(run);
            }
            if next > end {
                after.push(styled(run, &run.text[end.saturating_sub(pos)..]));
            }
            pos = next;
        }
        let changed = &edited[prefix..edited.len() - suffix];
        if !changed.is_empty() {
            before.push(styled(
                inherited.unwrap_or_else(|| self.runs.last().unwrap()),
                changed,
            ));
        }
        before.extend(after);
        if before.is_empty() {
            json!({"text": edited})
        } else {
            json!({"runs": before})
        }
    }
}

fn styled(run: &Run, text: &str) -> Run {
    let keys = [
        "bold",
        "italic",
        "underline",
        "strike",
        "color",
        "fontSizePt",
        "fontFamily",
    ];
    Run {
        text: text.to_owned(),
        style: run
            .style
            .iter()
            .filter(|(key, value)| keys.contains(&key.as_str()) && !value.is_null())
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    }
}

impl Cell {
    pub fn text(&self) -> String {
        self.blocks
            .iter()
            .map(Block::text)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Heading {
    pub id: String,
    pub level: usize,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct Document {
    pub path: Option<String>,
    pub outline: Vec<Heading>,
    pub blocks: Vec<Block>,
    pub words: usize,
    pub tables: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub id: String,
    pub cell: Option<(usize, usize)>,
}

impl Selection {
    pub fn block(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            cell: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct FocusParams {
    pub path: Option<String>,
    pub block_id: Option<String>,
    pub heading: Option<String>,
    pub table_id: Option<String>,
    pub row: Option<usize>,
    pub col: Option<usize>,
    pub query: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StudioAction {
    pub seq: u64,
    pub action: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ActionBatch {
    pub latest_seq: u64,
    pub actions: Vec<StudioAction>,
}

impl Document {
    pub fn block(&self, id: &str) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    pub fn cell(&self, id: &str, row: usize, col: usize) -> Option<&Cell> {
        self.block(id)?.rows.get(row)?.cells.get(col)
    }

    pub fn accepts(&self, selection: &Selection) -> bool {
        match selection.cell {
            Some((row, col)) => self.cell(&selection.id, row, col).is_some(),
            None => self.block(&selection.id).is_some(),
        }
    }

    pub fn heading_at(&self, id: &str) -> Option<&Heading> {
        let index = self.blocks.iter().position(|b| b.id == id)?;
        self.blocks[..=index]
            .iter()
            .rev()
            .find_map(|b| self.outline.iter().find(|h| h.id == b.id))
    }

    pub fn locate(&self, p: &FocusParams) -> Option<Selection> {
        if let (Some(id), Some(row), Some(col)) = (&p.table_id, p.row, p.col)
            && self.cell(id, row, col).is_some()
        {
            return Some(Selection {
                id: id.clone(),
                cell: Some((row, col)),
            });
        }
        if let Some(id) = &p.block_id
            && self.block(id).is_some()
        {
            return Some(Selection::block(id));
        }
        if let Some(query) = p
            .heading
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let q = query.to_lowercase();
            let hits = self.outline.iter().filter(|h| self.block(&h.id).is_some());
            if let Some(h) = hits
                .clone()
                .find(|h| h.text.trim().to_lowercase() == q)
                .or_else(|| hits.clone().find(|h| h.text.to_lowercase().contains(&q)))
            {
                return Some(Selection::block(&h.id));
            }
        }
        let query = p.query.as_deref()?.trim().to_lowercase();
        if query.is_empty() {
            return None;
        }
        for block in &self.blocks {
            if block.text().to_lowercase().contains(&query)
                || block.alt.to_lowercase().contains(&query)
            {
                return Some(Selection::block(&block.id));
            }
            for (row, entry) in block.rows.iter().enumerate() {
                if let Some(col) = entry
                    .cells
                    .iter()
                    .position(|c| c.text().to_lowercase().contains(&query))
                {
                    return Some(Selection {
                        id: block.id.clone(),
                        cell: Some((row, col)),
                    });
                }
            }
        }
        None
    }
}

pub fn read_document(
    path: &str,
    mut call: impl FnMut(&str, Value) -> Result<Value>,
) -> Result<Document> {
    let (outline, meta) = read_pages("outline", |i, n| call("get_outline", page_args(path, i, n)))?;
    let (blocks, _): (Vec<Block>, _) =
        read_pages("blocks", |i, n| call("read_blocks", page_args(path, i, n)))?;
    let ids = blocks.iter().map(|b| &b.id).collect::<HashSet<_>>();
    ensure!(
        ids.len() == blocks.len(),
        "Word server returned duplicate block IDs"
    );
    Ok(Document {
        path: Some(path.to_owned()),
        outline,
        blocks,
        words: meta["word_count"].as_u64().unwrap_or_default() as usize,
        tables: meta["table_count"].as_u64().unwrap_or_default() as usize,
    })
}

fn page_args(path: &str, index: usize, offset: usize) -> Value {
    json!({"path": path, "start_index": index, "limit": 100, "fragment_offset": offset})
}

fn read_pages<T: DeserializeOwned>(
    key: &str,
    mut fetch: impl FnMut(usize, usize) -> Result<Value>,
) -> Result<(Vec<T>, Value)> {
    let mut result = Vec::new();
    let mut meta = Value::Null;
    let mut fragment = String::new();
    let mut index = 0;
    let mut offset = 0;
    for _ in 0..10_000 {
        let mut page = fetch(index, offset)?;
        if meta.is_null() {
            meta = json!({"word_count": page["word_count"], "table_count": page["table_count"]});
        }
        let mut entries: Vec<T> =
            serde_json::from_value(page[key].take()).context("Invalid Word page items")?;
        result.append(&mut entries);
        if !page["fragment"].is_null() {
            let piece = page["fragment"]["text"]
                .as_str()
                .context("Missing Word fragment text")?;
            ensure!(
                fragment.len() + piece.len() <= 64 * 1024 * 1024,
                "A Word block exceeds 64 MiB"
            );
            fragment.push_str(piece);
            if let Some(next) = page["fragment"]["next_fragment_offset"]
                .as_u64()
                .or_else(|| page["next_fragment_offset"].as_u64())
            {
                ensure!(next as usize > offset, "Word fragment did not advance");
                offset = next as usize;
                if let Some(item_index) = page["fragment"]["index"].as_u64() {
                    ensure!(item_index as usize >= index, "Invalid Word fragment index");
                    index = item_index as usize;
                }
                continue;
            }
            result
                .push(serde_json::from_str(&fragment).context("Invalid completed Word fragment")?);
            fragment.clear();
        } else {
            ensure!(offset == 0, "Word fragment ended without a final chunk");
        }
        let Some(next) = page["next_index"].as_u64() else {
            return Ok((result, meta));
        };
        ensure!(next as usize > index, "Word pagination did not advance");
        index = next as usize;
        offset = 0;
    }
    anyhow::bail!("Word pagination exceeded the request limit")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_and_blocks_follow_page_and_fragment_cursors() {
        let raw = json!({"id":"b", "type":"paragraph", "runs":[{"text":"café 中文"}]}).to_string();
        let split = raw.find('中').unwrap();
        let doc = read_document("docs/report.docx", |op, args| {
            let cursor = (args["start_index"].as_u64().unwrap(), args["fragment_offset"].as_u64().unwrap());
            Ok(match (op, cursor) {
                ("get_outline", (0, 0)) => json!({"outline":[{"id":"a", "level":1, "text":"Intro"}], "word_count":7, "table_count":0, "next_index":1}),
                ("get_outline", (1, 0)) => json!({"outline":[{"id":"c", "level":2, "text":"Details"}]}),
                ("read_blocks", (0, 0)) => json!({"blocks":[{"id":"a", "type":"heading"}], "next_index":1}),
                ("read_blocks", (1, 0)) => json!({"blocks":[], "fragment":{"text":&raw[..split]}, "next_fragment_offset":split}),
                ("read_blocks", (1, n)) if n as usize == split => json!({"blocks":[], "fragment":{"text":&raw[split..]}, "next_index":2}),
                ("read_blocks", (2, 0)) => json!({"blocks":[{"id":"c", "type":"heading"}]}),
                _ => panic!("unexpected page {op} {cursor:?}"),
            })
        }).unwrap();
        assert_eq!(doc.outline.len(), 2);
        assert_eq!(
            doc.blocks.iter().map(|b| b.id.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert_eq!(doc.blocks[1].text(), "café 中文");
        assert_eq!(doc.words, 7);
    }

    #[test]
    fn repeated_cursor_is_an_error() {
        let result = read_pages::<Block>("blocks", |_, _| Ok(json!({"blocks":[], "next_index":0})));
        assert!(result.is_err());
    }

    #[test]
    fn replacement_keeps_unaffected_run_styles_and_unicode() {
        let block: Block = serde_json::from_value(json!({"id":"p", "type":"paragraph", "runs":[
            {"text":"Café ", "bold":true}, {"text":"漢字", "italic":true}, {"text":" end", "underline":true}
        ]})).unwrap();
        let new = block.replacement("Café 世界 end");
        assert_eq!(new["runs"][0], json!({"text":"Café ", "bold":true}));
        assert_eq!(new["runs"][1], json!({"text":"世界", "italic":true}));
        assert_eq!(new["runs"][2], json!({"text":" end", "underline":true}));
    }
}
