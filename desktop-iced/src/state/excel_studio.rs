//! Embedded in-window Excel Studio (`.xlsx`) state, powered in-process by `excel_editor_engine`.

use excel_editor_engine::formula::recalculate;
use excel_editor_engine::model::{Cell, Coord, Sheet, Value, Workbook};
use excel_editor_engine::sample;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcelTemplate {
    Blank,
    RevenueReport,
    ProjectTracker,
}

impl ExcelTemplate {
    pub const ALL: [Self; 3] = [Self::Blank, Self::RevenueReport, Self::ProjectTracker];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExcelNumberFormat {
    General,
    CurrencyCny,
    Percent,
    IntegerGrouped,
    Decimal2,
}

impl ExcelNumberFormat {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::CurrencyCny,
        Self::Percent,
        Self::IntegerGrouped,
        Self::Decimal2,
    ];

    pub fn code(self) -> Option<&'static str> {
        match self {
            Self::General => None,
            Self::CurrencyCny => Some("¥#,##0.00"),
            Self::Percent => Some("0.0%"),
            Self::IntegerGrouped => Some("#,##0"),
            Self::Decimal2 => Some("0.00"),
        }
    }

    pub fn from_code(code: Option<&str>) -> Self {
        match code.unwrap_or("General") {
            c if c.contains('%') => Self::Percent,
            c if c.contains('¥') || c.contains('￥') || c.contains('$') => Self::CurrencyCny,
            c if c.contains(",0") || c.contains(",#") => Self::IntegerGrouped,
            c if c.contains("0.0") => Self::Decimal2,
            _ => Self::General,
        }
    }
}

impl std::fmt::Display for ExcelNumberFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::General => write!(f, "常规"),
            Self::CurrencyCny => write!(f, "货币 ¥"),
            Self::Percent => write!(f, "百分比 %"),
            Self::IntegerGrouped => write!(f, "千分位"),
            Self::Decimal2 => write!(f, "两位小数"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExcelFileEntry {
    pub name: String,
    pub rel_path: String,
    pub abs_path: String,
}

#[derive(Debug, Clone)]
pub enum ExcelMessage {
    Enter(Option<String>),
    RefreshFiles,
    FilesLoaded(Vec<ExcelFileEntry>),
    OpenFile(String),
    FileLoaded(Result<(String, Workbook), String>),
    ToggleSidebar,
    SearchChanged(String),
    ToggleNewBook,
    NewBookNameChanged(String),
    SetNewBookTemplate(ExcelTemplate),
    CreateNewBook,
    SelectSheet(usize),
    AddSheet,
    CopySheet,
    DeleteSheet,
    ToggleRenameSheet,
    RenameSheetDraftChanged(String),
    ConfirmRenameSheet,
    SelectCell(u32, u32),
    FormulaInputChanged(String),
    CommitFormula,
    InsertQuickFormula(&'static str),
    ClearCell,
    ToggleBold,
    ToggleItalic,
    SetAlign(Option<String>),
    SetNumberFormat(ExcelNumberFormat),
    SetFillColor(Option<String>),
    InsertRow,
    DeleteRow,
    InsertCol,
    DeleteCol,
    ToggleFreezeFirstRow,
    SortColumn(bool),
    RowFilterChanged(String),
    Undo,
    Redo,
    Save,
    Saved(Result<String, String>),
    RevealFile,
    ExportCsv,
}

const MAX_UNDO: usize = 40;
pub const MIN_GRID_ROWS: u32 = 22;
pub const MIN_GRID_COLS: u32 = 10;

pub struct ExcelStudioState {
    pub file_path: Option<String>,
    pub title: String,
    pub workbook: Workbook,
    pub active_sheet: usize,
    pub selected: Coord,
    pub formula_input: String,
    pub dirty: bool,
    pub saving: bool,
    pub loading: bool,
    pub sidebar_open: bool,
    pub files: Vec<ExcelFileEntry>,
    pub search: String,
    pub row_filter: String,
    pub creating_new: bool,
    pub new_book_name: String,
    pub new_book_template: ExcelTemplate,
    pub renaming_sheet: bool,
    pub rename_sheet_draft: String,
    pub undo_stack: Vec<Workbook>,
    pub redo_stack: Vec<Workbook>,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Default for ExcelStudioState {
    fn default() -> Self {
        let wb = sample::workbook();
        let mut s = Self {
            file_path: None,
            title: "季度营收工作簿.xlsx".into(),
            workbook: wb,
            active_sheet: 0,
            selected: Coord { row: 4, col: 6 },
            formula_input: String::new(),
            dirty: false,
            saving: false,
            loading: false,
            sidebar_open: true,
            files: Vec::new(),
            search: String::new(),
            row_filter: String::new(),
            creating_new: false,
            new_book_name: String::new(),
            new_book_template: ExcelTemplate::RevenueReport,
            renaming_sheet: false,
            rename_sheet_draft: String::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            notice: None,
            error: None,
        };
        s.sync_formula_input();
        s
    }
}

impl ExcelStudioState {
    pub fn load_workbook(&mut self, path: Option<String>, mut wb: Workbook) {
        if wb.sheets.is_empty() {
            wb = Workbook::blank();
        }
        recalculate(&mut wb);
        self.title = path
            .as_deref()
            .map(crate::kernel::workspace_basename)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "未命名工作簿.xlsx".into());
        self.file_path = path;
        self.workbook = wb;
        self.active_sheet = 0;
        self.selected = Coord { row: 1, col: 1 };
        self.dirty = false;
        self.loading = false;
        self.saving = false;
        self.renaming_sheet = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.error = None;
        self.sync_formula_input();
    }

    pub fn current_sheet(&self) -> Option<&Sheet> {
        self.workbook.sheets.get(self.active_sheet)
    }

    pub fn current_sheet_name(&self) -> Option<String> {
        self.current_sheet().map(|s| s.name.clone())
    }

    pub fn selected_cell(&self) -> Option<&Cell> {
        let a1 = self.selected.a1();
        self.current_sheet()?.cells.get(&a1)
    }

    pub fn sync_formula_input(&mut self) {
        self.formula_input = self
            .selected_cell()
            .map(|c| c.raw.clone())
            .unwrap_or_default();
    }

    pub fn push_undo(&mut self) {
        self.undo_stack.push(self.workbook.clone());
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.workbook.clone());
        self.workbook = prev;
        self.active_sheet = self
            .active_sheet
            .min(self.workbook.sheets.len().saturating_sub(1));
        self.dirty = true;
        self.sync_formula_input();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.workbook.clone());
        self.workbook = next;
        self.active_sheet = self
            .active_sheet
            .min(self.workbook.sheets.len().saturating_sub(1));
        self.dirty = true;
        self.sync_formula_input();
        true
    }

    /// Compute rendered grid dimensions (rows, cols) with generous padding beyond used cells.
    pub fn grid_bounds(&self) -> (u32, u32) {
        let Some(sheet) = self.current_sheet() else {
            return (MIN_GRID_ROWS, MIN_GRID_COLS);
        };
        let mut max_r = 0u32;
        let mut max_c = 0u32;
        for key in sheet.cells.keys() {
            if let Ok(c) = Coord::parse(key) {
                max_r = max_r.max(c.row);
                max_c = max_c.max(c.col);
            }
        }
        let rows = (max_r + 6).max(MIN_GRID_ROWS).min(120);
        let cols = (max_c + 3).max(MIN_GRID_COLS).min(26);
        (rows, cols)
    }

    /// Live Excel-style status summary for the currently selected column.
    pub fn active_column_stats(&self) -> (usize, Option<f64>, Option<f64>) {
        let Some(sheet) = self.current_sheet() else {
            return (0, None, None);
        };
        let col = self.selected.col;
        let mut non_empty = 0usize;
        let mut nums = Vec::new();
        for (a1, cell) in &sheet.cells {
            if let Ok(c) = Coord::parse(a1)
                && c.col == col
                && !cell.raw.is_empty()
            {
                non_empty += 1;
                if let Value::Number(n) = cell.value
                    && n.is_finite()
                {
                    nums.push(n);
                }
            }
        }
        if nums.is_empty() {
            (non_empty, None, None)
        } else {
            let sum: f64 = nums.iter().sum();
            let avg = sum / nums.len() as f64;
            (non_empty, Some(sum), Some(avg))
        }
    }

    pub fn non_empty_cell_count(&self) -> usize {
        self.current_sheet()
            .map(|s| s.cells.values().filter(|c| !c.raw.is_empty()).count())
            .unwrap_or(0)
    }

    pub fn export_active_sheet_csv(&self) -> String {
        let Some(sheet) = self.current_sheet() else {
            return String::new();
        };
        let mut max_r = 0u32;
        let mut max_c = 0u32;
        for (a1, cell) in &sheet.cells {
            if !cell.raw.is_empty()
                && let Ok(c) = Coord::parse(a1)
            {
                max_r = max_r.max(c.row);
                max_c = max_c.max(c.col);
            }
        }
        let mut lines = Vec::new();
        for r in 1..=max_r {
            let mut cols = Vec::new();
            for c in 1..=max_c {
                let a1 = Coord { row: r, col: c }.a1();
                let val = sheet
                    .cells
                    .get(&a1)
                    .map(|cell| cell.display.as_str())
                    .unwrap_or("");
                if val.contains(',') || val.contains('"') || val.contains('\n') {
                    cols.push(format!("\"{}\"", val.replace('"', "\"\"")));
                } else {
                    cols.push(val.to_owned());
                }
            }
            lines.push(cols.join(","));
        }
        lines.join("\n")
    }
}

pub fn template_workbook(template: ExcelTemplate) -> Workbook {
    match template {
        ExcelTemplate::Blank => Workbook::blank(),
        ExcelTemplate::RevenueReport => sample::workbook(),
        ExcelTemplate::ProjectTracker => {
            let mut s = Sheet {
                name: "项目排期".into(),
                frozen: true,
                ..Sheet::default()
            };
            s.widths.extend((1..=6).zip([14., 22., 14., 12., 12., 16.]));
            fn put(s: &mut Sheet, a: &str, raw: &str) {
                s.cells.insert(a.into(), Cell::from_raw(raw.into()));
            }
            let headers = ["阶段", "任务名称", "负责人", "预估工时", "实际工时", "偏差率"];
            for (i, h) in headers.iter().enumerate() {
                let a = format!("{}1", Coord::column(i as u32 + 1));
                put(&mut s, &a, h);
                let st = &mut s.cells.get_mut(&a).unwrap().style;
                st.fill = Some("#DAEFE5".into());
                st.color = Some("#164536".into());
                st.bold = true;
            }
            let rows = [
                ("Phase 0", "3×2 创作台与 Markdown", "前端组", 16, 14),
                ("Phase 1", "本窗口 Word 工作台", "引擎组", 24, 22),
                ("Phase 2", "本窗口 Excel 工作台", "引擎组", 24, 20),
                ("Phase 3", "本窗口 PDF 阅读批注", "图形组", 20, 20),
                ("Phase 4", "本窗口 PPT 幻灯片", "图形组", 28, 28),
            ];
            for (i, (ph, name, owner, est, act)) in rows.into_iter().enumerate() {
                let r = i + 2;
                put(&mut s, &format!("A{r}"), ph);
                put(&mut s, &format!("B{r}"), name);
                put(&mut s, &format!("C{r}"), owner);
                put(&mut s, &format!("D{r}"), &est.to_string());
                put(&mut s, &format!("E{r}"), &act.to_string());
                put(&mut s, &format!("F{r}"), &format!("=IFERROR((E{r}-D{r})/D{r},0)"));
                s.cells.get_mut(&format!("F{r}")).unwrap().style.number_format =
                    Some("0.0%".into());
            }
            put(&mut s, "A7", "合计");
            put(&mut s, "D7", "=SUM(D2:D6)");
            put(&mut s, "E7", "=SUM(E2:E6)");
            put(&mut s, "F7", "=IFERROR((E7-D7)/D7,0)");
            s.cells.get_mut("F7").unwrap().style.number_format = Some("0.0%".into());
            for col in 'A'..='F' {
                let st = &mut s.cells.entry(format!("{col}7")).or_default().style;
                st.fill = Some("#DAEFE5".into());
                st.bold = true;
            }
            let mut wb = Workbook {
                sheets: vec![s],
                source: None,
            };
            recalculate(&mut wb);
            wb
        }
    }
}

/// Cross-platform relative path normalizer for newly created `.xlsx` workbooks.
pub fn normalize_new_excel_relpath(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().replace('\\', "/");
    let stripped = trimmed.trim_start_matches("./");
    if stripped.is_empty() {
        return Err("请输入工作簿名称（例如 reports/预算表.xlsx）".into());
    }
    if stripped.starts_with('/') || stripped.contains(':') {
        return Err("请填写工作区内的相对路径，不能使用绝对路径或盘符".into());
    }
    if stripped
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err("路径不能包含 `..` 或空目录段".into());
    }
    let lower = stripped.to_ascii_lowercase();
    if lower.ends_with(".xlsx") {
        Ok(stripped.to_owned())
    } else {
        Ok(format!("{stripped}.xlsx"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use excel_editor_engine::{codec, ops};
    use std::collections::BTreeMap;

    #[test]
    fn excel_sample_roundtrips_and_recalculates_formulas() {
        let mut wb = template_workbook(ExcelTemplate::RevenueReport);
        let before = wb.sheets[0].cells.get("F4").unwrap().value.clone();
        assert_eq!(before, Value::Number(56000.0));
        let mut edits = BTreeMap::new();
        edits.insert("D4".into(), ops::Input::Number(200000.0));
        ops::write_cells(&mut wb, "季度营收明细", edits).expect("write D4");
        assert_eq!(
            wb.sheets[0].cells.get("F4").unwrap().value,
            Value::Number(128000.0)
        );
        let bytes = codec::encode(&wb).expect("encode xlsx");
        let decoded = codec::decode(&bytes).expect("decode xlsx");
        assert_eq!(decoded.sheets.len(), 2);
        assert_eq!(
            decoded.sheets[0].cells.get("F4").unwrap().value,
            Value::Number(128000.0)
        );
    }

    #[test]
    fn excel_undo_redo_and_dimensions_shift_formulas() {
        let mut st = ExcelStudioState::default();
        st.push_undo();
        let sheet = st.current_sheet_name().unwrap();
        ops::manage_dimensions(
            &mut st.workbook,
            &sheet,
            ops::DimensionOp::InsertRows { at: 4, count: 1 },
        )
        .expect("insert row");
        assert_eq!(
            st.workbook.sheets[0].cells.get("F5").unwrap().raw,
            "=D5-E5"
        );
        assert!(st.undo());
        assert_eq!(
            st.workbook.sheets[0].cells.get("F4").unwrap().raw,
            "=D4-E4"
        );
        assert!(st.redo());
        assert_eq!(
            st.workbook.sheets[0].cells.get("F5").unwrap().raw,
            "=D5-E5"
        );
    }

    #[test]
    fn normalize_new_excel_relpath_enforces_cross_platform_bounds() {
        assert_eq!(
            normalize_new_excel_relpath("reports\\q1-budget"),
            Ok("reports/q1-budget.xlsx".into())
        );
        assert_eq!(
            normalize_new_excel_relpath("metrics.XLSX"),
            Ok("metrics.XLSX".into())
        );
        assert!(normalize_new_excel_relpath("../secret.xlsx").is_err());
        assert!(normalize_new_excel_relpath("C:\\tmp\\sheet.xlsx").is_err());
        assert!(normalize_new_excel_relpath("/tmp/sheet.xlsx").is_err());
    }
}
