#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod model;
use iced::widget::scrollable::{AbsoluteOffset, Direction, Scrollbar};
use iced::widget::{
    Space, button, column, container, pick_list, row, scrollable, text, text_input, tooltip,
};
use iced::{Alignment, Border, Element, Length, Task, event, keyboard};
use model::*;
use quickagent_iced_sdk::{
    cli::{StudioLaunchArgs, parse_launch_args},
    headless::{HeadlessStudioApp, run_headless_cli},
    theme::{self, Palette, StudioTone},
};
use serde_json::{Value, json};
use std::path::PathBuf;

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
    Loaded(Result<(PathBuf, Value), String>),
    SearchInput(String),
    Search,
    Address(String),
    Focus,
    Select(Cell),
    Extend,
    Sheet(usize),
    Formula(String),
    Commit,
    Cancel,
    Mutated(Result<Value, String>, Option<String>),
    Page(i32, i32),
    Scroll(AbsoluteOffset),
    RowCol(&'static str),
    SheetName(String),
    NewSheet,
    RenameSheet,
    Out(String),
    Export,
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
    path: Option<PathBuf>,
    sheet: usize,
    anchor: Cell,
    cursor: Cell,
    origin: Cell,
    extend: bool,
    coord_input: String,
    formula: String,
    query: String,
    sheet_name: String,
    status: String,
    busy: bool,
    dirty: bool,
    summary: (usize, f64),
    last_action_seq: u64,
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
    button(text(label).size(13))
        .padding([7, 11])
        .style(theme::pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 5.))
        .on_press(msg)
}
fn hint<'a>(label: &'a str, desc: &'a str, msg: Msg, p: Palette) -> Element<'a, Msg> {
    tooltip(
        tool(label, msg, p),
        container(text(desc).size(12))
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
            output: "Workbook-export.xlsx".into(),
            book: demo(),
            path: None,
            sheet: 0,
            anchor: (3, 3),
            cursor: (7, 7),
            origin: (0, 0),
            extend: false,
            coord_input: String::new(),
            formula: String::new(),
            query: String::new(),
            sheet_name: String::new(),
            status: "Offline demo · Revenue planning".into(),
            busy: false,
            dirty: false,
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
            tasks.push(app.load());
        }
        (app, Task::batch(tasks))
    }
    fn sheet(&self) -> &Value {
        &self.book["sheets"][self.sheet]
    }
    fn sheet_title(&self) -> &str {
        self.sheet()["name"].as_str().unwrap_or("Sheet")
    }
    fn name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Revenue Planning.xlsx".into())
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
        self.origin = (
            (cursor.0 / PAGE_R * PAGE_R).min(ROWS - PAGE_R),
            (cursor.1 / PAGE_C * PAGE_C).min(COLS - PAGE_C),
        );
        self.refresh();
        let x = (cursor.1 - self.origin.1) as f32 * W;
        let y = (cursor.0 - self.origin.0) as f32 * H;
        Task::batch([
            iced::widget::operation::scroll_to(GRID, AbsoluteOffset { x, y }),
            iced::widget::operation::scroll_to(HEAD, AbsoluteOffset { x, y: 0. }),
            iced::widget::operation::scroll_to(GUT, AbsoluteOffset { x: 0., y }),
        ])
    }
    fn load(&mut self) -> Task<Msg> {
        if self.busy {
            return Task::none();
        }
        if self.dirty {
            self.status = "Export the current workbook before switching files".into();
            return Task::none();
        }
        if self.backend.kernel.is_none() {
            self.status = "QuickAgent backend required to open XLSX; showing demo".into();
            return Task::none();
        }
        self.busy = true;
        self.status = "Opening workbook…".into();
        let (root, input, api) = (self.root.clone(), self.input.clone(), self.backend.clone());
        work(
            move || {
                let p = workspace_file(&root, &input, true)?;
                let b = api.parse(&p)?;
                Ok((p, b))
            },
            Msg::Loaded,
        )
    }
    fn mutate(&mut self, book: Value, op: Option<Value>, sheet: Option<String>) -> Task<Msg> {
        if self.busy {
            return Task::none();
        }
        self.busy = true;
        self.status = "Recalculating workbook…".into();
        let api = self.backend.clone();
        work(
            move || api.mutate(book, op),
            move |r| Msg::Mutated(r, sheet),
        )
    }
    fn update_ui(&mut self, msg: Msg) -> Task<Msg> {
        if self.busy
            && matches!(
                msg,
                Msg::Select(_)
                    | Msg::Sheet(_)
                    | Msg::Focus
                    | Msg::Search
                    | Msg::Page(_, _)
                    | Msg::Formula(_)
                    | Msg::Commit
                    | Msg::Cancel
            )
        {
            return Task::none();
        }
        match msg {
            Msg::Paths(p) => self.files = p,
            Msg::FileInput(s) => self.input = s,
            Msg::Pick(s) => {
                self.input = s;
                return self.load();
            }
            Msg::Load => return self.load(),
            Msg::Loaded(r) => {
                self.busy = false;
                match r {
                    Ok((p, b)) => {
                        self.book = b;
                        self.output = format!(
                            "{}-edited.xlsx",
                            p.file_stem().unwrap_or_default().to_string_lossy()
                        );
                        self.path = Some(p);
                        self.status = "Workbook opened".into();
                        return self.locate(0, (0, 0), (0, 0));
                    }
                    Err(e) => self.status = e,
                }
            }
            Msg::SearchInput(s) => self.query = s,
            Msg::Search => {
                if let Some((sheet, c)) = find(&self.book, &self.query, (self.sheet, self.cursor)) {
                    self.status = format!("Found “{}” · {}", self.query, address(c));
                    return self.locate(sheet, c, c);
                } else {
                    self.status = "No matching value or formula".into();
                }
            }
            Msg::Address(s) => self.coord_input = s,
            Msg::Focus => {
                if let Some((a, b)) = range(&self.coord_input) {
                    return self.locate(self.sheet, b, a);
                } else {
                    self.status = "Enter an A1 reference or range".into();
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
            Msg::Cancel => self.formula = self.raw(),
            Msg::Commit => {
                if self.formula == self.raw() {
                    return Task::none();
                }
                if self.backend.kernel.is_none() {
                    self.status = "Offline demo is read-only; connect QuickAgent to edit".into();
                    return Task::none();
                }
                let mut b = self.book.clone();
                let key = address(self.cursor);
                let cells = b["sheets"][self.sheet]["cells"]
                    .as_object_mut()
                    .expect("validated cells");
                match edited_cell(cells.get(&key).cloned().unwrap_or_default(), &self.formula) {
                    Ok(updated) => {
                        cells.insert(key, updated);
                    }
                    Err(error) => {
                        self.status = error.to_string();
                        return Task::none();
                    }
                }
                return self.mutate(b, None, None);
            }
            Msg::RowCol(action) => {
                let index = if action.ends_with("rows") {
                    self.cursor.0 + 1
                } else {
                    self.cursor.1 + 1
                };
                return self.mutate(self.book.clone(),Some(json!({"op":"dimensions","sheet":self.sheet_title(),"change":{"action":action,"at":index,"count":1}})),None);
            }
            Msg::SheetName(s) => self.sheet_name = s,
            Msg::NewSheet | Msg::RenameSheet => {
                let name = self.sheet_name.trim();
                if name.is_empty() {
                    self.status = "Enter a sheet name".into();
                    return Task::none();
                }
                let change = if matches!(msg, Msg::NewSheet) {
                    json!({"action":"new","name":name})
                } else {
                    json!({"action":"rename","sheet":self.sheet_title(),"name":name})
                };
                return self.mutate(
                    self.book.clone(),
                    Some(json!({"op":"sheets","change":change})),
                    Some(name.to_owned()),
                );
            }
            Msg::Mutated(r, sheet) => {
                self.busy = false;
                match r {
                    Ok(book) => {
                        self.book = book;
                        self.dirty = true;
                        self.status = "Changes applied · export to XLSX".into();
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
                    }
                    Err(e) => self.status = e,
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
                return Task::batch([
                    iced::widget::operation::scroll_to(GRID, o),
                    iced::widget::operation::scroll_to(HEAD, o),
                    iced::widget::operation::scroll_to(GUT, o),
                ]);
            }
            Msg::Scroll(o) => {
                return Task::batch([
                    iced::widget::operation::scroll_to(HEAD, AbsoluteOffset { x: o.x, y: 0. }),
                    iced::widget::operation::scroll_to(GUT, AbsoluteOffset { x: 0., y: o.y }),
                ]);
            }
            Msg::Out(s) => self.output = s,
            Msg::Export => {
                if self.busy {
                    return Task::none();
                }
                let (api, book, root, path) = (
                    self.backend.clone(),
                    self.book.clone(),
                    self.root.clone(),
                    self.output.clone(),
                );
                self.busy = true;
                self.status = "Exporting…".into();
                return work(
                    move || api.export(book, &root, &path),
                    |r| Msg::Action(r.map(|p| format!("Exported {p}"))),
                );
            }
            Msg::Tone => self.tone = self.tone.next(),
            Msg::Sync => {
                if self.busy {
                    return Task::none();
                }
                let (api, file, sheet, selection) = (
                    self.backend.clone(),
                    self.path
                        .as_ref()
                        .map(|p| {
                            quickagent_iced_sdk::client::normalize_posix_path(&p.to_string_lossy())
                        })
                        .unwrap_or_else(|| self.name()),
                    self.sheet_title().to_owned(),
                    self.range_name(),
                );
                self.busy = true;
                self.status = "Syncing selection…".into();
                return work(
                    move || {
                        api.sync(
                            "Excel",
                            &format!("{sheet}!{selection}"),
                            &format!("Workbook: {file}\nSheet: {sheet}\nSelection: {selection}"),
                        )?;
                        Ok("Selection synced to AI".to_owned())
                    },
                    Msg::Action,
                );
            }
            Msg::Action(r) => {
                self.busy = false;
                match r {
                    Ok(s) => {
                        if s.starts_with("Exported ") {
                            self.dirty = false;
                        }
                        self.status = s
                    }
                    Err(e) => self.status = e,
                }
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
        if action != "focus_view" {
            return Task::none();
        }
        if let Some(path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) {
            let norm = quickagent_iced_sdk::client::normalize_posix_path(path);
            let cur = self
                .path
                .as_ref()
                .map(|p| quickagent_iced_sdk::client::normalize_posix_path(&p.to_string_lossy()))
                .unwrap_or_default();
            if cur != norm && !self.dirty && self.backend.kernel.is_some() {
                self.input = norm;
                return self.load();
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
            self.status = format!("AI focused {}", raw_range.trim());
            return self.locate(target_sheet, a, b);
        }
        if let Some(val) = params["find_value"].as_str().filter(|s| !s.trim().is_empty())
            && let Some((found_sheet, found_cell)) = find(&self.book, val, (target_sheet, (0, 0)))
        {
            self.status = format!("AI found `{val}` at {}", address(found_cell));
            return self.locate(found_sheet, found_cell, found_cell);
        }
        let col_idx = params["column"].as_str().and_then(|c| {
            let trimmed = c.trim();
            if let Some(cell) = coord(&format!("{trimmed}1")) {
                return Some(cell.1);
            }
            if let Ok(n) = trimmed.parse::<usize>()
                && n >= 1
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
            .map(|n| n as usize);
        match (row_idx, col_idx) {
            (Some(r), Some(c)) => {
                self.status = format!("AI focused {}", address((r, c)));
                self.locate(target_sheet, (r, c), (r, c))
            }
            (None, Some(c)) => {
                self.status = format!("AI focused column {}", col_name(c));
                self.locate(target_sheet, (0, c), (23, c))
            }
            (Some(r), None) => {
                self.status = format!("AI focused row {}", r + 1);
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
                let is_header = r == 0 && !raw.is_empty();
                let fg = if formula {
                    if p.is_dark {
                        iced::Color::from_rgb8(161, 241, 206)
                    } else {
                        p.brand_deep
                    }
                } else {
                    p.ink_1
                };
                let h = if numeric {
                    Alignment::End
                } else {
                    Alignment::Start
                };
                let t = text(value).size(13).color(fg).font(if is_header {
                    theme::semibold_font()
                } else if numeric {
                    theme::mono_font()
                } else {
                    theme::ui_font()
                });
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
                        } else if is_header {
                            p.bg_subtle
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
                .on_scroll(|v| Msg::Scroll(v.absolute_offset()))
        ]
        .height(Length::Fill);
        column![top, below].height(Length::Fill).into()
    }
    fn view_ui(&self) -> Element<'_, Msg> {
        let p = self.tone.palette();
        let file = short(&self.name(), 29);
        let top = row![
            text("XLSX")
                .size(12)
                .color(p.brand)
                .font(theme::bold_font()),
            text(file).size(20).font(theme::bold_font()),
            Space::new().width(Length::Fill),
            small_input("Find value or formula", &self.query, Msg::SearchInput, p)
                .on_submit(Msg::Search)
                .width(166),
            tool("Find", Msg::Search, p),
            tool(self.tone.label(), Msg::Tone, p),
            button(text("Sync AI").size(13))
                .on_press(Msg::Sync)
                .padding([8, 13])
                .style(theme::primary_button(p))
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let picking = pick_list(self.files.as_slice(), None::<String>, Msg::Pick)
            .placeholder("Workspace files")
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
            picking,
            small_input("Workspace-relative .xlsx", &self.input, Msg::FileInput, p)
                .on_submit(Msg::Load)
                .width(Length::Fill),
            tool("Open", Msg::Load, p),
            small_input("Export path", &self.output, Msg::Out, p)
                .on_submit(Msg::Export)
                .width(200),
            tool("Export XLSX", Msg::Export, p)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let formula = row![
            small_input("A1:B5", &self.coord_input, Msg::Address, p)
                .on_submit(Msg::Focus)
                .width(113),
            tool("Go", Msg::Focus, p),
            tool(
                if self.extend { "Range ✓" } else { "Range" },
                Msg::Extend,
                p
            ),
            text("ƒx").font(theme::semibold_font()).color(p.brand),
            small_input("Formula or value", &self.formula, Msg::Formula, p)
                .on_submit(Msg::Commit)
                .width(Length::Fill),
            hint("✓", "Apply formula", Msg::Commit, p),
            hint("×", "Cancel formula edit", Msg::Cancel, p)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let (r, c) = self.origin;
        let ops = row![
            text(format!(
                "Rows {}–{}   ·   Columns {}–{}",
                r + 1,
                r + PAGE_R,
                col_name(c),
                col_name(c + PAGE_C - 1)
            ))
            .size(12)
            .color(p.ink_2),
            hint("↑", "Previous row page", Msg::Page(-1, 0), p),
            hint("↓", "Next row page", Msg::Page(1, 0), p),
            hint("←", "Previous column page", Msg::Page(0, -1), p),
            hint("→", "Next column page", Msg::Page(0, 1), p),
            Space::new().width(Length::Fill),
            tool("+ Row", Msg::RowCol("insert_rows"), p),
            tool("− Row", Msg::RowCol("delete_rows"), p),
            tool("+ Column", Msg::RowCol("insert_columns"), p),
            tool("− Column", Msg::RowCol("delete_columns"), p)
        ]
        .spacing(5)
        .align_y(Alignment::Center);
        let mut tabs = row![].spacing(4);
        for (i, sheet) in self.book["sheets"].as_array().unwrap().iter().enumerate() {
            let sel = i == self.sheet;
            tabs = tabs.push(
                button(text(short(sheet["name"].as_str().unwrap_or("Sheet"), 22)).size(13))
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
            small_input("Sheet name", &self.sheet_name, Msg::SheetName, p)
                .on_submit(Msg::NewSheet)
                .width(125),
            tool("+ Sheet", Msg::NewSheet, p),
            tool("Rename", Msg::RenameSheet, p)
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        let stat = if n > 0 {
            format!(
                "{} × {}  ·  Sum {sum:.2}  ·  Average {:.2}",
                b.0 - a.0 + 1,
                b.1 - a.1 + 1,
                sum / n as f64
            )
        } else {
            format!(
                "{} × {}  ·  No numeric values",
                b.0 - a.0 + 1,
                b.1 - a.1 + 1
            )
        };
        let footer = row![
            container(text(short(&self.status, 110)).size(12).color(p.ink_2))
                .clip(true)
                .width(Length::Fill),
            text(stat).size(12).color(p.ink_1)
        ]
        .spacing(12);
        container(
            column![
                container(column![top, files, formula, ops].spacing(8)).padding([12, 16]),
                theme::divider_h(p),
                self.grid(p),
                theme::divider_h(p),
                container(column![sheetbar, footer].spacing(3)).padding([7, 16])
            ]
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| theme::flat_surface(p.bg_canvas, 0.))
        .into()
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
            "forecast" => return self.locate(1, (0, 0), (0, 0)),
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
    .title("Excel Studio · QuickAgent")
    .theme(|s: &Excel| s.tone.iced_theme())
    .default_font(theme::ui_font())
    .window_size(size)
    .window(iced::window::Settings {
        size,
        min_size: Some(iced::Size::new(940., 550.)),
        ..Default::default()
    })
    .subscription(|s: &Excel| {
        let keys = event::listen_with(|e, _, _| match e {
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => Some(Msg::Cancel),
            _ => None,
        });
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
