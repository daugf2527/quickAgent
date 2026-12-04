use crate::model::{COLS, Cell, ROWS, address, bounds, coord, workspace_file};
use anyhow::{Context, Result, bail, ensure};
use excel_editor_engine::{
    codec::{self, MAX_FILE},
    formula::recalculate,
    model::{MAX_SELECTION, Range, Value as CellValue, Workbook},
    ops::{self, Input, Operation},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Debug)]
pub struct OpenFile {
    pub path: PathBuf,
    bytes: Arc<[u8]>,
}

pub fn blank() -> Value {
    json!(Workbook::blank())
}

fn read_xlsx(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_FILE, "工作簿超过 32 MiB");
    Ok(bytes)
}

pub fn open(root: &Path, raw: &str) -> Result<(OpenFile, Value, Option<String>)> {
    let path = workspace_file(root, raw, true)?;
    let bytes = read_xlsx(&path)?;
    let mut book = codec::decode(&bytes).context("无法读取 .xlsx 工作簿")?;
    // Snapshots share the original package through the editor, not in each undo entry.
    let source = book.source.take();
    Ok((
        OpenFile {
            path,
            bytes: bytes.into(),
        },
        serde_json::to_value(book)?,
        source,
    ))
}

pub fn save(
    root: &Path,
    raw: &str,
    book: Value,
    source: Option<String>,
    previous: Option<OpenFile>,
) -> Result<OpenFile> {
    let path = workspace_file(root, raw, previous.is_some())?;
    let mut book: Workbook = serde_json::from_value(book)?;
    book.source = source;
    let bytes = codec::encode(&book).context("无法生成 .xlsx 工作簿")?;
    ensure!(bytes.len() <= MAX_FILE, "保存后的工作簿将超过 32 MiB");
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("缺少保存目录")?)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    if let Some(previous) = previous {
        ensure!(
            previous.path == path && read_xlsx(&path)?.as_slice() == previous.bytes.as_ref(),
            "文件已被外部修改，请使用「另存为」保留当前修改"
        );
        temp.persist(&path).context("无法覆盖原工作簿")?;
    } else {
        temp.persist_noclobber(&path)
            .context("无法保存新文件，请使用未被占用的路径")?;
    }
    Ok(OpenFile {
        path,
        bytes: bytes.into(),
    })
}

pub enum Edit {
    Operation(Value),
    Clear(Cell, Cell),
    Paste(Cell, String),
    Sort(Cell, Cell, bool),
}

pub fn edit(book: Value, sheet: usize, edit: Edit) -> Result<Value> {
    let mut book: Workbook = serde_json::from_value(book)?;
    let sheet_name = book.sheets.get(sheet).context("找不到工作表")?.name.clone();
    match edit {
        Edit::Operation(op) => ops::apply(&mut book, serde_json::from_value::<Operation>(op)?)?,
        Edit::Clear(a, b) => {
            let writes = book.sheets[sheet]
                .cells
                .iter()
                .filter(|(key, cell)| {
                    !cell.raw.is_empty()
                        && coord(key).is_some_and(|p| crate::model::in_range(p, a, b))
                })
                .map(|(key, _)| (key.clone(), Input::Blank))
                .collect();
            ops::write_cells(&mut book, &sheet_name, writes)?;
        }
        Edit::Paste(start, text) => {
            let rows = parse_tsv(&text)?;
            let mut writes = std::collections::BTreeMap::new();
            for (r, row) in rows.into_iter().enumerate() {
                for (c, field) in row.into_iter().enumerate() {
                    let dest = (start.0 + r, start.1 + c);
                    ensure!(dest.0 < ROWS && dest.1 < COLS, "粘贴区域超出了工作表范围");
                    writes.insert(address(dest), Input::Text(field));
                }
            }
            ops::write_cells(&mut book, &sheet_name, writes)?;
        }
        Edit::Sort(a, b, ascending) => {
            sort_rows(&mut book, sheet, a, b, ascending)?;
            recalculate(&mut book);
        }
    }
    book.validate()?;
    Ok(serde_json::to_value(book)?)
}

const MAX_CLIPBOARD: usize = 8 * 1024 * 1024;

pub fn copy_values(sheet: &Value, a: Cell, b: Cell) -> Result<String> {
    let ((r0, c0), (r1, c1)) = bounds(a, b);
    ensure!(
        ((r1 - r0 + 1) as u64) * ((c1 - c0 + 1) as u64) <= MAX_SELECTION,
        "选区过大，无法复制"
    );
    let mut result = String::new();
    for r in r0..=r1 {
        if r != r0 {
            result.push('\n');
        }
        for c in c0..=c1 {
            if c != c0 {
                result.push('\t');
            }
            let cell = &sheet["cells"][address((r, c))];
            let mut field = match &cell["value"] {
                Value::String(s) => s.clone(),
                Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
                Value::Number(n) => n.as_f64().map(|n| n.to_string()).unwrap_or_default(),
                _ => String::new(),
            };
            // Keep text values as text when pasted back into the worksheet.
            if cell["value"].is_string()
                && !matches!(excel_editor_engine::model::Cell::from_raw(field.clone()).value,
                    CellValue::Text(ref parsed) if parsed == &field)
            {
                field.insert(0, '\'');
            }
            if field.contains(['\t', '\r', '\n', '"']) {
                result.push('"');
                result.push_str(&field.replace('"', "\"\""));
                result.push('"');
            } else {
                result.push_str(&field);
            }
            ensure!(result.len() <= MAX_CLIPBOARD, "选区过大，无法复制");
        }
    }
    Ok(result)
}

fn parse_tsv(text: &str) -> Result<Vec<Vec<String>>> {
    ensure!(text.len() <= MAX_CLIPBOARD, "剪贴板内容超过 8 MiB");
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut closed = false;
    let mut count = 0;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if quoted => {
                if chars.next_if_eq(&'"').is_some() {
                    field.push('"');
                } else {
                    quoted = false;
                    closed = true;
                }
            }
            _ if quoted => field.push(ch),
            '"' if field.is_empty() && !closed => quoted = true,
            '\t' | '\r' | '\n' => {
                count += 1;
                ensure!(count <= MAX_SELECTION, "要粘贴的单元格太多");
                row.push(std::mem::take(&mut field));
                closed = false;
                if ch != '\t' {
                    if ch == '\r' {
                        chars.next_if_eq(&'\n');
                    }
                    rows.push(std::mem::take(&mut row));
                }
            }
            _ if closed => bail!("剪贴板中的单元格引号格式无效"),
            _ => field.push(ch),
        }
    }
    ensure!(!quoted, "剪贴板中的单元格缺少结束引号");
    if rows.is_empty() || !row.is_empty() || !field.is_empty() || closed {
        ensure!(count < MAX_SELECTION, "要粘贴的单元格太多");
        row.push(field);
        rows.push(row);
    }
    Ok(rows)
}

fn sort_rows(book: &mut Workbook, sheet: usize, a: Cell, b: Cell, asc: bool) -> Result<()> {
    let (lo, hi) = bounds(a, b);
    let area = Range::parse(&format!("{}:{}", address(lo), address(hi)))?;
    ensure!(lo.0 < hi.0, "请选择至少两行数据再排序");
    ensure!(area.size() <= MAX_SELECTION, "选区过大，无法排序");
    let sheet = &mut book.sheets[sheet];
    ensure!(
        !sheet
            .merges
            .iter()
            .any(|m| Range::parse(m).is_ok_and(|m| m.overlaps(area))),
        "无法对包含合并单元格的区域排序"
    );
    ensure!(
        !area.iter().any(|pos| sheet
            .cells
            .get(&pos.a1())
            .is_some_and(|c| c.formula.is_some())),
        "请选择不含公式的数据区域再排序"
    );
    let mut rows = (lo.0..=hi.0)
        .map(|r| {
            (lo.1..=hi.1)
                .map(|c| sheet.cells.remove(&address((r, c))))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| {
        let value = |row: &Vec<Option<excel_editor_engine::model::Cell>>| {
            row[0].as_ref().map(|c| c.value.clone()).unwrap_or_default()
        };
        let (a, b) = (value(a), value(b));
        let kind = |v: &CellValue| match v {
            CellValue::Number(_) => 0,
            CellValue::Text(_) => 1,
            CellValue::Bool(_) => 2,
            CellValue::Blank => 3,
        };
        let order = match (&a, &b) {
            (CellValue::Number(a), CellValue::Number(b)) => a.total_cmp(b),
            (CellValue::Text(a), CellValue::Text(b)) => a.to_lowercase().cmp(&b.to_lowercase()),
            (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
            _ => kind(&a).cmp(&kind(&b)),
        };
        if asc || kind(&a) == 3 || kind(&b) == 3 {
            order
        } else {
            order.reverse()
        }
    });
    for (r, row) in rows.into_iter().enumerate() {
        for (c, cell) in row.into_iter().enumerate() {
            if let Some(cell) = cell {
                sheet.cells.insert(address((lo.0 + r, lo.1 + c)), cell);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_workbook_save_open_and_conflict_protection() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let book = edit(blank(), 0, Edit::Paste((0, 0), "3\t4\t=SUM(A1:B1)".into()))?;
        assert_eq!(book["sheets"][0]["cells"]["C1"]["display"], "7");
        save(root, "book.xlsx", book.clone(), None, None)?;
        assert!(save(root, "book.xlsx", book, None, None).is_err());
        let (file, book, source) = open(root, "book.xlsx")?;
        let book = edit(book, 0, Edit::Paste((0, 0), "6".into()))?;
        let file = save(root, "book.xlsx", book.clone(), source.clone(), Some(file))?;
        assert_eq!(
            open(root, "book.xlsx")?.1["sheets"][0]["cells"]["C1"]["display"],
            "10"
        );
        fs::write(&file.path, b"external edit")?;
        assert!(save(root, "book.xlsx", book, source, Some(file)).is_err());
        assert_eq!(fs::read(root.join("book.xlsx"))?, b"external edit");
        Ok(())
    }

    #[test]
    fn paste_copy_and_clear_preserve_types_and_style() -> Result<()> {
        let tsv = "'0042\t\"Line 1\nLine \"\"2\"\"\"\r\n3\t=2+2\r\n";
        let book = edit(blank(), 0, Edit::Paste((1, 1), tsv.into()))?;
        let sheet = &book["sheets"][0];
        assert_eq!(sheet["cells"]["B2"]["value"], "0042");
        assert_eq!(sheet["cells"]["C2"]["value"], "Line 1\nLine \"2\"");
        let copy = copy_values(sheet, (1, 1), (2, 2))?;
        assert_eq!(parse_tsv(&copy)?[1], ["3", "4"]);
        assert!(
            edit(
                book.clone(),
                0,
                Edit::Paste((ROWS - 1, COLS - 1), "1\t2".into())
            )
            .is_err()
        );
        let book = edit(
            book,
            0,
            Edit::Operation(
                json!({"op":"format", "sheet":"Sheet1", "range":"B2", "style":{"bold":true}}),
            ),
        )?;
        let book = edit(book, 0, Edit::Clear((1, 1), (1, 2)))?;
        assert_eq!(book["sheets"][0]["cells"]["B2"]["style"]["bold"], true);
        assert_eq!(book["sheets"][0]["cells"]["B2"]["raw"], "");
        Ok(())
    }

    #[test]
    fn sort_moves_whole_selected_rows_and_refuses_formulas() -> Result<()> {
        let book = edit(
            blank(),
            0,
            Edit::Paste((0, 0), "Key\tOwner\n2\tB\n10\tA\n1\tC".into()),
        )?;
        let book = edit(book, 0, Edit::Sort((1, 0), (3, 1), true))?;
        let cells = &book["sheets"][0]["cells"];
        assert_eq!(cells["A1"]["display"], "Key");
        assert_eq!(cells["B2"]["display"], "C");
        assert_eq!(cells["A4"]["display"], "10");
        let book = edit(book, 0, Edit::Paste((1, 1), "=A2+1".into()))?;
        assert!(edit(book, 0, Edit::Sort((1, 0), (3, 1), false)).is_err());
        Ok(())
    }
}
