//! Embedded in-window Excel Studio (`.xlsx`) update handlers, powered by `excel_editor_engine`.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, strip_verbatim_prefix};
use crate::state::*;
use excel_editor_engine::formula::recalculate;
use excel_editor_engine::model::{Cell, Coord, Value, Workbook};
use excel_editor_engine::ops::{self, DimensionOp, Input, SheetOp, StylePatch};
use excel_editor_engine::codec;
use iced::Task;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn scan_workspace_excel_files(root: &str) -> Vec<ExcelFileEntry> {
    let root_path = Path::new(root);
    if !root_path.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(root_path)
        .hidden(false)
        .git_ignore(true)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | "target" | "node_modules" | "dist" | ".venv" | "__pycache__" | "bundled_plugins"
            )
        })
        .max_depth(Some(6))
        .build();

    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "xlsx"
            && let Ok(rel) = path.strip_prefix(root_path)
        {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("workbook.xlsx")
                .to_owned();
            if name.starts_with("~$") {
                continue;
            }
            let rel_path = rel.to_string_lossy().replace('\\', "/");
            let abs_path = strip_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
            out.push(ExcelFileEntry {
                name,
                rel_path,
                abs_path,
            });
        }
        if out.len() >= 160 {
            break;
        }
    }
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    out
}

fn resolve_excel_path(ws: &str, raw: &str) -> PathBuf {
    let clean = strip_verbatim_prefix(raw);
    let p = Path::new(&clean);
    if p.is_absolute() || ws.trim().is_empty() {
        p.to_path_buf()
    } else {
        Path::new(ws).join(p)
    }
}

fn atomic_write_xlsx(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let tmp = path.with_extension(format!("xlsx.tmp.{}", std::process::id()));
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入临时文件失败：{e}"))?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        std::fs::write(path, bytes).map_err(|e| format!("保存失败（{err} / {e}）"))?;
    }
    Ok(())
}

fn next_unique_sheet_name(wb: &Workbook, base: &str) -> String {
    for i in 1..=99 {
        let cand = format!("{base}{i}");
        if wb.sheet_index(&cand).is_err() {
            return cand;
        }
    }
    format!("{base}_new")
}

fn smart_vertical_range(st: &ExcelStudioState) -> String {
    let col_letters = Coord::column(st.selected.col);
    let cur_row = st.selected.row;
    let Some(sheet) = st.current_sheet() else {
        return format!("{col_letters}1:{col_letters}{}", cur_row.saturating_sub(1).max(1));
    };
    let mut top = cur_row;
    let mut r = cur_row.saturating_sub(1);
    while r >= 1 {
        let a1 = Coord { row: r, col: st.selected.col }.a1();
        if let Some(cell) = sheet.cells.get(&a1)
            && matches!(cell.value, Value::Number(_))
        {
            top = r;
            r -= 1;
        } else {
            break;
        }
    }
    if top < cur_row {
        format!("{col_letters}{top}:{col_letters}{}", cur_row - 1)
    } else {
        format!("{col_letters}1:{col_letters}{}", cur_row.saturating_sub(1).max(1))
    }
}

fn sort_active_sheet_by_column(st: &mut ExcelStudioState, ascending: bool) -> Result<usize, String> {
    let col = st.selected.col;
    let Some(sheet) = st.workbook.sheets.get_mut(st.active_sheet) else {
        return Err("没有活动工作表".into());
    };
    let mut min_r = u32::MAX;
    let mut max_r = 0u32;
    let mut max_c = 0u32;
    for (a1, c) in &sheet.cells {
        if !c.raw.is_empty()
            && let Ok(p) = Coord::parse(a1)
        {
            min_r = min_r.min(p.row);
            max_r = max_r.max(p.row);
            max_c = max_c.max(p.col);
        }
    }
    if min_r == u32::MAX || max_r <= 1 {
        return Ok(0);
    }
    // Keep the currently selected row (or row 1) as the header boundary: sort rows strictly below
    // header row when selected row looks like a header, otherwise start below row 1.
    let header_row = if st.selected.row < max_r {
        st.selected.row
    } else {
        1
    };
    let start_row = header_row + 1;
    // Do not drag a bottom total row containing `=SUM(` when sorting body rows.
    let mut end_row = max_r;
    if end_row > start_row {
        let has_sum = (1..=max_c).any(|c| {
            let a1 = Coord { row: end_row, col: c }.a1();
            sheet
                .cells
                .get(&a1)
                .and_then(|cell| cell.formula.as_deref())
                .is_some_and(|f| f.to_ascii_uppercase().contains("SUM("))
        });
        if has_sum {
            end_row -= 1;
        }
    }
    if end_row <= start_row {
        return Ok(0);
    }

    let mut rows_buf: Vec<Vec<(u32, Cell)>> = Vec::new();
    for r in start_row..=end_row {
        let mut row_cells = Vec::new();
        for c in 1..=max_c {
            let a1 = Coord { row: r, col: c }.a1();
            if let Some(cell) = sheet.cells.remove(&a1) {
                row_cells.push((c, cell));
            }
        }
        rows_buf.push(row_cells);
    }

    let sort_key = |row: &[(u32, Cell)]| -> (u8, f64, String) {
        let Some((_, cell)) = row.iter().find(|(c, _)| *c == col) else {
            return (2, 0.0, String::new());
        };
        if cell.raw.is_empty() {
            return (2, 0.0, String::new());
        }
        match &cell.value {
            Value::Number(n) if n.is_finite() => (0, *n, String::new()),
            _ => (1, 0.0, cell.display.to_lowercase()),
        }
    };

    rows_buf.sort_by(|a, b| {
        let ka = sort_key(a);
        let kb = sort_key(b);
        let ord = match (ka.0, kb.0) {
            (2, 2) => std::cmp::Ordering::Equal,
            (2, _) => std::cmp::Ordering::Greater, // blanks always last
            (_, 2) => std::cmp::Ordering::Less,
            (0, 0) => ka.1.partial_cmp(&kb.1).unwrap_or(std::cmp::Ordering::Equal),
            _ => ka.2.cmp(&kb.2),
        };
        if ascending { ord } else { ord.reverse() }
    });

    let count = rows_buf.len();
    for (idx, row_cells) in rows_buf.into_iter().enumerate() {
        let r = start_row + idx as u32;
        for (c, cell) in row_cells {
            let a1 = Coord { row: r, col: c }.a1();
            sheet.cells.insert(a1, cell);
        }
    }
    recalculate(&mut st.workbook);
    Ok(count)
}

impl QuickAgentApp {
    pub(super) fn update_excel(&mut self, msg: ExcelMessage) -> Task<Message> {
        use ExcelMessage::*;
        match msg {
            Enter(opt_path) => {
                self.state.active_dock = ActiveDock::Excel;
                self.state.excel_studio.error = None;
                self.state.excel_studio.notice = None;
                let mut batch = vec![self.update(Message::Excel(RefreshFiles))];
                if let Some(path) = opt_path.filter(|p| !p.trim().is_empty()) {
                    batch.push(self.update(Message::Excel(OpenFile(path))));
                }
                Task::batch(batch)
            }
            RefreshFiles => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || scan_workspace_excel_files(&ws))
                            .await
                            .unwrap_or_default()
                    },
                    |files| Message::Excel(FilesLoaded(files)),
                )
            }
            FilesLoaded(files) => {
                self.state.excel_studio.files = files;
                Task::none()
            }
            OpenFile(raw_path) => {
                let ws = self.state.active_workspace();
                let resolved = resolve_excel_path(&ws, &raw_path);
                let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                self.state.excel_studio.loading = true;
                self.state.excel_studio.error = None;
                self.state.excel_studio.notice = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            let bytes = std::fs::read(&resolved)
                                .map_err(|e| format!("读取 .xlsx 失败：{e}"))?;
                            let wb = codec::decode(&bytes)
                                .map_err(|e| format!("解析 .xlsx 失败：{e}"))?;
                            Ok::<(String, Workbook), String>((display, wb))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("任务异常：{e}")));
                        Message::Excel(FileLoaded(res))
                    },
                    |m| m,
                )
            }
            FileLoaded(Ok((path, wb))) => {
                self.state.excel_studio.load_workbook(Some(path), wb);
                self.state.excel_studio.notice = Some("已无损加载 Excel 工作簿".into());
                Task::none()
            }
            FileLoaded(Err(err)) => {
                self.state.excel_studio.loading = false;
                self.state.excel_studio.error = Some(err);
                Task::none()
            }
            ToggleSidebar => {
                self.state.excel_studio.sidebar_open = !self.state.excel_studio.sidebar_open;
                Task::none()
            }
            SearchChanged(q) => {
                self.state.excel_studio.search = q;
                Task::none()
            }
            ToggleNewBook => {
                self.state.excel_studio.creating_new = !self.state.excel_studio.creating_new;
                self.state.excel_studio.error = None;
                if self.state.excel_studio.creating_new
                    && self.state.excel_studio.new_book_name.is_empty()
                {
                    self.state.excel_studio.new_book_name = "reports/新表格.xlsx".into();
                }
                Task::none()
            }
            NewBookNameChanged(name) => {
                self.state.excel_studio.new_book_name = name;
                Task::none()
            }
            SetNewBookTemplate(tpl) => {
                self.state.excel_studio.new_book_template = tpl;
                Task::none()
            }
            CreateNewBook => {
                let raw = self.state.excel_studio.new_book_name.clone();
                let rel = match normalize_new_excel_relpath(&raw) {
                    Ok(r) => r,
                    Err(e) => {
                        self.state.excel_studio.error = Some(e);
                        return Task::none();
                    }
                };
                let ws = self.state.active_workspace();
                let target = if ws.trim().is_empty() {
                    PathBuf::from(&rel)
                } else {
                    Path::new(&ws).join(&rel)
                };
                let wb = template_workbook(self.state.excel_studio.new_book_template);
                let bytes = match codec::encode(&wb) {
                    Ok(b) => b,
                    Err(e) => {
                        self.state.excel_studio.error = Some(format!("生成 .xlsx 失败：{e}"));
                        return Task::none();
                    }
                };
                if let Err(e) = atomic_write_xlsx(&target, &bytes) {
                    self.state.excel_studio.error = Some(e);
                    return Task::none();
                }
                let display = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                self.state.excel_studio.creating_new = false;
                self.state.excel_studio.new_book_name.clear();
                self.state.excel_studio.load_workbook(Some(display), wb);
                self.state.excel_studio.notice = Some(format!("已创建 {rel}"));
                self.update(Message::Excel(RefreshFiles))
            }
            SelectSheet(idx) => {
                if idx < self.state.excel_studio.workbook.sheets.len() {
                    self.state.excel_studio.active_sheet = idx;
                    self.state.excel_studio.selected = Coord { row: 1, col: 1 };
                    self.state.excel_studio.renaming_sheet = false;
                    self.state.excel_studio.sync_formula_input();
                }
                Task::none()
            }
            AddSheet => {
                let st = &mut self.state.excel_studio;
                let name = next_unique_sheet_name(&st.workbook, "Sheet");
                st.push_undo();
                match ops::manage_sheets(&mut st.workbook, SheetOp::New { name: name.clone() }) {
                    Ok(()) => {
                        st.active_sheet = st.workbook.sheets.len().saturating_sub(1);
                        st.selected = Coord { row: 1, col: 1 };
                        st.dirty = true;
                        st.sync_formula_input();
                        st.notice = Some(format!("已新增工作表「{name}」"));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("新增工作表失败：{e}"));
                    }
                }
                Task::none()
            }
            CopySheet => {
                let st = &mut self.state.excel_studio;
                let Some(cur_name) = st.current_sheet_name() else {
                    return Task::none();
                };
                let copy_name = next_unique_sheet_name(&st.workbook, &format!("{cur_name}_副本"));
                st.push_undo();
                match ops::manage_sheets(
                    &mut st.workbook,
                    SheetOp::Copy {
                        sheet: cur_name,
                        name: copy_name.clone(),
                    },
                ) {
                    Ok(()) => {
                        st.active_sheet = (st.active_sheet + 1)
                            .min(st.workbook.sheets.len().saturating_sub(1));
                        st.dirty = true;
                        st.sync_formula_input();
                        st.notice = Some(format!("已复制为「{copy_name}」"));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("复制工作表失败：{e}"));
                    }
                }
                Task::none()
            }
            DeleteSheet => {
                let st = &mut self.state.excel_studio;
                let Some(cur_name) = st.current_sheet_name() else {
                    return Task::none();
                };
                st.push_undo();
                match ops::manage_sheets(
                    &mut st.workbook,
                    SheetOp::Delete {
                        sheet: cur_name.clone(),
                    },
                ) {
                    Ok(()) => {
                        st.active_sheet = st
                            .active_sheet
                            .min(st.workbook.sheets.len().saturating_sub(1));
                        st.selected = Coord { row: 1, col: 1 };
                        st.dirty = true;
                        st.sync_formula_input();
                        st.notice = Some(format!("已删除工作表「{cur_name}」"));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("删除失败：{e}"));
                    }
                }
                Task::none()
            }
            ToggleRenameSheet => {
                let st = &mut self.state.excel_studio;
                st.renaming_sheet = !st.renaming_sheet;
                if st.renaming_sheet {
                    st.rename_sheet_draft = st.current_sheet_name().unwrap_or_default();
                }
                Task::none()
            }
            RenameSheetDraftChanged(s) => {
                self.state.excel_studio.rename_sheet_draft = s;
                Task::none()
            }
            ConfirmRenameSheet => {
                let st = &mut self.state.excel_studio;
                let Some(old) = st.current_sheet_name() else {
                    return Task::none();
                };
                let new_name = st.rename_sheet_draft.trim().to_owned();
                if new_name.is_empty() || new_name == old {
                    st.renaming_sheet = false;
                    return Task::none();
                }
                st.push_undo();
                match ops::manage_sheets(
                    &mut st.workbook,
                    SheetOp::Rename {
                        sheet: old,
                        name: new_name.clone(),
                    },
                ) {
                    Ok(()) => {
                        st.renaming_sheet = false;
                        st.dirty = true;
                        st.sync_formula_input();
                        st.notice = Some(format!("工作表已重命名为「{new_name}」"));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("重命名失败：{e}"));
                    }
                }
                Task::none()
            }
            SelectCell(row, col) => {
                self.state.excel_studio.selected = Coord { row, col };
                self.state.excel_studio.sync_formula_input();
                Task::none()
            }
            FormulaInputChanged(val) => {
                self.state.excel_studio.formula_input = val;
                Task::none()
            }
            CommitFormula => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else {
                    return Task::none();
                };
                let a1 = st.selected.a1();
                let raw = st.formula_input.clone();
                st.push_undo();
                let mut edits = BTreeMap::new();
                edits.insert(a1.clone(), Input::Text(raw));
                match ops::write_cells(&mut st.workbook, &sheet, edits) {
                    Ok(_) => {
                        st.dirty = true;
                        st.error = None;
                        st.sync_formula_input();
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("写入单元格 {a1} 失败：{e}"));
                    }
                }
                Task::none()
            }
            InsertQuickFormula(kind) => {
                let range = smart_vertical_range(&self.state.excel_studio);
                let formula = match kind {
                    "SUM" => format!("=SUM({range})"),
                    "AVERAGE" => format!("=AVERAGE({range})"),
                    "COUNT" => format!("=COUNT({range})"),
                    "MAX" => format!("=MAX({range})"),
                    "IF" => {
                        let r = self.state.excel_studio.selected.row;
                        format!("=IF(D{r}>=100000,\"达标\",\"关注\")")
                    }
                    _ => return Task::none(),
                };
                self.state.excel_studio.formula_input = formula;
                self.update(Message::Excel(CommitFormula))
            }
            ClearCell => {
                self.state.excel_studio.formula_input.clear();
                self.update(Message::Excel(CommitFormula))
            }
            ToggleBold => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let next = !st.selected_cell().is_some_and(|c| c.style.bold);
                let a1 = st.selected.a1();
                st.push_undo();
                let patch = StylePatch { bold: Some(next), ..StylePatch::default() };
                if let Err(e) = ops::format_range(&mut st.workbook, &sheet, &a1, &patch, None) {
                    st.undo_stack.pop();
                    st.error = Some(format!("设置粗体失败：{e}"));
                } else {
                    st.dirty = true;
                }
                Task::none()
            }
            ToggleItalic => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let next = !st.selected_cell().is_some_and(|c| c.style.italic);
                let a1 = st.selected.a1();
                st.push_undo();
                let patch = StylePatch { italic: Some(next), ..StylePatch::default() };
                if let Err(e) = ops::format_range(&mut st.workbook, &sheet, &a1, &patch, None) {
                    st.undo_stack.pop();
                    st.error = Some(format!("设置斜体失败：{e}"));
                } else {
                    st.dirty = true;
                }
                Task::none()
            }
            SetAlign(align) => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let a1 = st.selected.a1();
                st.push_undo();
                let patch = StylePatch { align: Some(align), ..StylePatch::default() };
                if let Err(e) = ops::format_range(&mut st.workbook, &sheet, &a1, &patch, None) {
                    st.undo_stack.pop();
                    st.error = Some(format!("设置对齐失败：{e}"));
                } else {
                    st.dirty = true;
                }
                Task::none()
            }
            SetNumberFormat(fmt) => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let a1 = st.selected.a1();
                st.push_undo();
                let patch = StylePatch {
                    number_format: Some(fmt.code().map(str::to_owned)),
                    ..StylePatch::default()
                };
                if let Err(e) = ops::format_range(&mut st.workbook, &sheet, &a1, &patch, None) {
                    st.undo_stack.pop();
                    st.error = Some(format!("设置数字格式失败：{e}"));
                } else {
                    st.dirty = true;
                }
                Task::none()
            }
            SetFillColor(fill) => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let a1 = st.selected.a1();
                st.push_undo();
                let patch = StylePatch { fill: Some(fill), ..StylePatch::default() };
                if let Err(e) = ops::format_range(&mut st.workbook, &sheet, &a1, &patch, None) {
                    st.undo_stack.pop();
                    st.error = Some(format!("设置填充色失败：{e}"));
                } else {
                    st.dirty = true;
                }
                Task::none()
            }
            InsertRow => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let at = st.selected.row;
                st.push_undo();
                if let Err(e) = ops::manage_dimensions(
                    &mut st.workbook,
                    &sheet,
                    DimensionOp::InsertRows { at, count: 1 },
                ) {
                    st.undo_stack.pop();
                    st.error = Some(format!("插入行失败：{e}"));
                } else {
                    st.dirty = true;
                    st.sync_formula_input();
                    st.notice = Some(format!("已在第 {at} 行插入新行并自动更新公式引用"));
                }
                Task::none()
            }
            DeleteRow => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let at = st.selected.row;
                st.push_undo();
                if let Err(e) = ops::manage_dimensions(
                    &mut st.workbook,
                    &sheet,
                    DimensionOp::DeleteRows { at, count: 1 },
                ) {
                    st.undo_stack.pop();
                    st.error = Some(format!("删除行失败：{e}"));
                } else {
                    st.dirty = true;
                    st.sync_formula_input();
                    st.notice = Some(format!("已删除第 {at} 行并自动更新公式引用"));
                }
                Task::none()
            }
            InsertCol => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let at = st.selected.col;
                st.push_undo();
                if let Err(e) = ops::manage_dimensions(
                    &mut st.workbook,
                    &sheet,
                    DimensionOp::InsertColumns { at, count: 1 },
                ) {
                    st.undo_stack.pop();
                    st.error = Some(format!("插入列失败：{e}"));
                } else {
                    st.dirty = true;
                    st.sync_formula_input();
                    st.notice = Some(format!("已在 {} 列插入新列", Coord::column(at)));
                }
                Task::none()
            }
            DeleteCol => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let at = st.selected.col;
                st.push_undo();
                if let Err(e) = ops::manage_dimensions(
                    &mut st.workbook,
                    &sheet,
                    DimensionOp::DeleteColumns { at, count: 1 },
                ) {
                    st.undo_stack.pop();
                    st.error = Some(format!("删除列失败：{e}"));
                } else {
                    st.dirty = true;
                    st.sync_formula_input();
                    st.notice = Some(format!("已删除 {} 列", Coord::column(at)));
                }
                Task::none()
            }
            ToggleFreezeFirstRow => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let next = !st.current_sheet().is_some_and(|s| s.frozen);
                st.push_undo();
                if let Err(e) = ops::manage_dimensions(
                    &mut st.workbook,
                    &sheet,
                    DimensionOp::FreezeFirstRow { frozen: next },
                ) {
                    st.undo_stack.pop();
                    st.error = Some(format!("设置冻结失败：{e}"));
                } else {
                    st.dirty = true;
                    st.notice = Some(if next { "已冻结首行".into() } else { "已取消冻结首行".into() });
                }
                Task::none()
            }
            SortColumn(asc) => {
                let st = &mut self.state.excel_studio;
                st.push_undo();
                match sort_active_sheet_by_column(st, asc) {
                    Ok(0) => {
                        st.undo_stack.pop();
                        st.notice = Some("当前列下方没有可排序的数据行".into());
                    }
                    Ok(n) => {
                        st.dirty = true;
                        st.sync_formula_input();
                        let col = Coord::column(st.selected.col);
                        st.notice = Some(format!(
                            "已按 {col} 列{}排列 {n} 行数据",
                            if asc { "升序" } else { "降序" }
                        ));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(e);
                    }
                }
                Task::none()
            }
            RowFilterChanged(q) => {
                self.state.excel_studio.row_filter = q;
                Task::none()
            }
            Undo => {
                if self.state.excel_studio.undo() {
                    self.state.excel_studio.notice = Some("已撤销".into());
                }
                Task::none()
            }
            Redo => {
                if self.state.excel_studio.redo() {
                    self.state.excel_studio.notice = Some("已重做".into());
                }
                Task::none()
            }
            Save => {
                let ws = self.state.active_workspace();
                let st = &mut self.state.excel_studio;
                let target = if let Some(existing) = st.file_path.as_deref() {
                    PathBuf::from(strip_verbatim_prefix(existing))
                } else {
                    let base = st.title.trim().trim_end_matches(".xlsx").replace(['/', '\\', ':'], "_");
                    let rel = format!("{}.xlsx", if base.is_empty() { "workbook" } else { &base });
                    if ws.trim().is_empty() {
                        PathBuf::from(rel)
                    } else {
                        Path::new(&ws).join(rel)
                    }
                };
                if let Err(e) = st.workbook.validate() {
                    st.error = Some(format!("工作簿校验失败：{e}"));
                    return Task::none();
                }
                let wb = st.workbook.clone();
                let display = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                st.saving = true;
                st.error = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            let bytes = codec::encode(&wb)
                                .map_err(|e| format!("导出 .xlsx 失败：{e}"))?;
                            atomic_write_xlsx(&target, &bytes)?;
                            Ok::<String, String>(display)
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("保存异常：{e}")));
                        Message::Excel(Saved(res))
                    },
                    |m| m,
                )
            }
            Saved(Ok(path)) => {
                self.state.excel_studio.saving = false;
                self.state.excel_studio.dirty = false;
                self.state.excel_studio.file_path = Some(path);
                self.state.excel_studio.notice = Some("已无损保存 .xlsx".into());
                self.update(Message::Excel(RefreshFiles))
            }
            Saved(Err(err)) => {
                self.state.excel_studio.saving = false;
                self.state.excel_studio.error = Some(err);
                Task::none()
            }
            RevealFile => {
                if let Some(p) = self.state.excel_studio.file_path.as_deref() {
                    let path = Path::new(p);
                    let dir = path.parent().unwrap_or(path);
                    let _ = open_path_in_os(dir);
                }
                Task::none()
            }
            ExportCsv => {
                let csv = self.state.excel_studio.export_active_sheet_csv();
                let ws = self.state.active_workspace();
                let sheet_name = self
                    .state
                    .excel_studio
                    .current_sheet_name()
                    .unwrap_or_else(|| "sheet".into())
                    .replace(['/', '\\', ':'], "_");
                let target = if let Some(p) = self.state.excel_studio.file_path.as_deref() {
                    PathBuf::from(strip_verbatim_prefix(p)).with_extension("csv")
                } else if !ws.trim().is_empty() {
                    Path::new(&ws).join(format!("{sheet_name}.csv"))
                } else {
                    PathBuf::from(format!("{sheet_name}.csv"))
                };
                match std::fs::write(&target, csv) {
                    Ok(()) => {
                        let display = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                        self.state.excel_studio.notice = Some(format!("已导出 CSV：{display}"));
                    }
                    Err(e) => {
                        self.state.excel_studio.error = Some(format!("导出 CSV 失败：{e}"));
                    }
                }
                Task::none()
            }
        }
    }
}
