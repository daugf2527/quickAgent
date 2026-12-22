use calamine::Reader;
use excel_editor_engine::{
    codec,
    model::{Cell, Coord, Range, Sheet},
};
use std::{io::Cursor, sync::Arc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficeFormat {
    Word,
    Pdf,
    Excel,
}

impl OfficeFormat {
    pub fn for_file(path: &str) -> Option<Self> {
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "docx" => Some(Self::Word),
            "pdf" => Some(Self::Pdf),
            "xlsx" | "xls" => Some(Self::Excel),
            _ => None,
        }
    }
    pub fn studio(self) -> (&'static str, &'static str) {
        match self {
            Self::Word => ("打开 Word", "word"),
            Self::Pdf => ("打开 PDF", "pdf"),
            Self::Excel => ("打开 Excel", "excel"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum OfficeAction {
    Page(u32),
    Read {
        doc: Arc<lopdf::Document>,
        page: u32,
        result: Result<String, String>,
    },
    Sheet(usize),
    Start(Coord),
    Extend(Coord),
    CancelDrag,
}

#[derive(Debug, Clone)]
pub enum OfficePreview {
    Pdf {
        doc: Arc<lopdf::Document>,
        page: u32,
        count: u32,
        body: Option<Result<String, String>>,
    },
    Excel(SheetPreview),
}

pub fn pdf_page(doc: &lopdf::Document, page: u32) -> Result<String, String> {
    let text = doc
        .extract_text(&[page])
        .map_err(|_| "本页文字层无法解析，请打开 PDF 查看原稿。".to_owned())?;
    if text.trim().is_empty() {
        return Err("本页没有可选文字，可能是扫描页。请打开 PDF 查看原稿。".into());
    }
    Ok(text)
}

#[derive(Debug, Clone)]
pub struct SheetPreview {
    pub sheets: Arc<Vec<Sheet>>,
    pub current: usize,
    pub rows: usize,
    pub widths: Vec<f32>,
    pub anchor: Option<Coord>,
    pub selected: Option<Range>,
}

impl SheetPreview {
    pub fn load(path: &str, bytes: &[u8]) -> Result<Self, String> {
        let sheets = if path.to_ascii_lowercase().ends_with(".xls") {
            legacy_sheets(bytes).map_err(|e| format!("读取 XLS 失败，{e}"))?
        } else {
            codec::decode(bytes)
                .map_err(|e| format!("读取 XLSX 失败，{e}"))?
                .sheets
        };
        if sheets.is_empty() {
            return Err("工作簿没有可读工作表".into());
        }
        let mut data = Self {
            sheets: Arc::new(sheets),
            current: 0,
            rows: 0,
            widths: vec![],
            anchor: None,
            selected: None,
        };
        data.select_sheet(0);
        Ok(data)
    }

    pub fn select_sheet(&mut self, index: usize) {
        let Some(sheet) = self.sheets.get(index) else {
            return;
        };
        self.current = index;
        self.anchor = None;
        self.selected = None;
        let mut last = Coord { row: 12, col: 4 };
        for coord in sheet.cells.keys().filter_map(|key| Coord::parse(key).ok()) {
            last.row = last.row.max(coord.row);
            last.col = last.col.max(coord.col);
        }
        self.rows = last.row as usize;
        self.widths = (1..=last.col)
            .map(|col| {
                (sheet.widths.get(&col).copied().unwrap_or(13.) as f32 * 7.5).clamp(84., 210.)
            })
            .collect();
    }

    pub fn extend(&mut self, point: Coord) {
        let Some(anchor) = self.anchor else { return };
        if point.row == 0
            || point.col == 0
            || point.row as usize > self.rows
            || point.col as usize > self.widths.len()
        {
            return;
        }
        self.selected = Range::parse(&format!("{}:{}", anchor.a1(), point.a1())).ok();
    }

    pub fn excerpt(&self) -> Option<(String, String)> {
        let range = self.selected?;
        let sheet = &self.sheets[self.current];
        let address = if range.size() == 1 {
            range.start.a1()
        } else {
            range.a1()
        };
        let mut lines = Vec::new();
        for coord in range.iter() {
            let key = coord.a1();
            let Some(cell) = sheet.cells.get(&key) else {
                continue;
            };
            if cell.display.is_empty() && cell.formula.is_none() {
                continue;
            }
            let mut line = format!("{key}  {}", cell.display);
            if let Some(formula) = &cell.formula {
                line.push_str(&format!("  （公式 ={}）", formula.trim_start_matches('=')));
            }
            lines.push(line);
        }
        if lines.is_empty() {
            return None;
        }
        Some((format!("{}!{address}", sheet.name), lines.join("\n")))
    }
}

// BIFF stores the value and formula ranges with independent origins.
fn legacy_sheets(bytes: &[u8]) -> anyhow::Result<Vec<Sheet>> {
    anyhow::ensure!(bytes.len() <= codec::MAX_FILE, "文件超过 32 MiB");
    let mut book = calamine::Xls::new(Cursor::new(bytes))?;
    let mut sheets = Vec::new();
    for name in book.sheet_names() {
        let mut sheet = Sheet {
            name: name.clone(),
            ..Default::default()
        };
        let values = book.worksheet_range(&name)?;
        let formulas = book.worksheet_formula(&name)?;
        let address = |(r, c): (u32, u32), row: usize, col: usize| {
            Coord {
                row: r + 1 + row as u32,
                col: c + 1 + col as u32,
            }
            .a1()
        };
        for (row, col, value) in values.used_cells() {
            let key = address(values.start().unwrap_or_default(), row, col);
            sheet.cells.insert(
                key,
                Cell {
                    display: value.to_string(),
                    ..Default::default()
                },
            );
        }
        for (row, col, formula) in formulas.used_cells() {
            let key = address(formulas.start().unwrap_or_default(), row, col);
            sheet.cells.entry(key).or_default().formula = Some(formula.clone());
        }
        sheets.push(sheet);
    }
    Ok(sheets)
}
