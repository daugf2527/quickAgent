#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod backend;
mod demo;
mod model;
mod ui;

use backend::{Kernel, Workspace};
use iced::widget::text_editor;
use iced::{Element, Size, Subscription, Task};
use model::{ActionBatch, Document, FocusParams, Selection, StudioAction};
use quickagent_iced_sdk::{
    cli::{StudioLaunchArgs, parse_launch_args},
    headless::{HeadlessStudioApp, run_headless_cli},
    theme::{self, StudioTone},
};
use serde_json::{Value, json};
use std::{collections::VecDeque, time::Duration};

type Job<T> = Result<T, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Outline,
    Files,
}

#[derive(Debug, Clone)]
enum Msg {
    Files(Vec<String>),
    Load(String),
    Loaded(
        Job<Document>,
        Option<FocusParams>,
        Option<Selection>,
        Option<String>,
    ),
    Tab(Tab),
    Filter(String),
    Select(Selection, bool),
    Edit(text_editor::Action),
    Discard,
    Save,
    NewPanel,
    NewName(String),
    Create,
    Insert(bool),
    AskDelete,
    CancelDelete,
    Delete,
    Mutation(Job<()>, String, Option<Selection>, String),
    FindPanel,
    Query(String),
    Replacement(String),
    Find,
    Preview,
    Previewed(Job<u64>),
    Replace,
    Zoom(i16),
    Theme,
    Resize(Size),
    Sync,
    Synced(Job<()>),
    Poll,
    Polled(Option<ActionBatch>),
    Continue,
}

struct Word {
    workspace: Option<Workspace>,
    kernel: Option<Kernel>,
    headless: bool,
    doc: Document,
    files: Vec<String>,
    filter: String,
    tab: Tab,
    tone: StudioTone,
    zoom: i16,
    width: f32,
    selection: Option<Selection>,
    editor: text_editor::Content,
    baseline: String,
    find_open: bool,
    query: String,
    replacement: String,
    preview: Option<u64>,
    new_open: bool,
    new_name: String,
    delete_confirm: bool,
    status: String,
    busy: bool,
    stale: bool,
    polling: bool,
    last_seq: u64,
    actions: VecDeque<StudioAction>,
}

fn work<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
    map: impl FnOnce(Job<T>) -> Msg + Send + 'static,
) -> Task<Msg> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(f)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("{e:#}"))
        },
        map,
    )
}

impl Word {
    fn new(args: &StudioLaunchArgs) -> (Self, Task<Msg>) {
        let (workspace, error) = match Workspace::new(args) {
            Ok(ws) => (ws, None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let mut app = Self {
            kernel: Kernel::new(args, workspace.as_ref()),
            workspace,
            headless: args.is_headless_mode(),
            doc: demo::document(),
            files: Vec::new(),
            filter: String::new(),
            tab: Tab::Outline,
            tone: args.theme,
            zoom: 100,
            width: args.size.width,
            selection: None,
            editor: text_editor::Content::new(),
            baseline: String::new(),
            find_open: false,
            query: String::new(),
            replacement: String::new(),
            preview: None,
            new_open: false,
            new_name: String::new(),
            delete_confirm: false,
            status: error.unwrap_or_else(|| "Sample document".to_owned()),
            busy: false,
            stale: false,
            polling: false,
            last_seq: 0,
            actions: VecDeque::new(),
        };
        app.select(Some(Selection::block("p_summary")));
        let scan = match &app.workspace {
            Some(ws) => {
                let ws = ws.clone();
                work(
                    move || Ok(ws.files()),
                    |r| Msg::Files(r.unwrap_or_default()),
                )
            }
            None => Task::none(),
        };
        let load = args
            .file
            .as_ref()
            .map_or_else(Task::none, |file| app.open(file.clone(), None));
        (app, Task::batch([scan, load]))
    }

    fn title(&self) -> &str {
        self.doc
            .path
            .as_deref()
            .map_or(demo::TITLE, |s| s.rsplit('/').next().unwrap_or(s))
    }

    fn dirty(&self) -> bool {
        self.editor.text() != self.baseline
    }

    fn can_write(&self) -> bool {
        self.doc.path.is_some() && !self.busy && !self.stale
    }

    fn selected_text(&self) -> Option<String> {
        let s = self.selection.as_ref()?;
        match s.cell {
            Some((r, c)) => Some(
                self.doc
                    .cell(&s.id, r, c)?
                    .blocks
                    .first()
                    .map_or_else(String::new, |b| b.text()),
            ),
            None => {
                let b = self.doc.block(&s.id)?;
                b.editable().then(|| b.text())
            }
        }
    }

    fn select(&mut self, s: Option<Selection>) {
        self.selection = s.filter(|s| self.doc.accepts(s));
        self.delete_confirm = false;
        self.editor = text_editor::Content::with_text(&self.selected_text().unwrap_or_default());
        self.baseline = self.editor.text();
    }

    fn open(&mut self, raw: String, focus: Option<FocusParams>) -> Task<Msg> {
        let Some(ws) = self.workspace.clone() else {
            return self.notice("No workspace is connected");
        };
        self.busy = true;
        self.status = "Opening document…".to_owned();
        work(
            move || ws.open(&raw),
            move |r| Msg::Loaded(r, focus, None, None),
        )
    }

    fn notice(&mut self, s: impl Into<String>) -> Task<Msg> {
        self.status = s.into();
        Task::none()
    }

    fn apply_studio_action(&mut self, action: &str, params: Value) -> Task<Msg> {
        if action != "focus_view" {
            return Task::none();
        }
        let Ok(focus) = serde_json::from_value::<FocusParams>(params) else {
            return Task::none();
        };
        if let Some(path) = &focus.path {
            if path.trim().is_empty() {
                return self.notice("AI focus did not include a valid document path");
            }
            let Some(ws) = &self.workspace else {
                return self.notice("AI focus needs a workspace");
            };
            let normalized = match ws.path(path, true) {
                Ok(path) => path,
                Err(e) => return self.notice(format!("AI focus: {e:#}")),
            };
            if self.doc.path.as_deref() != Some(&normalized) || self.stale {
                return self.open(normalized, Some(focus));
            }
        }
        self.focus(focus)
    }

    fn focus(&mut self, focus: FocusParams) -> Task<Msg> {
        if let Some(query) = &focus.query {
            self.query = query.clone();
            self.find_open = true;
            self.preview = None;
        }
        let Some(s) = self.doc.locate(&focus) else {
            if focus.block_id.is_some()
                || focus.heading.is_some()
                || focus.table_id.is_some()
                || focus.query.is_some()
            {
                return self.notice("No matching document location");
            }
            return Task::none();
        };
        self.status = "Location selected".to_owned();
        self.select(Some(s.clone()));
        ui::reveal(&s)
    }

    fn next_action(&mut self) -> Task<Msg> {
        if self.busy || self.dirty() {
            return Task::none();
        }
        while let Some(entry) = self.actions.pop_front() {
            if entry.action == "focus_view" {
                let applied = self.apply_studio_action(&entry.action, entry.params);
                return if self.actions.is_empty() {
                    applied
                } else {
                    applied.chain(Task::done(Msg::Continue))
                };
            }
        }
        Task::none()
    }

    fn write(
        &mut self,
        op: &'static str,
        args: Value,
        path: String,
        selection: Option<Selection>,
        status: &str,
    ) -> Task<Msg> {
        let Some(ws) = self.workspace.clone() else {
            return self.notice("No workspace is connected");
        };
        let status = status.to_owned();
        self.busy = true;
        self.status = "Writing to document…".to_owned();
        work(
            move || ws.call(op, args).map(|_| ()),
            move |r| Msg::Mutation(r, path, selection, status),
        )
    }

    fn search_args(&self, dry: bool) -> Value {
        json!({"path":self.doc.path, "query":self.query, "replacement":self.replacement, "dry_run":dry, "case_sensitive":false})
    }

    fn update_ui(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Files(files) => self.files = files,
            Msg::Load(path) if !self.busy => {
                if self.dirty() {
                    return self.notice("Save or discard the draft before opening a document");
                }
                return self.open(path, None);
            }
            Msg::Loaded(loaded, focus, restore, completed) => {
                self.busy = false;
                let task = match loaded {
                    Ok(doc) => {
                        let mut fallback = doc.blocks.first().map(|b| Selection::block(&b.id));
                        if restore.as_ref().is_some_and(|s| doc.accepts(s)) {
                            fallback = restore;
                        }
                        self.doc = doc;
                        self.stale = false;
                        self.preview = None;
                        self.select(fallback);
                        self.status = completed.unwrap_or_else(|| "Document open".to_owned());
                        if let Some(focus) = focus {
                            self.focus(focus)
                        } else if let Some(s) = &self.selection {
                            ui::reveal(s)
                        } else {
                            ui::scroll_top()
                        }
                    }
                    Err(e) => {
                        if completed.is_some() {
                            self.stale = true;
                            self.notice(format!("Written; reload before editing again: {e}"))
                        } else {
                            self.notice(format!("Open failed: {e}"))
                        }
                    }
                };
                return task.chain(Task::done(Msg::Continue));
            }
            Msg::Tab(tab) => self.tab = tab,
            Msg::Filter(s) => self.filter = s,
            Msg::Select(s, jump) if !self.busy => {
                if self.selection.as_ref() != Some(&s) {
                    if self.dirty() {
                        return self.notice("Save or discard the draft before changing selection");
                    }
                    if self.doc.accepts(&s) {
                        self.select(Some(s.clone()));
                    }
                }
                if jump {
                    return ui::reveal(&s);
                }
            }
            Msg::Edit(action) if self.can_write() && self.selected_text().is_some() => {
                self.editor.perform(action);
                self.delete_confirm = false;
            }
            Msg::Discard if !self.busy => {
                self.select(self.selection.clone());
                self.status = "Draft discarded".to_owned();
                return self.next_action();
            }
            Msg::Save if self.can_write() && self.dirty() => {
                let Some(s) = self.selection.clone() else {
                    return Task::none();
                };
                let Some(b) = self.doc.block(&s.id) else {
                    return Task::none();
                };
                let path = self.doc.path.clone().unwrap();
                let text = self.editor.text();
                let (op, args) = if let Some((r, c)) = s.cell {
                    let Some(cell) = self.doc.cell(&s.id, r, c) else {
                        return Task::none();
                    };
                    let mut args = cell
                        .blocks
                        .first()
                        .map_or_else(|| json!({"text":text}), |b| b.replacement(&text));
                    args["path"] = json!(path);
                    args["table_id"] = json!(s.id);
                    args["row"] = json!(r);
                    args["col"] = json!(c);
                    ("update_table_cell", args)
                } else if b.editable() {
                    let mut args = b.replacement(&text);
                    args["path"] = json!(path);
                    args["block_id"] = json!(s.id);
                    ("replace_block", args)
                } else {
                    return Task::none();
                };
                return self.write(op, args, path, Some(s), "Changes saved");
            }
            Msg::NewPanel if !self.busy => self.new_open = !self.new_open,
            Msg::NewName(s) => self.new_name = s,
            Msg::Create if !self.busy => {
                if self.dirty() {
                    return self.notice("Save or discard the draft before creating a document");
                }
                let Some(ws) = &self.workspace else {
                    return self.notice("New documents need a workspace");
                };
                let mut raw = self.new_name.trim().to_owned();
                if raw.is_empty() {
                    return self.notice("Enter a new document name");
                }
                if !raw.to_lowercase().ends_with(".docx") {
                    raw.push_str(".docx");
                }
                let path = match ws.path(&raw, false) {
                    Ok(p) => p,
                    Err(e) => return self.notice(format!("{e:#}")),
                };
                let id = new_id();
                let title = path.rsplit('/').next().unwrap_or(&path);
                let title = &title[..title.len() - 5];
                let args = json!({"path":path,"overwrite":false,"blocks":[
                    {"type":"heading","id":id,"level":1,"runs":[{"text":title}]}
                ]});
                return self.write(
                    "create_docx",
                    args,
                    path,
                    Some(Selection::block(id)),
                    "Document created",
                );
            }
            Msg::Insert(heading) if self.can_write() && !self.dirty() => {
                let path = self.doc.path.clone().unwrap();
                let id = new_id();
                let block = if heading {
                    json!({"id":id,"type":"heading","level":2,"runs":[{"text":"New heading"}]})
                } else {
                    json!({"id":id,"type":"paragraph","runs":[{"text":""}]})
                };
                let after = self.selection.as_ref().map(|s| &s.id);
                return self.write(
                    "insert_blocks",
                    json!({"path":path,"after_block_id":after,"blocks":[block]}),
                    path,
                    Some(Selection::block(id)),
                    "Block inserted",
                );
            }
            Msg::AskDelete if self.can_write() && !self.dirty() => self.delete_confirm = true,
            Msg::CancelDelete => self.delete_confirm = false,
            Msg::Delete if self.delete_confirm && self.can_write() && !self.dirty() => {
                self.delete_confirm = false;
                let Some(s) = &self.selection else {
                    return Task::none();
                };
                let index = self
                    .doc
                    .blocks
                    .iter()
                    .position(|b| b.id == s.id)
                    .unwrap_or(0);
                let restore = self
                    .doc
                    .blocks
                    .get(index + 1)
                    .or_else(|| index.checked_sub(1).and_then(|i| self.doc.blocks.get(i)))
                    .map(|b| Selection::block(&b.id));
                let path = self.doc.path.clone().unwrap();
                return self.write(
                    "delete_blocks",
                    json!({"path":path,"block_ids":[s.id]}),
                    path,
                    restore,
                    "Block deleted",
                );
            }
            Msg::Mutation(result, path, restore, status) => match result {
                Err(e) => {
                    self.busy = false;
                    self.preview = None;
                    return self.notice(format!("Write failed: {e}"));
                }
                Ok(()) => {
                    self.baseline = self.editor.text();
                    self.new_open = false;
                    self.preview = None;
                    if !self.files.contains(&path) {
                        self.files.push(path.clone());
                        self.files.sort_by_cached_key(|s| s.to_lowercase());
                    }
                    let ws = self.workspace.clone().unwrap();
                    return work(
                        move || ws.open(&path),
                        move |r| Msg::Loaded(r, None, restore, Some(status)),
                    );
                }
            },
            Msg::FindPanel => self.find_open = !self.find_open,
            Msg::Query(s) if !self.busy => {
                self.query = s;
                self.preview = None;
            }
            Msg::Replacement(s) if !self.busy => {
                self.replacement = s;
                self.preview = None;
            }
            Msg::Find if !self.busy && !self.dirty() => {
                return self.focus(FocusParams {
                    query: Some(self.query.clone()),
                    ..Default::default()
                });
            }
            Msg::Preview if self.can_write() && !self.dirty() && !self.query.trim().is_empty() => {
                let ws = self.workspace.clone().unwrap();
                let args = self.search_args(true);
                self.busy = true;
                return work(
                    move || {
                        ws.call("search_replace", args)?["matches"]
                            .as_u64()
                            .ok_or_else(|| anyhow::anyhow!("Missing replacement count"))
                    },
                    Msg::Previewed,
                );
            }
            Msg::Previewed(r) => {
                self.busy = false;
                self.status = match r {
                    Ok(n) => {
                        self.preview = Some(n);
                        format!("Replacement preview: {n} matches")
                    }
                    Err(e) => {
                        self.preview = None;
                        format!("Preview failed: {e}")
                    }
                };
                return self.next_action();
            }
            Msg::Replace
                if self.can_write() && !self.dirty() && self.preview.is_some_and(|n| n > 0) =>
            {
                let path = self.doc.path.clone().unwrap();
                return self.write(
                    "search_replace",
                    self.search_args(false),
                    path,
                    self.selection.clone(),
                    "Replacements saved",
                );
            }
            Msg::Zoom(delta) => self.zoom = (self.zoom + delta).clamp(80, 150),
            Msg::Theme => self.tone = self.tone.next(),
            Msg::Resize(size) => self.width = size.width,
            Msg::Sync => {
                let Some(kernel) = self.kernel.clone() else {
                    return self.notice("QuickAgent is not connected");
                };
                let path = self.doc.path.as_deref().unwrap_or(self.title());
                let badge = self.title().to_owned();
                let mut detail = path.to_owned();
                let mut prompt = format!("Word document: {path}\n");
                if let Some(s) = &self.selection {
                    let block = self.doc.block(&s.id);
                    let heading = self
                        .doc
                        .heading_at(&s.id)
                        .map(|h| h.text.as_str())
                        .unwrap_or_default();
                    let heading = heading.chars().take(180).collect::<String>();
                    detail = format!("{path} · {}", s.id);
                    prompt.push_str(&format!(
                        "Selected block_id: {} ({})\nHeading: {heading}\n",
                        s.id,
                        block.map(|b| b.label()).unwrap_or_default()
                    ));
                    if let Some((row, col)) = s.cell {
                        prompt.push_str(&format!(
                            "Table cell (0-based): table_id={}, row={row}, col={col}\n",
                            s.id
                        ));
                    }
                    let saved_text = match s.cell {
                        Some((row, col)) => self.doc.cell(&s.id, row, col).map(|c| c.text()),
                        None => self.selected_text(),
                    };
                    let excerpt = saved_text
                        .unwrap_or_default()
                        .chars()
                        .take(520)
                        .collect::<String>();
                    prompt.push_str(&format!("Excerpt from saved document:\n{excerpt}"));
                }
                return Task::perform(
                    async move {
                        kernel
                            .sync(badge, detail, prompt)
                            .await
                            .map_err(|e| e.to_string())
                    },
                    Msg::Synced,
                );
            }
            Msg::Synced(r) => {
                return self.notice(r.map_or_else(
                    |e| format!("AI sync failed: {e}"),
                    |_| "Current context sent to AI".to_owned(),
                ));
            }
            Msg::Poll if !self.headless && !self.polling => {
                let Some(kernel) = self.kernel.clone() else {
                    return Task::none();
                };
                self.polling = true;
                let seq = self.last_seq;
                return Task::perform(async move { kernel.poll(seq).await }, Msg::Polled);
            }
            Msg::Polled(batch) => {
                self.polling = false;
                if let Some(mut batch) = batch {
                    batch.actions.sort_by_key(|a| a.seq);
                    let empty = batch.actions.is_empty();
                    if empty && batch.latest_seq < self.last_seq {
                        // The host's in-memory sequence restarts after a kernel restart.
                        self.last_seq = 0;
                        self.actions.clear();
                        return Task::none();
                    }
                    for action in batch.actions {
                        if action.seq > self.last_seq {
                            self.last_seq = action.seq;
                            self.actions.push_back(action);
                        }
                    }
                    if empty {
                        self.last_seq = self.last_seq.max(batch.latest_seq);
                    }
                    return self.next_action();
                }
            }
            Msg::Continue => return self.next_action(),
            _ => (),
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Msg> {
        let resize = iced::window::resize_events().map(|(_, size)| Msg::Resize(size));
        if self.kernel.is_none() || self.headless {
            resize
        } else {
            Subscription::batch([
                resize,
                iced::time::every(Duration::from_millis(800)).map(|_| Msg::Poll),
            ])
        }
    }
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!(
        "word-{stamp:x}-{:x}-{:x}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    )
}

impl HeadlessStudioApp for Word {
    type Message = Msg;
    fn studio_name() -> &'static str {
        "word-iced"
    }
    fn presets() -> &'static [&'static str] {
        &["demo", "table", "find"]
    }
    fn boot_headless(args: &StudioLaunchArgs) -> (Self, Task<Msg>) {
        Self::new(args)
    }
    fn apply_preset(&mut self, preset: &str) -> Task<Msg> {
        if self.doc.path.is_some() || self.busy {
            return Task::none();
        }
        match preset {
            "table" => self
                .apply_studio_action("focus_view", json!({"table_id":"t_status","row":2,"col":1})),
            "find" => {
                self.find_open = true;
                self.query = "validation".to_owned();
                Task::none()
            }
            _ => Task::none(),
        }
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
        json!({"path":self.doc.path,"title":self.title(),"blocks":self.doc.blocks.len(),"headings":self.doc.outline.len(),
            "tables":self.doc.tables,"block_id":self.selection.as_ref().map(|s| &s.id),"cell":self.selection.as_ref().and_then(|s| s.cell),
            "last_seq":self.last_seq,"zoom":self.zoom,"status":self.status,"busy":self.busy,"headless":self.headless})
    }
}

fn main() -> iced::Result {
    let args =
        parse_launch_args("word", &std::env::args().collect::<Vec<_>>()).unwrap_or_else(|e| {
            eprintln!("{e:#}");
            std::process::exit(2);
        });
    if args.is_headless_mode() {
        if let Err(e) = run_headless_cli::<Word>(&args) {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let size = args.size;
    iced::application(move || Word::new(&args), Word::update_ui, Word::view_ui)
        .title("Word Studio · QuickAgent")
        .theme(|s: &Word| s.tone.iced_theme())
        .default_font(theme::ui_font())
        .window(iced::window::Settings {
            size,
            min_size: Some(Size::new(960., 580.)),
            ..Default::default()
        })
        .subscription(Word::subscription)
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> Word {
        let mut args = StudioLaunchArgs::default_for("word");
        args.workspace = None;
        args.kernel_url = None;
        args.headless = true;
        Word::new(&args).0
    }

    #[test]
    fn apply_action_jumps_by_id_heading_and_cell_without_hiding_context() {
        let mut app = app();
        let count = app.doc.blocks.len();
        let _ = app.apply_studio_action("focus_view", json!({"block_id":"p_list2"}));
        assert_eq!(app.selection, Some(Selection::block("p_list2")));
        let _ = app.apply_studio_action("focus_view", json!({"heading":"key FINDINGS"}));
        assert_eq!(app.selection, Some(Selection::block("h_findings")));
        let _ = app.apply_studio_action(
            "focus_view",
            json!({"block_id":"h_status","table_id":"t_status","row":2,"col":1}),
        );
        assert_eq!(app.selection.as_ref().unwrap().cell, Some((2, 1)));
        assert_eq!(app.selected_text().as_deref(), Some("M. Rivera"));
        assert!(app.doc.cell("t_status", usize::MAX, 1).is_none());
        assert!(app.doc.cell("t_status", 0, 3).is_none());
        assert_eq!(app.doc.blocks.len(), count);
    }

    #[test]
    fn multi_paragraph_cell_only_loads_first_paragraph_for_editing() {
        let mut app = app();
        let table = app
            .doc
            .blocks
            .iter_mut()
            .find(|b| b.id == "t_status")
            .unwrap();
        let cell = &mut table.rows[2].cells[1];
        let mut note = cell.blocks[0].clone();
        note.runs[0].text = "A second paragraph".to_owned();
        cell.blocks.push(note);
        let _ =
            app.apply_studio_action("focus_view", json!({"table_id":"t_status","row":2,"col":1}));
        assert_eq!(app.editor.text(), "M. Rivera");
        assert_eq!(
            app.doc.cell("t_status", 2, 1).unwrap().text(),
            "M. Rivera\nA second paragraph"
        );
    }

    #[test]
    fn query_fills_find_and_selects_first_hit() {
        let mut app = app();
        let _ = app.apply_studio_action("focus_view", json!({"query":"    REVIEW "}));
        assert_eq!(app.query, "    REVIEW ");
        assert!(app.find_open);
        assert_eq!(app.selection, Some(Selection::block("p_summary")));
    }

    #[test]
    fn actions_are_sequenced_deduplicated_and_wait_for_draft() {
        let mut app = app();
        app.editor = text_editor::Content::with_text("unsaved");
        let batch = json!({"latest_seq":3,"actions":[
            {"seq":3,"action":"focus_view","params":{"block_id":"p_list2"}},
            {"seq":2,"action":"focus_view","params":{"block_id":"p_list1"}},
            {"seq":2,"action":"focus_view","params":{"block_id":"h_report"}}
        ]});
        let _ = app.update_ui(Msg::Polled(Some(serde_json::from_value(batch).unwrap())));
        assert_eq!(app.last_seq, 3);
        assert_eq!(app.actions.len(), 2);
        assert_eq!(app.selection, Some(Selection::block("p_summary")));
        let _ = app.update_ui(Msg::Discard);
        assert_eq!(app.selection, Some(Selection::block("p_list1")));
        let _ = app.update_ui(Msg::Continue);
        assert_eq!(app.selection, Some(Selection::block("p_list2")));
    }

    #[test]
    fn same_path_focus_reuses_open_document() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("a.docx"), []).unwrap();
        let mut args = StudioLaunchArgs::default_for("word");
        args.workspace = Some(temp.path().to_string_lossy().into_owned());
        args.file = None;
        let mut app = Word::new(&args).0;
        app.doc.path = Some("a.docx".to_owned());
        let _ = app.apply_studio_action(
            "focus_view",
            json!({"path":"./a.docx","heading":"Key findings"}),
        );
        assert!(!app.busy);
        assert_eq!(app.selection, Some(Selection::block("h_findings")));
    }
}
