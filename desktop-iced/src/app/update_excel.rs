//! Embedded in-window Excel Studio (`.xlsx`) update handlers, powered by `excel_editor_engine`.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, pick_local_files_dialog, strip_verbatim_prefix};
use crate::state::*;
use excel_editor_engine::codec;
use excel_editor_engine::formula::recalculate;
use excel_editor_engine::model::{Cell, Coord, Range, Sheet, Value, Workbook};
use excel_editor_engine::ops::{self, DimensionOp, Input, SheetOp, StylePatch};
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

fn parse_csv_rows(content: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = content.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
        } else {
            match c {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                _ => field.push(c),
            }
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

fn resolve_sheet_column(sheet: &Sheet, spec: &str) -> Option<u32> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_alphabetic()) && trimmed.len() <= 3 {
        return Coord::parse(&format!("{trimmed}1")).ok().map(|c| c.col);
    }
    if let Ok(n) = trimmed.parse::<u32>()
        && n >= 1
    {
        return Some(n);
    }
    for r in 1..=3 {
        for (a1, cell) in &sheet.cells {
            if let Ok(c) = Coord::parse(a1)
                && c.row == r
                && cell.display.trim().eq_ignore_ascii_case(trimmed)
            {
                return Some(c.col);
            }
        }
    }
    None
}

fn apply_focus_params(
    st: &mut ExcelStudioState,
    sheet: Option<&str>,
    range: Option<&str>,
    column: Option<&str>,
    row: Option<u32>,
    find_value: Option<&str>,
    message: Option<String>,
) {
    if let Some(sn) = sheet
        && let Ok(idx) = st.workbook.sheet_index(sn)
    {
        st.active_sheet = idx;
    }
    if let Some(rs) = range
        && let Ok(r) = Range::parse(rs)
    {
        st.set_range_selection(r);
    } else if let Some(col_spec) = column {
        let resolved_col = st
            .current_sheet()
            .and_then(|s| resolve_sheet_column(s, col_spec));
        if let Some(c) = resolved_col {
            let (rows, _) = st.grid_bounds();
            let target_r = row.unwrap_or(rows.min(30));
            if let Some(r_exact) = row {
                st.set_single_selection(Coord { row: r_exact.max(1), col: c });
            } else {
                st.set_range_selection(Range {
                    start: Coord { row: 1, col: c },
                    end: Coord { row: target_r.max(1), col: c },
                });
            }
        }
    } else if let Some(r_exact) = row {
        let (_, cols) = st.grid_bounds();
        st.set_range_selection(Range {
            start: Coord { row: r_exact.max(1), col: 1 },
            end: Coord { row: r_exact.max(1), col: cols.max(1) },
        });
    }
    if let Some(fv) = find_value.filter(|s| !s.trim().is_empty()) {
        st.find_open = true;
        st.find_query = fv.to_owned();
        st.find_active_index = 0;
        st.jump_to_find_match(0);
    }
    if let Some(m) = message {
        st.notice = Some(m);
    }
}

fn sort_active_sheet_by_column(st: &mut ExcelStudioState, ascending: bool) -> Result<usize, String> {
    let col = st.selected.col;
    let Some(sheet_name) = st.current_sheet_name() else {
        return Err("没有活动工作表".into());
    };
    let max_r = st
        .current_sheet()
        .map(|s| {
            s.cells
                .keys()
                .filter_map(|a1| Coord::parse(a1).ok())
                .map(|c| c.row)
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    let header_row = if st.selected.row < max_r {
        st.selected.row
    } else {
        1
    };
    ops::sort_sheet_by_column(&mut st.workbook, &sheet_name, col, header_row, ascending)
        .map_err(|e| format!("排序失败：{e}"))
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
                    self.state.excel_studio.renaming_sheet = false;
                    self.state.excel_studio.set_single_selection(Coord { row: 1, col: 1 });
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
                self.state.excel_studio.context_menu = None;
                self.maybe_apply_excel_format_painter(row, col);
                self.state.excel_studio.set_single_selection(Coord { row, col });
                Task::none()
            }
            SelectColumn(col) => {
                let max_r = self
                    .state
                    .excel_studio
                    .current_sheet()
                    .map(|s| {
                        s.cells
                            .keys()
                            .filter_map(|k| Coord::parse(k).ok())
                            .map(|c| c.row)
                            .max()
                            .unwrap_or(1)
                    })
                    .unwrap_or(1)
                    .max(1);
                self.state.excel_studio.set_range_selection(Range {
                    start: Coord { row: 1, col },
                    end: Coord { row: max_r, col },
                });
                Task::none()
            }
            SelectRow(row) => {
                let max_c = self
                    .state
                    .excel_studio
                    .current_sheet()
                    .map(|s| {
                        s.cells
                            .keys()
                            .filter_map(|k| Coord::parse(k).ok())
                            .map(|c| c.col)
                            .max()
                            .unwrap_or(1)
                    })
                    .unwrap_or(1)
                    .max(1);
                self.state.excel_studio.set_range_selection(Range {
                    start: Coord { row, col: 1 },
                    end: Coord { row, col: max_c },
                });
                Task::none()
            }
            NameBoxChanged(v) => {
                self.state.excel_studio.name_box_input = v;
                Task::none()
            }
            CommitNameBox => {
                let raw = self.state.excel_studio.name_box_input.trim().to_owned();
                if let Ok(r) = Range::parse(&raw) {
                    self.state.excel_studio.set_range_selection(r);
                    self.state.excel_studio.error = None;
                } else {
                    self.state.excel_studio.error = Some(format!("无效的单元格或区域地址：{raw}（示例：F4 或 B4:F8）"));
                }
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
                    "MIN" => format!("=MIN({range})"),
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
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let sel = st.selection_range();
                st.push_undo();
                let mut edits = BTreeMap::new();
                for coord in sel.iter() {
                    edits.insert(coord.a1(), Input::Blank);
                }
                if let Err(e) = ops::write_cells(&mut st.workbook, &sheet, edits) {
                    st.undo_stack.pop();
                    st.error = Some(format!("清空失败：{e}"));
                } else {
                    st.dirty = true;
                    st.sync_formula_input();
                }
                Task::none()
            }
            ClearFormatting => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let range_a1 = st.selection_a1();
                st.push_undo();
                let patch = StylePatch {
                    bold: Some(false),
                    italic: Some(false),
                    color: Some(None),
                    fill: Some(None),
                    align: Some(None),
                    number_format: Some(None),
                };
                if let Err(e) = ops::format_range(&mut st.workbook, &sheet, &range_a1, &patch, None) {
                    st.undo_stack.pop();
                    st.error = Some(format!("清除格式失败：{e}"));
                } else {
                    st.dirty = true;
                    st.notice = Some(format!("已清除 {range_a1} 格式"));
                }
                Task::none()
            }
            FillDown => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let range_a1 = st.selection_a1();
                st.push_undo();
                match ops::fill_down(&mut st.workbook, &sheet, &range_a1) {
                    Ok(n) => {
                        st.dirty = true;
                        st.sync_formula_input();
                        st.notice = Some(format!("已向下填充 {n} 个单元格并自动更新公式引用"));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("向下填充失败（请先选中至少 2 行区域）：{e}"));
                    }
                }
                Task::none()
            }
            ToggleBold => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let next = !st.selected_cell().is_some_and(|c| c.style.bold);
                let a1 = st.selection_a1();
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
                let a1 = st.selection_a1();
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
                let a1 = st.selection_a1();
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
                let a1 = st.selection_a1();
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
            SetTextColor(color) => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let a1 = st.selection_a1();
                st.push_undo();
                let patch = StylePatch { color: Some(color), ..StylePatch::default() };
                if let Err(e) = ops::format_range(&mut st.workbook, &sheet, &a1, &patch, None) {
                    st.undo_stack.pop();
                    st.error = Some(format!("设置字色失败：{e}"));
                } else {
                    st.dirty = true;
                }
                Task::none()
            }
            SetFillColor(fill) => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let a1 = st.selection_a1();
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
            ToggleMerge => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let unmerge = st.is_selection_merged();
                let a1 = st.selection_a1();
                st.push_undo();
                if let Err(e) = ops::format_range(
                    &mut st.workbook,
                    &sheet,
                    &a1,
                    &StylePatch::default(),
                    Some(!unmerge),
                ) {
                    st.undo_stack.pop();
                    st.error = Some(format!("合并操作失败：{e}"));
                } else {
                    st.dirty = true;
                    st.notice = Some(if unmerge {
                        format!("已取消合并 {a1}")
                    } else {
                        format!("已合并单元格 {a1}")
                    });
                }
                Task::none()
            }
            AdjustColWidth(delta) => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let col = st.selected.col;
                let cur = st
                    .current_sheet()
                    .and_then(|s| s.widths.get(&col).copied())
                    .unwrap_or(16.0);
                let next = (cur + delta).clamp(8.0, 50.0);
                st.push_undo();
                if let Err(e) = ops::manage_dimensions(
                    &mut st.workbook,
                    &sheet,
                    DimensionOp::SetWidth { column: col, width: next },
                ) {
                    st.undo_stack.pop();
                    st.error = Some(format!("调整列宽失败：{e}"));
                } else {
                    st.dirty = true;
                }
                Task::none()
            }
            AutoFitColumns => {
                let st = &mut self.state.excel_studio;
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                st.push_undo();
                match ops::auto_fit_columns(&mut st.workbook, &sheet, None) {
                    Ok(cols) => {
                        st.dirty = true;
                        st.notice = Some(format!("已自适应调整 {} 列列宽", cols.len()));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("自适应列宽失败：{e}"));
                    }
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
            ToggleFindBar => {
                self.state.excel_studio.find_open = !self.state.excel_studio.find_open;
                Task::none()
            }
            FindQueryChanged(q) => {
                self.state.excel_studio.find_query = q;
                self.state.excel_studio.find_active_index = 0;
                Task::none()
            }
            ReplaceTextChanged(v) => {
                self.state.excel_studio.replace_text = v;
                Task::none()
            }
            ToggleCaseSensitive => {
                self.state.excel_studio.find_case_sensitive = !self.state.excel_studio.find_case_sensitive;
                self.state.excel_studio.find_active_index = 0;
                Task::none()
            }
            FindStep(delta) => {
                let st = &mut self.state.excel_studio;
                let hits = st.find_matches();
                if hits.is_empty() {
                    st.notice = Some("未找到匹配单元格".into());
                } else {
                    let len = hits.len() as isize;
                    let cur = (st.find_active_index as isize).rem_euclid(len);
                    let next = (cur + delta).rem_euclid(len) as usize;
                    st.jump_to_find_match(next);
                }
                Task::none()
            }
            ReplaceCurrent => {
                let st = &mut self.state.excel_studio;
                let hits = st.find_matches();
                if hits.is_empty() || st.find_query.is_empty() {
                    st.notice = Some("没有可替换的匹配单元格".into());
                    return Task::none();
                }
                let Some(sheet) = st.current_sheet_name() else { return Task::none(); };
                let idx = st.find_active_index.min(hits.len() - 1);
                let coord = hits[idx];
                let a1 = coord.a1();
                let old_raw = st
                    .current_sheet()
                    .and_then(|s| s.cells.get(&a1))
                    .map(|c| c.raw.clone())
                    .unwrap_or_default();
                let next_raw = if st.find_case_sensitive {
                    old_raw.replace(&st.find_query, &st.replace_text)
                } else {
                    // Replace case-insensitively on raw cell text
                    let q_lower = st.find_query.to_lowercase();
                    let raw_lower = old_raw.to_lowercase();
                    if let Some(pos) = raw_lower.find(&q_lower) {
                        format!(
                            "{}{}{}",
                            &old_raw[..pos],
                            st.replace_text,
                            &old_raw[(pos + st.find_query.len()).min(old_raw.len())..]
                        )
                    } else {
                        st.replace_text.clone()
                    }
                };
                st.push_undo();
                let mut edits = BTreeMap::new();
                edits.insert(a1, Input::Text(next_raw));
                if let Err(e) = ops::write_cells(&mut st.workbook, &sheet, edits) {
                    st.undo_stack.pop();
                    st.error = Some(format!("替换失败：{e}"));
                } else {
                    st.dirty = true;
                    let rem = st.find_matches();
                    if !rem.is_empty() {
                        st.jump_to_find_match(idx % rem.len());
                    } else {
                        st.sync_formula_input();
                    }
                    st.notice = Some("已替换当前匹配单元格".into());
                }
                Task::none()
            }
            RunReplaceAll => {
                let st = &mut self.state.excel_studio;
                if st.find_query.is_empty() {
                    return Task::none();
                }
                let sheet = st.current_sheet_name();
                let q = st.find_query.clone();
                let rep = st.replace_text.clone();
                let cs = st.find_case_sensitive;
                st.push_undo();
                match ops::search_replace(&mut st.workbook, sheet.as_deref(), &q, &rep, cs, false) {
                    Ok(0) => {
                        st.undo_stack.pop();
                        st.notice = Some("当前工作表未找到匹配项".into());
                    }
                    Ok(n) => {
                        st.dirty = true;
                        st.sync_formula_input();
                        st.notice = Some(format!("已替换 {n} 处匹配并重算公式"));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("全部替换失败：{e}"));
                    }
                }
                Task::none()
            }
            CopySelectionTsv => {
                self.state.excel_studio.context_menu = None;
                let tsv = self.state.excel_studio.selection_to_tsv();
                let sel = self.state.excel_studio.selection_a1();
                self.state.excel_studio.notice = Some(format!("已复制 {sel}（TSV 格式，可直接粘贴到 Excel）"));
                iced::clipboard::write(tsv)
            }
            PasteClipboardTsv => {
                self.state.excel_studio.context_menu = None;
                iced::clipboard::read().map(|txt| Message::Excel(PasteClipboardLoaded(txt)))
            }
            PasteClipboardLoaded(Some(raw)) => {
                let text = raw.replace("\r\n", "\n").replace('\r', "\n");
                let lines: Vec<&str> = text.lines().collect();
                if lines.is_empty() {
                    return Task::none();
                }
                let st = &mut self.state.excel_studio;
                let Some(sheet_name) = st.current_sheet_name() else {
                    return Task::none();
                };
                let start = st.selected;
                let mut edits = BTreeMap::new();
                for (dr, line) in lines.iter().enumerate() {
                    for (dc, val) in line.split('\t').enumerate() {
                        let coord = Coord {
                            row: start.row + dr as u32,
                            col: start.col + dc as u32,
                        };
                        edits.insert(coord.a1(), Input::Text(val.to_owned()));
                    }
                }
                let count = edits.len();
                if count > 0 {
                    st.push_undo();
                    if ops::write_cells(&mut st.workbook, &sheet_name, edits).is_ok() {
                        st.dirty = true;
                        st.sync_formula_input();
                        st.notice = Some(format!("已从剪贴板粘贴 {count} 个单元格"));
                    } else {
                        st.undo_stack.pop();
                    }
                }
                Task::none()
            }
            PasteClipboardLoaded(None) => Task::none(),
            SetRibbonTab(tab) => {
                self.state.excel_studio.ribbon_tab = tab;
                self.state.excel_studio.context_menu = None;
                Task::none()
            }
            SetRowDensity(density) => {
                self.state.excel_studio.row_density = density;
                Task::none()
            }
            OpenCellContextMenu(row, col) => {
                let st = &mut self.state.excel_studio;
                let coord = Coord { row, col };
                if !st.selection_range().contains(coord) {
                    st.set_single_selection(coord);
                }
                st.context_menu = Some(ExcelContextMenu { row, col });
                Task::none()
            }
            HideContextMenu => {
                self.state.excel_studio.context_menu = None;
                Task::none()
            }
            TriggerAiAnalyze(goal) => {
                let target = self
                    .state
                    .excel_studio
                    .file_path
                    .clone()
                    .unwrap_or_else(|| self.state.excel_studio.title.clone());
                let sheet = self
                    .state
                    .excel_studio
                    .current_sheet_name()
                    .unwrap_or_else(|| "Sheet1".into());
                let range = self.state.excel_studio.selection_a1();
                let prompt = format!(
                    "请使用 excel 工具对工作簿（{target}）中工作表「{sheet}」的选区 {range} 进行「{goal}」：核查公式与数值异常，如有可优化项直接写入工作表并说明结论。"
                );
                self.state.code_chat.open = true;
                self.state.code_chat.draft = prompt.clone();
                self.state.code_chat.draft_editor = iced::widget::text_editor::Content::with_text(&prompt);
                self.state.excel_studio.context_menu = None;
                self.state.excel_studio.notice = Some(format!("已在右侧 AI 助手填入「{goal}」指令"));
                Task::none()
            }
            DismissNotice => {
                self.state.excel_studio.notice = None;
                self.state.excel_studio.error = None;
                Task::none()
            }
            PickImportCsv => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                |paths| Message::Excel(CsvPicked(paths)),
            ),
            CsvPicked(paths) => {
                let st = &mut self.state.excel_studio;
                let mut imported = 0usize;
                for raw in paths {
                    let clean = strip_verbatim_prefix(&raw);
                    let Ok(content) = std::fs::read_to_string(&clean) else {
                        continue;
                    };
                    let rows = parse_csv_rows(content.trim_start_matches('\u{feff}'));
                    if rows.is_empty() {
                        continue;
                    }
                    if imported == 0 {
                        st.push_undo();
                    }
                    let base = Path::new(&clean)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("CSV")
                        .chars()
                        .filter(|c| !"[]:*?/\\".contains(*c) && !c.is_control())
                        .take(24)
                        .collect::<String>();
                    let name = next_unique_sheet_name(
                        &st.workbook,
                        if base.is_empty() { "CSV" } else { &base },
                    );
                    let mut sheet = Sheet {
                        name: name.clone(),
                        frozen: true,
                        ..Sheet::default()
                    };
                    for (ri, r) in rows.into_iter().take(2000).enumerate() {
                        for (ci, val) in r.into_iter().take(100).enumerate() {
                            if val.is_empty() {
                                continue;
                            }
                            let a1 = Coord {
                                row: ri as u32 + 1,
                                col: ci as u32 + 1,
                            }
                            .a1();
                            let mut cell = Cell::from_raw(val);
                            if ri == 0 {
                                cell.style.bold = true;
                                cell.style.fill = Some("#DAEFE5".into());
                            }
                            sheet.cells.insert(a1, cell);
                        }
                    }
                    st.workbook.sheets.push(sheet);
                    st.active_sheet = st.workbook.sheets.len() - 1;
                    imported += 1;
                }
                if imported > 0 {
                    recalculate(&mut st.workbook);
                    st.dirty = true;
                    st.set_single_selection(Coord { row: 1, col: 1 });
                    st.notice = Some(format!("已导入 {imported} 个 CSV 工作表"));
                }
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
            ToggleFormatPainter
            | AdjustDecimals(_)
            | DeduplicateColumn
            | ToggleGridlines
            | ToggleHeaders
            | ToggleWrapText
            | ToggleShowFormulas
            | ToggleCondHeatmap
            | SetZoom(_) => self.handle_excel_ext(msg),
            ActionPoll(Err(_)) => {
                self.state.excel_studio.action_polling = false;
                Task::none()
            }
            ActionPoll(Ok(payload)) => {
                self.state.excel_studio.action_polling = false;
                if let Some(seq) = payload["latest_seq"].as_u64().or_else(|| payload["seq"].as_u64()) {
                    self.state.excel_studio.action_seq = self.state.excel_studio.action_seq.max(seq);
                }
                let Some(actions) = payload["actions"].as_array() else {
                    return Task::none();
                };
                for item in actions {
                    if let Some(seq) = item["seq"].as_u64() {
                        self.state.excel_studio.action_seq = self.state.excel_studio.action_seq.max(seq);
                    }
                }
                let ws = self.state.active_workspace();
                let mut tasks = Vec::new();
                for item in actions {
                    let kind = item["action"].as_str().unwrap_or("");
                    let params = &item["params"];
                    match kind {
                        "workbook_updated" => {
                            let Some(raw_path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) else {
                                continue;
                            };
                            let resolved = resolve_excel_path(&ws, raw_path);
                            let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                            let created = params["created"].as_bool().unwrap_or(false);
                            if created {
                                tasks.push(self.update(Message::Excel(RefreshFiles)));
                            }
                            let same_open = self.state.excel_studio.file_path.as_deref().is_some_and(|cur| {
                                let a = cur.replace('\\', "/");
                                if cfg!(windows) { a.eq_ignore_ascii_case(&display) } else { a == display }
                            });
                            let auto_open_created = created
                                && self.state.active_dock == ActiveDock::Excel
                                && self.state.excel_studio.file_path.is_none();
                            if same_open || auto_open_created {
                                let sheet = params["sheet"].as_str().map(str::to_owned);
                                let range = params["range"].as_str().map(str::to_owned);
                                let tool = params["tool"].as_str().unwrap_or("excel").to_owned();
                                tasks.push(
                                    Task::future(async move {
                                        tokio::task::spawn_blocking(move || {
                                            let bytes = std::fs::read(&resolved).ok()?;
                                            let wb = codec::decode(&bytes).ok()?;
                                            Some((display, wb))
                                        })
                                        .await
                                        .ok()
                                        .flatten()
                                    })
                                    .then(move |loaded| match loaded {
                                        Some((path, wb)) => Task::done(Message::Excel(AiSyncedReload {
                                            path,
                                            wb,
                                            sheet: sheet.clone(),
                                            range: range.clone(),
                                            column: None,
                                            row: None,
                                            find_value: None,
                                            tool: tool.clone(),
                                            message: None,
                                        })),
                                        None => Task::none(),
                                    }),
                                );
                            }
                        }
                        "focus_view" => {
                            self.state.active_dock = ActiveDock::Excel;
                            let sheet = params["sheet"].as_str().map(str::to_owned);
                            let range = params["range"].as_str().map(str::to_owned);
                            let column = params["column"].as_str().map(str::to_owned);
                            let row = params["row"].as_u64().map(|r| r as u32);
                            let find_value = params["find_value"].as_str().map(str::to_owned);
                            let message = params["message"].as_str().map(str::to_owned);
                            if let Some(raw_path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) {
                                let resolved = resolve_excel_path(&ws, raw_path);
                                let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                                let same_open = self.state.excel_studio.file_path.as_deref().is_some_and(|cur| {
                                    let a = cur.replace('\\', "/");
                                    if cfg!(windows) { a.eq_ignore_ascii_case(&display) } else { a == display }
                                });
                                if !same_open && resolved.is_file() {
                                    tasks.push(
                                        Task::future(async move {
                                            tokio::task::spawn_blocking(move || {
                                                let bytes = std::fs::read(&resolved).ok()?;
                                                let wb = codec::decode(&bytes).ok()?;
                                                Some((display, wb))
                                            })
                                            .await
                                            .ok()
                                            .flatten()
                                        })
                                        .then(move |loaded| match loaded {
                                            Some((path, wb)) => Task::done(Message::Excel(AiSyncedReload {
                                                path,
                                                wb,
                                                sheet: sheet.clone(),
                                                range: range.clone(),
                                                column: column.clone(),
                                                row,
                                                find_value: find_value.clone(),
                                                tool: String::new(),
                                                message: message.clone(),
                                            })),
                                            None => Task::none(),
                                        }),
                                    );
                                    continue;
                                }
                            }
                            apply_focus_params(
                                &mut self.state.excel_studio,
                                sheet.as_deref(),
                                range.as_deref(),
                                column.as_deref(),
                                row,
                                find_value.as_deref(),
                                message,
                            );
                        }
                        _ => {}
                    }
                }
                if payload["truncated"].as_bool() == Some(true)
                    && tasks.is_empty()
                    && let Some(path) = self.state.excel_studio.file_path.clone()
                {
                    tasks.push(self.update(Message::Excel(OpenFile(path))));
                }
                Task::batch(tasks)
            }
            AiSyncedReload {
                path,
                wb,
                sheet,
                range,
                column,
                row,
                find_value,
                tool,
                message,
            } => {
                let st = &mut self.state.excel_studio;
                st.apply_ai_synced_workbook(path, wb, sheet.as_deref(), range.as_deref(), &tool);
                if column.is_some() || row.is_some() || find_value.is_some() || message.is_some() {
                    apply_focus_params(
                        st,
                        sheet.as_deref(),
                        range.as_deref(),
                        column.as_deref(),
                        row,
                        find_value.as_deref(),
                        message,
                    );
                }
                Task::none()
            }
        }
    }
}
