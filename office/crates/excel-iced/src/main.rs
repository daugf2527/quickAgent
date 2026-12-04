#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod model;
mod worksheet;
use iced::widget::scrollable::{AbsoluteOffset, Direction, Scrollbar};
use iced::widget::{
    Space, button, column, container, pick_list, row, scrollable, text, text_input, tooltip,
};
use iced::{Alignment, Border, Element, Length, Task, event, keyboard};
use model::*;
use quickagent_iced_sdk::{
    cli::{StudioLaunchArgs, parse_launch_args},
    client::normalize_posix_path,
    headless::{HeadlessStudioApp, run_headless_cli},
    theme::{self, Palette, StudioTone},
};
use serde_json::{Value, json};
use std::{collections::VecDeque, path::PathBuf};
use worksheet::{Edit, OpenFile};

type OpenResult = Result<(OpenFile, Value, Option<String>), String>;
const FORMULA: &str = "excel:formula";

const W: f32 = 124.;
const H: f32 = 28.;
const GUTTER: f32 = 52.;
const GRID: &str = "excel:grid";
const HEAD: &str = "excel:columns";
const GUT: &str = "excel:rows";

#[derive(Debug, Clone)]
enum Msg {
    Paths(Vec<String>),
    FileInput(String),
    Load,
    Pick(String),
    NewBook,
    CloseRequested(iced::window::Id),
    CancelClose,
    DiscardAndClose,
    Loaded(OpenResult, Option<Value>),
    Saved(Result<OpenFile, String>),
    SearchInput(String),
    Search,
    Address(String),
    Focus,
    Select(Cell),
    Extend,
    Sheet(usize),
    EditCell(Option<String>),
    Move(i32, i32, bool),
    Undo,
    Redo,
    Copy,
    Paste,
    PasteText(Option<String>),
    Clear,
    Sort(bool),
    Format(Value),
    Formula(String),
    Commit,
    Cancel,
    Mutated(Result<Value, String>, Option<String>),
    Page(i32, i32),
    Scroll(AbsoluteOffset, iced::Size),
    RowCol(&'static str),
    SheetName(String),
    NewSheet,
    RenameSheet,
    Out(String),
    DeleteSheet,
    Save(bool),
    Action(Result<String, String>),
    Tone,
    Sync,
    PollStudioActions,
    StudioActionsLoaded(u64, Vec<Value>),
}
struct Excel {
    tone: StudioTone,
    root: PathBuf,
    backend: Backend,
    files: Vec<String>,
    input: String,
    output: String,
    book: Value,
    file: Option<OpenFile>,
    source: Option<String>,
    sheet: usize,
    anchor: Cell,
    cursor: Cell,
    origin: Cell,
    viewport: (AbsoluteOffset, iced::Size),
    extend: bool,
    coord_input: String,
    formula: String,
    query: String,
    sheet_name: String,
    status: String,
    busy: bool,
    close_pending: Option<iced::window::Id>,
    revision: u64,
    saved_revision: u64,
    next_revision: u64,
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
    summary: (usize, f64),
    last_action_seq: u64,
}

struct Snapshot {
    book: Value,
    revision: u64,
    sheet: usize,
    anchor: Cell,
    cursor: Cell,
}
fn work<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
    map: impl FnOnce(Result<T, String>) -> Msg + Send + 'static,
) -> Task<Msg> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(f)
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| format!("{e:#}")))
        },
        map,
    )
}
fn tool<'a>(label: &'a str, msg: Msg, p: Palette) -> button::Button<'a, Msg> {
    button(text(label).size(13).shaping(text::Shaping::Advanced))
        .padding([7, 11])
        .style(theme::pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 5.))
        .on_press(msg)
}
fn hint<'a>(label: &'a str, desc: &'a str, msg: Msg, p: Palette) -> Element<'a, Msg> {
    tooltip(
        tool(label, msg, p),
        container(text(desc).size(12).shaping(text::Shaping::Advanced))
            .padding(6)
            .style(move |_| theme::bordered_card(p.bg_panel, p.border, 4.)),
        tooltip::Position::FollowCursor,
    )
    .into()
}
fn small_input<'a>(
    prompt: &str,
    value: &str,
    f: impl Fn(String) -> Msg + 'a,
    p: Palette,
) -> text_input::TextInput<'a, Msg> {
    text_input(prompt, value)
        .on_input(f)
        .size(13)
        .padding([6, 9])
        .style(move |iced_theme, status| {
            let mut style = theme::studio_input_style(p)(iced_theme, status);
            if p.is_dark {
                style.placeholder = p.ink_2;
            }
            style
        })
}
impl Excel {
    fn start(args: &StudioLaunchArgs) -> (Self, Task<Msg>) {
        let root = args
            .workspace
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
        let mut app = Self {
            tone: args.theme,
            root: root.clone(),
            backend: Backend::new(args),
            files: vec![],
            input: args.file.clone().unwrap_or_default(),
            output: "工作簿.xlsx".into(),
            book: worksheet::blank(),
            file: None,
            source: None,
            sheet: 0,
            anchor: (0, 0),
            cursor: (0, 0),
            origin: (0, 0),
            viewport: (AbsoluteOffset::default(), iced::Size::ZERO),
            extend: false,
            coord_input: String::new(),
            formula: String::new(),
            query: String::new(),
            sheet_name: String::new(),
            status: "已新建工作簿".into(),
            busy: false,
            close_pending: None,
            revision: 0,
            saved_revision: 0,
            next_revision: 1,
            undo: VecDeque::new(),
            redo: Vec::new(),
            summary: (0, 0.),
            last_action_seq: 0,
        };
        app.refresh();
        let mut tasks = Vec::new();
        if !args.is_headless_mode() {
            tasks.push(work(
                move || Ok(paths(&root)),
                |r| Msg::Paths(r.unwrap_or_default()),
            ));
        }
        if !app.input.is_empty() {
            tasks.push(app.load(None));
        }
        (app, Task::batch(tasks))
    }
    fn sheet(&self) -> &Value {
        &self.book["sheets"][self.sheet]
    }
    fn sheet_title(&self) -> &str {
        self.sheet()["name"].as_str().unwrap_or("Sheet")
    }
    fn relative_path(&self, path: &std::path::Path) -> String {
        use quickagent_iced_sdk::client::strip_verbatim_prefix;
        let short = self
            .root
            .canonicalize()
            .ok()
            .and_then(|root| path.strip_prefix(strip_verbatim_prefix(&root)).ok())
            .unwrap_or(path);
        normalize_posix_path(&short.to_string_lossy())
    }

    fn name(&self) -> String {
        self.file
            .as_ref()
            .and_then(|f| f.path.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名工作簿".into())
    }
    fn raw(&self) -> String {
        let cell = &self.sheet()["cells"][address(self.cursor)];
        cell["raw"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| cell["formula"].as_str().map(|s| format!("={s}")))
            .unwrap_or_default()
    }
    fn range_name(&self) -> String {
        let (a, b) = bounds(self.anchor, self.cursor);
        if a == b {
            address(a)
        } else {
            format!("{}:{}", address(a), address(b))
        }
    }
    fn refresh(&mut self) {
        self.coord_input = self.range_name();
        self.formula = self.raw();
        self.summary = stats(self.sheet(), self.anchor, self.cursor);
    }
    fn locate(&mut self, sheet: usize, anchor: Cell, cursor: Cell) -> Task<Msg> {
        self.sheet = sheet;
        self.anchor = anchor;
        self.cursor = cursor;
        self.viewport.0 = AbsoluteOffset::default();
        self.origin = (
            (cursor.0 / PAGE_R * PAGE_R).min(ROWS - PAGE_R),
            (cursor.1 / PAGE_C * PAGE_C).min(COLS - PAGE_C),
        );
        self.refresh();
        let x = (cursor.1 - self.origin.1) as f32 * W;
        let y = (cursor.0 - self.origin.0) as f32 * H;
        self.viewport.0 = AbsoluteOffset { x, y };
        Task::batch([
            iced::widget::operation::scroll_to(GRID, AbsoluteOffset { x, y }),
            iced::widget::operation::scroll_to(HEAD, AbsoluteOffset { x, y: 0. }),
            iced::widget::operation::scroll_to(GUT, AbsoluteOffset { x: 0., y }),
        ])
    }
    fn has_draft(&self) -> bool {
        self.formula != self.raw()
    }

    fn dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    fn can_switch(&mut self) -> bool {
        if self.has_draft() {
            self.status = "请先确认或取消单元格编辑".into();
            false
        } else if self.dirty() {
            self.status = "请先保存当前工作簿再切换".into();
            false
        } else {
            true
        }
    }

    fn reset(&mut self, book: Value, file: Option<OpenFile>, source: Option<String>) {
        self.book = book;
        self.file = file;
        self.source = source;
        self.revision = 0;
        self.saved_revision = 0;
        self.next_revision = 1;
        self.undo.clear();
        self.redo.clear();
        self.extend = false;
        self.sheet_name.clear();
    }

    fn load(&mut self, focus: Option<Value>) -> Task<Msg> {
        if self.busy || !self.can_switch() {
            return Task::none();
        }
        self.busy = true;
        self.status = "正在打开工作簿…".into();
        let (root, input) = (self.root.clone(), self.input.clone());
        work(
            move || worksheet::open(&root, &input),
            move |result| Msg::Loaded(result, focus),
        )
    }

    fn save(&mut self, save_as: bool) -> Task<Msg> {
        if self.busy {
            return Task::none();
        }
        if self.has_draft() {
            self.status = "请先确认或取消单元格编辑，再保存".into();
            return Task::none();
        }
        let previous = if save_as { None } else { self.file.clone() };
        if previous.is_some() && !self.dirty() {
            self.status = "工作簿已保存，无需重复保存".into();
            return Task::none();
        }
        let target = previous.as_ref().map_or_else(
            || self.output.clone(),
            |f| f.path.to_string_lossy().into_owned(),
        );
        let (root, book, source) = (self.root.clone(), self.book.clone(), self.source.clone());
        self.busy = true;
        self.status = "正在保存工作簿…".into();
        work(
            move || worksheet::save(&root, &target, book, source, previous),
            Msg::Saved,
        )
    }

    fn edit(&mut self, edit: Edit, sheet: Option<String>) -> Task<Msg> {
        self.busy = true;
        self.status = "正在更新工作簿…".into();
        let (book, active) = (self.book.clone(), self.sheet);
        work(
            move || worksheet::edit(book, active, edit),
            move |r| Msg::Mutated(r, sheet),
        )
    }

    fn operation(&mut self, op: Value, sheet: Option<String>) -> Task<Msg> {
        self.edit(Edit::Operation(op), sheet)
    }

    fn swap_snapshot(&mut self, book: Value, revision: u64) -> Snapshot {
        Snapshot {
            book: std::mem::replace(&mut self.book, book),
            revision: std::mem::replace(&mut self.revision, revision),
            sheet: self.sheet,
            anchor: self.anchor,
            cursor: self.cursor,
        }
    }

    fn history(&mut self, redo: bool) -> Task<Msg> {
        let snapshot = if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        };
        if let Some(next) = snapshot {
            let old = self.swap_snapshot(next.book, next.revision);
            if redo {
                self.undo.push_back(old);
            } else {
                self.redo.push(old);
            }
            self.status = if redo { "已重做" } else { "已撤销" }.into();
            return self.locate(next.sheet, next.anchor, next.cursor);
        }
        Task::none()
    }

    fn move_selection(&mut self, dr: i32, dc: i32, extend: bool) -> Task<Msg> {
        let next = (
            self.cursor
                .0
                .saturating_add_signed(dr as isize)
                .min(ROWS - 1),
            self.cursor
                .1
                .saturating_add_signed(dc as isize)
                .min(COLS - 1),
        );
        if next == self.cursor {
            return Task::none();
        }
        let anchor = if extend { self.anchor } else { next };
        // Keep the current scroll offset while moving within the visible portion of the page.
        if next.0 >= self.origin.0 && next.1 >= self.origin.1 {
            let x = (next.1 - self.origin.1) as f32 * W;
            let y = (next.0 - self.origin.0) as f32 * H;
            let view = self.viewport;
            if x >= view.0.x
                && x + W <= view.0.x + view.1.width
                && y >= view.0.y
                && y + H <= view.0.y + view.1.height
            {
                self.anchor = anchor;
                self.cursor = next;
                self.refresh();
                return Task::none();
            }
        }
        self.locate(self.sheet, anchor, next)
    }
    fn update_ui(&mut self, msg: Msg) -> Task<Msg> {
        if self.busy
            && !matches!(
                msg,
                Msg::Loaded(..)
                    | Msg::Saved(_)
                    | Msg::Mutated(..)
                    | Msg::Action(_)
                    | Msg::Scroll(..)
                    | Msg::Paths(_)
                    | Msg::Tone
                    | Msg::StudioActionsLoaded(..)
            )
        {
            return Task::none();
        }
        if matches!(
            msg,
            Msg::Select(_)
                | Msg::Move(..)
                | Msg::Sheet(_)
                | Msg::Focus
                | Msg::Search
                | Msg::Undo
                | Msg::Redo
                | Msg::Paste
                | Msg::PasteText(_)
                | Msg::Clear
                | Msg::Sort(_)
                | Msg::Format(_)
                | Msg::RowCol(_)
                | Msg::NewSheet
                | Msg::RenameSheet
                | Msg::DeleteSheet
        ) && self.has_draft()
        {
            self.status = "请先确认或取消单元格编辑".into();
            return iced::widget::operation::focus(FORMULA);
        }
        match msg {
            Msg::CloseRequested(id) => {
                if self.dirty() || self.has_draft() {
                    self.close_pending = Some(id);
                } else {
                    return iced::window::close(id);
                }
            }
            Msg::CancelClose => self.close_pending = None,
            Msg::DiscardAndClose => {
                if let Some(id) = self.close_pending.take() {
                    return iced::window::close(id);
                }
            }
            Msg::NewBook => {
                if !self.can_switch() {
                    return Task::none();
                }
                self.reset(worksheet::blank(), None, None);
                self.input.clear();
                self.output = "工作簿.xlsx".into();
                self.status = "已新建工作簿".into();
                return self.locate(0, (0, 0), (0, 0));
            }
            Msg::Paths(p) => self.files = p,
            Msg::FileInput(s) => self.input = s,
            Msg::Pick(s) => {
                self.input = s;
                return self.load(None);
            }
            Msg::Load => return self.load(None),
            Msg::Loaded(r, focus) => {
                self.busy = false;
                match r {
                    Ok((file, book, source)) => {
                        self.input = self.relative_path(&file.path);
                        self.output = format!(
                            "{}-副本.xlsx",
                            file.path.file_stem().unwrap_or_default().to_string_lossy()
                        );
                        self.reset(book, Some(file), source);
                        self.status = "已打开工作簿".into();
                        let reset = self.locate(0, (0, 0), (0, 0));
                        return if let Some(params) = focus {
                            self.apply_studio_action("focus_view", &params)
                        } else {
                            reset
                        };
                    }
                    Err(e) => self.status = format!("打开失败：{e}"),
                }
            }
            Msg::SearchInput(s) => self.query = s,
            Msg::Search => {
                if let Some((sheet, c)) = find(&self.book, &self.query, (self.sheet, self.cursor)) {
                    self.status = format!("找到“{}” · {}", self.query, address(c));
                    return self.locate(sheet, c, c);
                } else {
                    self.status = "未找到匹配的值或公式".into();
                }
            }
            Msg::Address(s) => self.coord_input = s,
            Msg::Focus => {
                if let Some((a, b)) = range(&self.coord_input) {
                    return self.locate(self.sheet, b, a);
                } else {
                    self.status = "请输入单元格地址或区域，例如 A1 或 A1:B5".into();
                }
            }
            Msg::Select(c) => {
                if !self.extend {
                    self.anchor = c;
                }
                self.cursor = c;
                self.refresh();
            }
            Msg::Extend => self.extend = !self.extend,
            Msg::Sheet(i) => return self.locate(i, (0, 0), (0, 0)),
            Msg::Formula(s) => self.formula = s,
            Msg::EditCell(seed) => {
                if let Some(seed) = seed {
                    self.formula = seed;
                }
                return Task::batch([
                    iced::widget::operation::focus(FORMULA),
                    iced::widget::operation::move_cursor_to_end(FORMULA),
                ]);
            }
            Msg::Cancel => {
                self.formula = self.raw();
                return unfocus_inputs();
            }
            Msg::Commit => {
                if !self.has_draft() {
                    return unfocus_inputs();
                }
                let sheet = self.sheet_title();
                let cells = json!({address(self.cursor): self.formula});
                return self.operation(json!({"op":"write", "sheet":sheet, "cells":cells}), None);
            }
            Msg::Move(dr, dc, extend) => return self.move_selection(dr, dc, extend),
            Msg::Undo => return self.history(false),
            Msg::Redo => return self.history(true),
            Msg::Copy => match worksheet::copy_values(self.sheet(), self.anchor, self.cursor) {
                Ok(tsv) => {
                    self.status = format!("已复制 {} 的值", self.range_name());
                    return iced::clipboard::write(tsv);
                }
                Err(err) => self.status = err.to_string(),
            },
            Msg::Paste => {
                return iced::clipboard::read()
                    .map(|text| Msg::PasteText(text.filter(|s| !s.is_empty())));
            }
            Msg::PasteText(Some(text)) => {
                return self.edit(Edit::Paste(bounds(self.anchor, self.cursor).0, text), None);
            }
            Msg::PasteText(None) => self.status = "剪贴板中没有文本".into(),
            Msg::Clear => return self.edit(Edit::Clear(self.anchor, self.cursor), None),
            Msg::Sort(asc) => return self.edit(Edit::Sort(self.anchor, self.cursor, asc), None),
            Msg::Format(style) => {
                return self.operation(
                    json!({"op":"format", "sheet":self.sheet_title(),
                    "range":self.range_name(), "style":style}),
                    None,
                );
            }
            Msg::RowCol(action) => {
                let (lo, hi) = bounds(self.anchor, self.cursor);
                let (first, last) = if action.ends_with("rows") {
                    (lo.0, hi.0)
                } else {
                    (lo.1, hi.1)
                };
                return self.operation(
                    json!({"op":"dimensions", "sheet":self.sheet_title(),
                    "change":{"action":action, "at":first + 1, "count":last - first + 1}}),
                    None,
                );
            }
            Msg::SheetName(s) => self.sheet_name = s,
            Msg::NewSheet | Msg::RenameSheet | Msg::DeleteSheet => {
                let name = self.sheet_name.trim();
                let sheets = self.book["sheets"].as_array().unwrap();
                if matches!(msg, Msg::DeleteSheet) {
                    if sheets.len() <= 1 {
                        self.status = "不能删除最后一张工作表".into();
                        return Task::none();
                    }
                } else if name.is_empty() {
                    self.status = "请输入工作表名称".into();
                    return Task::none();
                } else if excel_editor_engine::model::validate_name(name).is_err() {
                    self.status = "工作表名称无效：最多 31 个字符，且不能包含禁用字符".into();
                    return Task::none();
                } else if sheets.iter().enumerate().any(|(i, sheet)| {
                    !(matches!(msg, Msg::RenameSheet) && i == self.sheet)
                        && sheet["name"]
                            .as_str()
                            .is_some_and(|s| s.eq_ignore_ascii_case(name))
                }) {
                    self.status = "已有同名工作表".into();
                    return Task::none();
                }
                let change = match msg {
                    Msg::NewSheet => json!({"action":"new", "name":name}),
                    Msg::RenameSheet => {
                        json!({"action":"rename", "sheet":self.sheet_title(), "name":name})
                    }
                    _ => json!({"action":"delete", "sheet":self.sheet_title()}),
                };
                let target = if matches!(msg, Msg::DeleteSheet) {
                    self.book["sheets"]
                        .as_array()
                        .and_then(|sheets| {
                            sheets
                                .get(self.sheet + 1)
                                .or_else(|| self.sheet.checked_sub(1).and_then(|i| sheets.get(i)))
                        })
                        .and_then(|s| s["name"].as_str())
                        .map(str::to_owned)
                } else {
                    Some(name.to_owned())
                };
                return self.operation(json!({"op":"sheets", "change":change}), target);
            }
            Msg::Mutated(r, sheet) => {
                self.busy = false;
                match r {
                    Ok(book) => {
                        if book != self.book {
                            let previous = self.swap_snapshot(book, self.next_revision);
                            self.next_revision += 1;
                            if self.undo.len() == 12 {
                                self.undo.pop_front();
                            }
                            self.undo.push_back(previous);
                            self.redo.clear();
                            self.status = "修改已生效".into();
                        } else {
                            self.status = "没有修改".into();
                        }
                        if let Some(name) = sheet {
                            self.sheet_name.clear();
                            if let Some(i) = self.book["sheets"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .position(|s| s["name"] == name)
                            {
                                return self.locate(i, (0, 0), (0, 0));
                            }
                        }
                        self.refresh();
                        return unfocus_inputs();
                    }
                    Err(e) => self.status = format!("编辑失败：{e}"),
                }
            }
            Msg::Page(dr, dc) => {
                self.origin.0 = self
                    .origin
                    .0
                    .saturating_add_signed(dr as isize * PAGE_R as isize)
                    .min(ROWS - PAGE_R);
                self.origin.1 = self
                    .origin
                    .1
                    .saturating_add_signed(dc as isize * PAGE_C as isize)
                    .min(COLS - PAGE_C);
                let o: AbsoluteOffset = AbsoluteOffset::default();
                self.viewport.0 = o;
                return Task::batch([
                    iced::widget::operation::scroll_to(GRID, o),
                    iced::widget::operation::scroll_to(HEAD, o),
                    iced::widget::operation::scroll_to(GUT, o),
                ]);
            }
            Msg::Scroll(o, size) => {
                self.viewport = (o, size);
                return Task::batch([
                    iced::widget::operation::scroll_to(HEAD, AbsoluteOffset { x: o.x, y: 0. }),
                    iced::widget::operation::scroll_to(GUT, AbsoluteOffset { x: 0., y: o.y }),
                ]);
            }
            Msg::Out(s) => self.output = s,
            Msg::Save(save_as) => return self.save(save_as),
            Msg::Saved(result) => {
                self.busy = false;
                match result {
                    Ok(file) => {
                        self.saved_revision = self.revision;
                        self.close_pending = None;
                        self.input = self.relative_path(&file.path);
                        self.output = format!(
                            "{}-副本.xlsx",
                            file.path.file_stem().unwrap_or_default().to_string_lossy()
                        );
                        self.status = format!(
                            "已保存 {}",
                            file.path.file_name().unwrap_or_default().to_string_lossy()
                        );
                        self.file = Some(file);
                        let root = self.root.clone();
                        return work(
                            move || Ok(paths(&root)),
                            |r| Msg::Paths(r.unwrap_or_default()),
                        );
                    }
                    Err(e) => self.status = format!("保存失败：{e}"),
                }
            }
            Msg::Tone => self.tone = self.tone.next(),
            Msg::Sync => {
                if self.busy {
                    return Task::none();
                }
                let (api, file, sheet, selection) = (
                    self.backend.clone(),
                    self.file
                        .as_ref()
                        .map(|f| normalize_posix_path(&f.path.to_string_lossy()))
                        .unwrap_or_else(|| self.name()),
                    self.sheet_title().to_owned(),
                    self.range_name(),
                );
                self.busy = true;
                self.status = "正在同步选区…".into();
                return work(
                    move || {
                        api.sync(
                            "Excel",
                            &format!("{sheet}!{selection}"),
                            &format!("Workbook: {file}\nSheet: {sheet}\nSelection: {selection}"),
                        )?;
                        Ok("已将选区同步给 AI".to_owned())
                    },
                    Msg::Action,
                );
            }
            Msg::Action(r) => {
                self.busy = false;
                self.status = r.unwrap_or_else(|error| format!("同步失败：{error}"));
            }
            Msg::PollStudioActions => {
                if self.backend.kernel.is_none() {
                    return Task::none();
                }
                let api = self.backend.clone();
                let after_seq = self.last_action_seq;
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || api.poll_actions(after_seq))
                            .await
                            .unwrap_or((after_seq, Vec::new()))
                    },
                    |(latest, actions)| Msg::StudioActionsLoaded(latest, actions),
                );
            }
            Msg::StudioActionsLoaded(latest, actions) => {
                if latest > self.last_action_seq {
                    self.last_action_seq = latest;
                }
                let mut tasks = Vec::new();
                for act in actions {
                    if let Some(kind) = act["action"].as_str() {
                        tasks.push(self.apply_studio_action(kind, &act["params"]));
                    }
                }
                return Task::batch(tasks);
            }
        }
        Task::none()
    }
    fn apply_studio_action(&mut self, action: &str, params: &Value) -> Task<Msg> {
        if action != "focus_view" || self.busy || self.has_draft() {
            return Task::none();
        }
        if let Some(path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) {
            let target = workspace_file(&self.root, path, true);
            match target {
                Ok(target) if self.file.as_ref().is_none_or(|f| f.path != target) => {
                    self.input = normalize_posix_path(&target.to_string_lossy());
                    let mut focus = params.clone();
                    focus["path"] = Value::Null;
                    return self.load(Some(focus));
                }
                Err(err) => {
                    self.status = err.to_string();
                    return Task::none();
                }
                _ => {}
            }
        }
        let mut target_sheet = self.sheet;
        if let Some(sname) = params["sheet"].as_str().filter(|s| !s.trim().is_empty())
            && let Some(sheets) = self.book["sheets"].as_array()
            && let Some(idx) = sheets.iter().position(|s| {
                s["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case(sname.trim()))
            })
        {
            target_sheet = idx;
        }
        if let Some(raw_range) = params["range"].as_str().filter(|s| !s.trim().is_empty())
            && let Some((a, b)) = range(raw_range)
        {
            self.status = format!("AI 已定位到 {}", raw_range.trim());
            return self.locate(target_sheet, a, b);
        }
        if let Some(val) = params["find_value"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            && let Some((found_sheet, found_cell)) = find(&self.book, val, (target_sheet, (0, 0)))
        {
            self.status = format!("AI 在 {} 找到“{val}”", address(found_cell));
            return self.locate(found_sheet, found_cell, found_cell);
        }
        let col_idx = params["column"].as_str().and_then(|c| {
            let trimmed = c.trim();
            if let Some(cell) = coord(&format!("{trimmed}1")) {
                return Some(cell.1);
            }
            if let Ok(n) = trimmed.parse::<usize>()
                && (1..=COLS).contains(&n)
            {
                return Some(n - 1);
            }
            self.book["sheets"][target_sheet]["cells"]
                .as_object()
                .and_then(|cells| {
                    cells.iter().find_map(|(k, v)| {
                        let cpos = coord(k)?;
                        if cpos.0 == 0
                            && v["display"]
                                .as_str()
                                .or_else(|| v["raw"].as_str())
                                .is_some_and(|h| h.eq_ignore_ascii_case(trimmed))
                        {
                            Some(cpos.1)
                        } else {
                            None
                        }
                    })
                })
        });
        let row_idx = params["row"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .filter(|&n| n < ROWS as u64)
            .map(|n| n as usize);
        match (row_idx, col_idx) {
            (Some(r), Some(c)) => {
                self.status = format!("AI 已定位到 {}", address((r, c)));
                self.locate(target_sheet, (r, c), (r, c))
            }
            (None, Some(c)) => {
                self.status = format!("AI 已定位到 {} 列", col_name(c));
                self.locate(target_sheet, (0, c), (23, c))
            }
            (Some(r), None) => {
                self.status = format!("AI 已定位到第 {} 行", r + 1);
                self.locate(target_sheet, (r, 0), (r, 8))
            }
            (None, None) => {
                if target_sheet != self.sheet {
                    self.locate(target_sheet, (0, 0), (0, 0))
                } else {
                    Task::none()
                }
            }
        }
    }
    fn grid(&self, p: Palette) -> Element<'_, Msg> {
        let mut heads = row![].width(W * PAGE_C as f32);
        for c in self.origin.1..self.origin.1 + PAGE_C {
            let selected = in_range((self.anchor.0, c), self.anchor, self.cursor);
            heads = heads.push(grid_label(col_name(c), W, H, selected, p));
        }
        let mut nums = column![].height(H * PAGE_R as f32);
        let mut body = column![].width(W * PAGE_C as f32).height(H * PAGE_R as f32);
        let cells = &self.sheet()["cells"];
        for r in self.origin.0..self.origin.0 + PAGE_R {
            let (lo, hi) = bounds(self.anchor, self.cursor);
            nums = nums.push(grid_label(
                (r + 1).to_string(),
                GUTTER,
                H,
                (lo.0..=hi.0).contains(&r),
                p,
            ));
            let mut line = row![].width(W * PAGE_C as f32).height(H);
            for c in self.origin.1..self.origin.1 + PAGE_C {
                let v = &cells[address((r, c))];
                let raw = v["display"]
                    .as_str()
                    .or_else(|| v["raw"].as_str())
                    .unwrap_or("");
                let value = short(raw, 17);
                let numeric = v["value"].is_number();
                let formula = v["formula"].is_string();
                let active = (r, c) == self.cursor;
                let selected = in_range((r, c), self.anchor, self.cursor);
                let style = &v["style"];
                let fill = grid_color(&style["fill"]);
                let contrast = if selected {
                    p.ink_1
                } else {
                    fill.map_or(p.ink_1, background_ink)
                };
                let fg = if let Some(color) = grid_color(&style["color"]).filter(|_| !selected) {
                    color
                } else if formula && (selected || fill.is_none()) {
                    if p.is_dark {
                        iced::Color::from_rgb8(161, 241, 206)
                    } else {
                        p.brand_deep
                    }
                } else {
                    contrast
                };
                let h = match style["align"].as_str() {
                    Some("left") => Alignment::Start,
                    Some("center") => Alignment::Center,
                    Some("right") => Alignment::End,
                    _ if numeric => Alignment::End,
                    _ => Alignment::Start,
                };
                let mut font = if numeric {
                    theme::mono_font()
                } else {
                    theme::ui_font()
                };
                if style["bold"] == true {
                    font.weight = iced::font::Weight::Bold;
                }
                if style["italic"] == true {
                    font.style = iced::font::Style::Italic;
                }
                let t = text(value)
                    .size(13)
                    .shaping(text::Shaping::Advanced)
                    .color(fg)
                    .font(font);
                let fg_container = container(t)
                    .align_x(h)
                    .center_y(Length::Fill)
                    .width(Length::Fill)
                    .clip(true);
                let cell = button(fg_container)
                    .width(W)
                    .height(H)
                    .padding([0, 8])
                    .on_press(Msg::Select((r, c)))
                    .style(move |_, state| {
                        let bg = if active || selected {
                            p.brand_soft
                        } else if state == button::Status::Hovered {
                            p.bg_hover
                        } else if let Some(fill) = fill {
                            fill
                        } else if r % 2 == 0 {
                            p.bg_panel
                        } else {
                            p.bg_card
                        };
                        button::Style {
                            background: Some(bg.into()),
                            text_color: fg,
                            border: Border {
                                color: if active { p.brand } else { p.border },
                                width: if active { 2. } else { 1. },
                                radius: 0.into(),
                            },
                            ..Default::default()
                        }
                    });
                line = line.push(cell);
            }
            body = body.push(line);
        }
        let hidden = Scrollbar::new().width(0).scroller_width(0).margin(0);
        let top = row![
            grid_label("#".into(), GUTTER, H, false, p),
            scrollable(heads)
                .id(HEAD)
                .direction(Direction::Horizontal(hidden))
                .width(Length::Fill)
                .height(H)
        ];
        let below = row![
            scrollable(nums)
                .id(GUT)
                .direction(Direction::Vertical(hidden))
                .width(GUTTER)
                .height(Length::Fill),
            scrollable(body)
                .id(GRID)
                .direction(Direction::Both {
                    vertical: Scrollbar::new().width(7).scroller_width(5),
                    horizontal: Scrollbar::new().width(7).scroller_width(5)
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .on_scroll(|v| Msg::Scroll(v.absolute_offset(), v.bounds().size()))
        ]
        .height(Length::Fill);
        column![top, below].height(Length::Fill).into()
    }
    fn view_ui(&self) -> Element<'_, Msg> {
        let p = self.tone.palette();
        let mut file = short(&self.name(), 29);
        if self.dirty() || self.has_draft() {
            file.push_str(" •");
        }
        let top = row![
            text("XLSX")
                .size(12)
                .color(p.brand)
                .font(theme::bold_font()),
            text(file)
                .size(20)
                .shaping(text::Shaping::Advanced)
                .font(theme::bold_font()),
            Space::new().width(Length::Fill),
            small_input("查找值或公式", &self.query, Msg::SearchInput, p)
                .on_submit(Msg::Search)
                .width(166),
            tool("查找", Msg::Search, p),
            tool(self.tone.label(), Msg::Tone, p),
            button(text("同步给 AI").size(13).shaping(text::Shaping::Advanced))
                .on_press_maybe(self.backend.kernel.as_ref().map(|_| Msg::Sync))
                .padding([8, 13])
                .style(theme::primary_button(p))
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let picking = pick_list(self.files.as_slice(), None::<String>, Msg::Pick)
            .placeholder("工作区文件")
            .text_shaping(text::Shaping::Advanced)
            .style(move |iced_theme, status| {
                let mut style = iced::widget::pick_list::default(iced_theme, status);
                if p.is_dark {
                    style.background = p.bg_card.into();
                    style.placeholder_color = p.ink_2;
                    style.text_color = p.ink_1;
                    style.handle_color = p.ink_2;
                }
                style
            })
            .text_size(13)
            .width(150);
        let files = row![
            tool("新建", Msg::NewBook, p),
            picking,
            small_input("工作区内的 .xlsx 路径", &self.input, Msg::FileInput, p)
                .on_submit(Msg::Load)
                .width(Length::Fill),
            tool("打开", Msg::Load, p),
            tool("保存", Msg::Save(false), p),
            small_input("另存为路径", &self.output, Msg::Out, p)
                .on_submit(Msg::Save(true))
                .width(168),
            tool("另存为", Msg::Save(true), p)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let formula = row![
            small_input("A1:B5", &self.coord_input, Msg::Address, p)
                .on_submit(Msg::Focus)
                .width(113),
            tool("定位", Msg::Focus, p),
            tool(
                if self.extend {
                    "扩展选区 ✓"
                } else {
                    "扩展选区"
                },
                Msg::Extend,
                p
            ),
            text("ƒx").font(theme::semibold_font()).color(p.brand),
            small_input("输入公式或值", &self.formula, Msg::Formula, p)
                .id(FORMULA)
                .on_submit(Msg::Commit)
                .width(Length::Fill),
            hint("✓", "确认编辑", Msg::Commit, p),
            hint("×", "取消编辑", Msg::Cancel, p)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let style = &self.sheet()["cells"][address(self.cursor)]["style"];
        let toggle = |key: &str| Msg::Format(json!({key: !style[key].as_bool().unwrap_or(false)}));
        let number_formats = ["常规", "数值", "百分比", "货币（$）"];
        let number_format = match style["numberFormat"].as_str() {
            None => Some("常规"),
            Some("#,##0.00") => Some("数值"),
            Some("0.00%") => Some("百分比"),
            Some("$#,##0.00") => Some("货币（$）"),
            _ => None,
        };
        let format = row![
            hint("↶", "撤销", Msg::Undo, p),
            hint("↷", "重做", Msg::Redo, p),
            hint("复制", "复制选区中的值（制表符分隔）", Msg::Copy, p),
            hint("粘贴", "粘贴剪贴板中的单元格", Msg::Paste, p),
            hint("清除", "清除选区内容，保留格式", Msg::Clear, p),
            theme::divider_v(p),
            hint(
                if style["bold"] == true { "B ✓" } else { "B" },
                "加粗",
                toggle("bold"),
                p
            ),
            hint(
                if style["italic"] == true {
                    "I ✓"
                } else {
                    "I"
                },
                "斜体",
                toggle("italic"),
                p
            ),
            pick_list(number_formats, number_format, |format| {
                let code = match format {
                    "数值" => Some("#,##0.00"),
                    "百分比" => Some("0.00%"),
                    "货币（$）" => Some("$#,##0.00"),
                    _ => None,
                };
                Msg::Format(json!({"numberFormat":code}))
            })
            .placeholder("数字格式")
            .text_shaping(text::Shaping::Advanced)
            .text_size(13)
            .width(112),
            hint(
                "填充",
                "添加或移除黄色填充",
                Msg::Format(json!({"fill":
                    if style["fill"] == "#FFF2B2" { None } else { Some("#FFF2B2") }
                })),
                p
            ),
            Space::new().width(Length::Fill),
            hint(
                "升序",
                "按选区首列升序排序，请勿选中表头",
                Msg::Sort(true),
                p
            ),
            hint(
                "降序",
                "按选区首列降序排序，请勿选中表头",
                Msg::Sort(false),
                p
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let (r, c) = self.origin;
        let ops = row![
            text(format!(
                "行 {}–{} · 列 {}–{}",
                r + 1,
                r + PAGE_R,
                col_name(c),
                col_name(c + PAGE_C - 1)
            ))
            .size(12)
            .shaping(text::Shaping::Advanced)
            .color(p.ink_2),
            hint("↑", "向上翻页", Msg::Page(-1, 0), p),
            hint("↓", "向下翻页", Msg::Page(1, 0), p),
            hint("←", "向左翻页", Msg::Page(0, -1), p),
            hint("→", "向右翻页", Msg::Page(0, 1), p),
            Space::new().width(Length::Fill),
            tool("插入行", Msg::RowCol("insert_rows"), p),
            tool("删除行", Msg::RowCol("delete_rows"), p),
            tool("插入列", Msg::RowCol("insert_columns"), p),
            tool("删除列", Msg::RowCol("delete_columns"), p)
        ]
        .spacing(5)
        .align_y(Alignment::Center);
        let mut tabs = row![].spacing(4);
        for (i, sheet) in self.book["sheets"].as_array().unwrap().iter().enumerate() {
            let sel = i == self.sheet;
            tabs = tabs.push(
                button(
                    text(short(sheet["name"].as_str().unwrap_or("Sheet"), 22))
                        .size(13)
                        .shaping(text::Shaping::Advanced),
                )
                .on_press(Msg::Sheet(i))
                .padding([7, 10])
                .style(theme::pill_button(
                    if sel { p.brand_soft } else { p.bg_subtle },
                    p.bg_hover,
                    p.ink_1,
                    4.,
                )),
            );
        }
        let (a, b) = bounds(self.anchor, self.cursor);
        let (n, sum) = self.summary;
        let sheetbar = row![
            scrollable(tabs)
                .direction(Direction::Horizontal(Scrollbar::new().width(3)))
                .width(Length::Fill)
                .height(39),
            small_input("工作表名称", &self.sheet_name, Msg::SheetName, p)
                .on_submit(Msg::NewSheet)
                .width(125),
            tool("新建工作表", Msg::NewSheet, p),
            tool("重命名", Msg::RenameSheet, p),
            hint(
                "删除工作表",
                "删除当前工作表（可撤销）",
                Msg::DeleteSheet,
                p
            )
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        let stat = if n > 0 {
            format!(
                "{} 行 × {} 列 · 求和 {sum:.2} · 平均值 {:.2}",
                b.0 - a.0 + 1,
                b.1 - a.1 + 1,
                sum / n as f64
            )
        } else {
            format!("{} 行 × {} 列 · 无数值", b.0 - a.0 + 1, b.1 - a.1 + 1)
        };
        let close_bar: Element<'_, Msg> = if self.close_pending.is_some() {
            row![
                text("有未保存的修改")
                    .size(13)
                    .shaping(text::Shaping::Advanced)
                    .color(p.ink_1),
                Space::new().width(Length::Fill),
                tool("继续编辑", Msg::CancelClose, p),
                tool("放弃修改并关闭", Msg::DiscardAndClose, p),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else {
            Space::new().height(0).into()
        };
        let footer = row![
            container(
                text(short(&self.status, 110))
                    .size(12)
                    .shaping(text::Shaping::Advanced)
                    .color(p.ink_2)
            )
            .clip(true)
            .width(Length::Fill),
            text(stat)
                .size(12)
                .shaping(text::Shaping::Advanced)
                .color(p.ink_1)
        ]
        .spacing(12);
        container(
            column![
                container(column![top, files, format, formula, ops].spacing(8)).padding([12, 16]),
                theme::divider_h(p),
                self.grid(p),
                theme::divider_h(p),
                container(column![sheetbar, footer, close_bar].spacing(3)).padding([7, 16])
            ]
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| theme::flat_surface(p.bg_canvas, 0.))
        .into()
    }
}
fn unfocus_inputs() -> Task<Msg> {
    use iced::advanced::widget::{operate, operation::focusable};
    operate(focusable::unfocus())
}

fn key_message(e: iced::Event, status: event::Status) -> Option<Msg> {
    use keyboard::{Key, key::Named};
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modifiers,
        text,
        ..
    }) = e
    else {
        return None;
    };
    let ignored = status == event::Status::Ignored;
    if modifiers.command() {
        let Key::Character(ch) = key else {
            return None;
        };
        return match ch.to_ascii_lowercase().as_str() {
            "s" => Some(Msg::Save(modifiers.shift())),
            "c" if ignored => Some(Msg::Copy),
            "v" if ignored => Some(Msg::Paste),
            "z" if ignored && modifiers.shift() => Some(Msg::Redo),
            "z" if ignored => Some(Msg::Undo),
            "y" if ignored => Some(Msg::Redo),
            _ => None,
        };
    }
    if matches!(key, Key::Named(Named::Escape)) {
        return Some(Msg::Cancel);
    }
    if !ignored || modifiers.control() || modifiers.alt() || modifiers.logo() {
        return None;
    }
    let shift = modifiers.shift();
    match key {
        Key::Named(Named::F2) => Some(Msg::EditCell(None)),
        Key::Named(Named::Delete | Named::Backspace) => Some(Msg::Clear),
        Key::Named(Named::ArrowUp) => Some(Msg::Move(-1, 0, shift)),
        Key::Named(Named::ArrowDown) => Some(Msg::Move(1, 0, shift)),
        Key::Named(Named::ArrowLeft) => Some(Msg::Move(0, -1, shift)),
        Key::Named(Named::ArrowRight) => Some(Msg::Move(0, 1, shift)),
        Key::Named(Named::Enter) => Some(Msg::Move(if shift { -1 } else { 1 }, 0, false)),
        Key::Named(Named::Tab) => Some(Msg::Move(0, if shift { -1 } else { 1 }, false)),
        _ => text
            .filter(|s| s.chars().all(|c| !c.is_control()))
            .filter(|s| !s.is_empty())
            .map(|s| Msg::EditCell(Some(s.to_string()))),
    }
}

fn grid_color(value: &Value) -> Option<iced::Color> {
    let hex = value.as_str()?.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some(iced::Color::from_rgb8(
        (n >> 16) as u8,
        (n >> 8) as u8,
        n as u8,
    ))
}

fn background_ink(bg: iced::Color) -> iced::Color {
    let luminance = bg.r * 0.2126 + bg.g * 0.7152 + bg.b * 0.0722;
    if luminance > 0.51 {
        iced::Color::BLACK
    } else {
        iced::Color::WHITE
    }
}

fn short(s: &str, limit: usize) -> String {
    if s.chars().count() > limit {
        let mut s = s.chars().take(limit - 1).collect::<String>();
        s.push('…');
        s
    } else {
        s.to_owned()
    }
}
fn grid_label<'a>(s: String, w: f32, h: f32, active: bool, p: Palette) -> Element<'a, Msg> {
    container(text(s).size(12).font(theme::semibold_font()).color(p.ink_2))
        .center_x(w)
        .center_y(h)
        .style(move |_| {
            theme::bordered_card(
                if active { p.brand_soft } else { p.bg_subtle },
                p.border,
                0.,
            )
        })
        .into()
}
impl HeadlessStudioApp for Excel {
    type Message = Msg;
    fn studio_name() -> &'static str {
        "excel-iced"
    }
    fn presets() -> &'static [&'static str] {
        &["light", "dark", "forecast"]
    }
    fn boot_headless(args: &StudioLaunchArgs) -> (Self, Task<Msg>) {
        Self::start(args)
    }
    fn apply_preset(&mut self, p: &str) -> Task<Msg> {
        match p {
            "light" => self.tone = StudioTone::PureWhite,
            "dark" => self.tone = StudioTone::Dark,
            "forecast" => {
                self.reset(demo(), None, None);
                self.status = "收入规划示例".into();
                return self.locate(1, (0, 0), (0, 0));
            }
            _ => {}
        }
        Task::none()
    }
    fn set_tone(&mut self, tone: StudioTone) {
        self.tone = tone;
    }
    fn tone(&self) -> StudioTone {
        self.tone
    }
    fn update(&mut self, msg: Msg) -> Task<Msg> {
        self.update_ui(msg)
    }
    fn view(&self) -> Element<'_, Msg> {
        self.view_ui()
    }
    fn info_json(&self) -> Value {
        json!({"studio":Self::studio_name(),"theme":self.tone.as_str(),"file":self.name(),"sheet":self.sheet_title(),"range":self.range_name(),"active":address(self.cursor),"status":self.status})
    }
}
fn main() -> iced::Result {
    let args =
        parse_launch_args("excel", &std::env::args().collect::<Vec<_>>()).unwrap_or_else(|e| {
            eprintln!("{e:#}");
            std::process::exit(2)
        });
    if args.is_headless_mode() {
        if let Err(e) = run_headless_cli::<Excel>(&args) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let size = args.size;
    iced::application(
        move || Excel::start(&args),
        Excel::update_ui,
        Excel::view_ui,
    )
    .title("Excel 工作台 · QuickAgent")
    .theme(|s: &Excel| s.tone.iced_theme())
    .default_font(theme::ui_font())
    .window_size(size)
    .window(iced::window::Settings {
        size,
        min_size: Some(iced::Size::new(940., 550.)),
        exit_on_close_request: false,
        ..Default::default()
    })
    .subscription(|s: &Excel| {
        let keys = iced::Subscription::batch([
            event::listen_with(|e, status, _| key_message(e, status)),
            iced::window::close_requests().map(Msg::CloseRequested),
        ]);
        if s.backend.kernel.is_some() {
            iced::Subscription::batch([
                keys,
                iced::time::every(std::time::Duration::from_millis(800))
                    .map(|_| Msg::PollStudioActions),
            ])
        } else {
            keys
        }
    })
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_validation_reports_chinese_feedback() {
        let args = parse_launch_args("excel", &["excel-iced".into(), "--headless".into()]).unwrap();
        let (mut app, _) = Excel::start(&args);
        let _ = app.update_ui(Msg::NewSheet);
        assert_eq!(app.status, "请输入工作表名称");
        let _ = app.update_ui(Msg::SheetName("含/斜线".into()));
        let _ = app.update_ui(Msg::RenameSheet);
        assert!(app.status.starts_with("工作表名称无效"));
        let _ = app.update_ui(Msg::SheetName(app.sheet_title().to_owned()));
        let _ = app.update_ui(Msg::NewSheet);
        assert_eq!(app.status, "已有同名工作表");
        let _ = app.update_ui(Msg::DeleteSheet);
        assert_eq!(app.status, "不能删除最后一张工作表");
        assert!(!app.dirty());
    }

    #[test]
    fn saved_revision_follows_undo_redo_and_branches() {
        let args = parse_launch_args("excel", &["excel-iced".into(), "--headless".into()]).unwrap();
        let (mut app, _) = Excel::start(&args);
        let book = worksheet::edit(app.book.clone(), 0, Edit::Paste((0, 0), "42".into())).unwrap();
        let _ = app.update_ui(Msg::Mutated(Ok(book), None));
        assert!(app.dirty());
        app.saved_revision = app.revision;
        let _ = app.update_ui(Msg::Undo);
        assert!(app.dirty());
        assert_eq!(app.raw(), "");
        let _ = app.update_ui(Msg::Redo);
        assert!(!app.dirty());
        assert_eq!(app.raw(), "42");
        let _ = app.update_ui(Msg::Undo);
        let book = worksheet::edit(app.book.clone(), 0, Edit::Paste((0, 0), "7".into())).unwrap();
        let _ = app.update_ui(Msg::Mutated(Ok(book), None));
        assert!(app.redo.is_empty());
        assert!(app.dirty());
    }
}
