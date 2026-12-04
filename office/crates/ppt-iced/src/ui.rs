use crate::package::{Align, Deck, Shape, Slide, local_path};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{
    Space, button, canvas, column, container, responsive, row, scrollable, stack, text,
    text_editor, text_input, tooltip,
};
use iced::{Alignment, Color, Element, Event, Length, Size, Subscription, Task};
use iced::{event, keyboard};
use quickagent_iced_sdk::{
    cli::StudioLaunchArgs,
    client::normalize_posix_path,
    headless::HeadlessStudioApp,
    theme::{self, Palette, StudioTone},
};
use serde_json::{Value, json};
use std::path::PathBuf;

mod slide_canvas;
use slide_canvas::Paint;

const SLIDE_EDITOR: &str = "ppt:slide-text";
const CENTER: &str = "ppt:canvas-scroll";
#[derive(Debug, Clone)]
pub enum Msg {
    Path(String),
    Open,
    Drop(PathBuf),
    Opened(Result<(PathBuf, Deck), String>),
    Target(String),
    Save,
    Export,
    Saved(Result<(PathBuf, Option<Deck>), String>),
    Select(usize),
    Step(i32),
    New,
    Duplicate,
    Delete,
    Move(i32),
    CanvasSelection(Option<usize>),
    NewDeck,
    AddText,
    EditText,
    EndText,
    RemoveText,
    Transform(usize, [f32; 4], bool),
    Undo,
    Redo,
    ToggleNotes,
    FontSize(f32),
    Bold,
    Text(text_editor::Action),
    Notes(text_editor::Action),
    Align(Align),
    Tone,
    Zoom(i32),
    Fit,
    Present,
    Escape,
    Sync,
    Synced(Result<(), String>),
    PollStudioActions,
    StudioActionsLoaded(u64, Vec<Value>),
}
#[derive(Clone)]
struct SyncClient {
    url: Option<String>,
    id: String,
    workspace: Option<String>,
    token: Option<String>,
}
impl SyncClient {
    fn sync(self, detail: String, prompt_text: String) -> anyhow::Result<()> {
        use anyhow::Context;
        let base = self
            .url
            .as_deref()
            .context("QuickAgent is not connected")?
            .trim_end_matches('/');
        let id = urlencoding::encode(&self.id);
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(15))
            .build()?;
        let mut req = client.post(format!("{base}/agent/skill-packages/{id}/studio-context"));
        if let Some(t) = self.token {
            req = req.header("x-quickagent-token", t);
        }
        req.json(&json!({"workspace_root":self.workspace,"badge":"PPT","detail":detail,"prompt_text":prompt_text})).send()?.error_for_status()?;
        Ok(())
    }
    fn poll_actions(&self, after_seq: u64) -> (u64, Vec<Value>) {
        let Some(base) = self.url.as_deref() else {
            return (after_seq, Vec::new());
        };
        let url = format!(
            "{}/agent/skill-packages/{}/studio-actions?after_seq={after_seq}",
            base.trim_end_matches('/'),
            urlencoding::encode(&self.id)
        );
        let Ok(client) = reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_secs(2))
            .build()
        else {
            return (after_seq, Vec::new());
        };
        let mut req = client.get(url);
        if let Some(ref t) = self.token {
            req = req.header("x-quickagent-token", t);
        }
        let Ok(resp) = req.send() else {
            return (after_seq, Vec::new());
        };
        let Ok(val) = resp.json::<Value>() else {
            return (after_seq, Vec::new());
        };
        let latest = val["latest_seq"].as_u64().unwrap_or(after_seq);
        let actions = val["actions"].as_array().cloned().unwrap_or_default();
        (latest, actions)
    }
}
pub struct Ppt {
    pub tone: StudioTone,
    root: PathBuf,
    api: SyncClient,
    deck: Deck,
    path: Option<PathBuf>,
    input: String,
    target: String,
    slide: usize,
    shape: Option<usize>,
    notes: text_editor::Content,
    body: text_editor::Content,
    editing: bool,
    edit_checkpoint: bool,
    notes_open: bool,
    notes_checkpoint: bool,
    undo: Vec<(Vec<Slide>, usize)>,
    redo: Vec<(Vec<Slide>, usize)>,
    zoom: Option<i32>,
    present: bool,
    dirty: bool,
    busy: bool,
    status: String,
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
fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    } else {
        s.to_owned()
    }
}
fn ctrl<'a>(s: &'a str, msg: Msg, p: Palette) -> button::Button<'a, Msg> {
    button(text(s).size(13))
        .padding([7, 10])
        .style(theme::pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 5.))
        .on_press(msg)
}
fn icon<'a>(s: &'a str, hint: &'a str, msg: Msg, p: Palette) -> Element<'a, Msg> {
    tooltip(
        ctrl(s, msg, p),
        container(text(hint).size(12))
            .padding(6)
            .style(move |_| theme::bordered_card(p.bg_panel, p.border, 5.)),
        tooltip::Position::FollowCursor,
    )
    .into()
}
fn input<'a>(
    name: &str,
    value: &str,
    f: impl Fn(String) -> Msg + 'a,
    p: Palette,
) -> text_input::TextInput<'a, Msg> {
    text_input(name, value)
        .on_input(f)
        .size(13)
        .padding([6, 8])
        .style(move |iced_theme, status| {
            let mut style = theme::studio_input_style(p)(iced_theme, status);
            if p.is_dark {
                style.placeholder = p.ink_2;
            }
            style
        })
}
fn label<'a>(s: &'a str, p: Palette) -> iced::widget::Text<'a> {
    text(s).size(12).color(p.ink_2).font(theme::semibold_font())
}
impl Ppt {
    pub fn start(args: &StudioLaunchArgs) -> (Self, Task<Msg>) {
        let mut app = Self {
            tone: args.theme,
            root: args
                .workspace
                .as_ref()
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_default()),
            api: SyncClient {
                url: args.kernel_url.clone(),
                id: args.plugin_id.clone(),
                workspace: args.workspace.clone(),
                token: args.auth_token.clone(),
            },
            deck: Deck::new(),
            path: None,
            input: args.file.clone().unwrap_or_default(),
            target: "演示文稿.pptx".into(),
            slide: 0,
            shape: None,
            notes: text_editor::Content::new(),
            body: text_editor::Content::new(),
            editing: false,
            edit_checkpoint: false,
            notes_open: false,
            notes_checkpoint: false,
            undo: Vec::new(),
            redo: Vec::new(),
            zoom: None,
            present: false,
            dirty: false,
            busy: false,
            status: "新建演示文稿".into(),
            last_action_seq: 0,
        };
        app.goto(0);
        let task = if app.input.is_empty() {
            Task::none()
        } else {
            app.open()
        };
        (app, task)
    }
    fn active(&self) -> &Slide {
        &self.deck.slides[self.slide]
    }
    fn selected(&self) -> Option<&Shape> {
        self.shape.and_then(|i| self.active().shapes.get(i))
    }
    fn file_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "演示文稿.pptx".to_owned())
    }
    fn goto(&mut self, i: usize) {
        self.slide = i.min(self.deck.slides.len() - 1);
        self.notes = text_editor::Content::with_text(&self.active().notes);
        self.notes_checkpoint = false;
        self.clear_selection();
    }
    fn select_shape(&mut self, i: usize) {
        if self.shape != Some(i) {
            if let Some(shape) = self.active().shapes.get(i) {
                self.body = text_editor::Content::with_text(&shape.text);
                self.editing = false;
                self.edit_checkpoint = false;
                self.shape = Some(i);
            }
        }
    }
    fn clear_selection(&mut self) {
        self.shape = None;
        self.editing = false;
        self.edit_checkpoint = false;
    }

    fn edit_text(&mut self) -> Task<Msg> {
        if self.present || !self.selected().is_some_and(|s| s.text_box) {
            return Task::none();
        }
        if !self.editing {
            self.editing = true;
            self.edit_checkpoint = false;
        }
        iced::widget::operation::focus(SLIDE_EDITOR)
    }

    fn record(&mut self) {
        self.notes_checkpoint = false;
        if self.undo.len() == 32 {
            self.undo.remove(0);
        }
        self.undo.push((self.deck.slides.clone(), self.slide));
        self.redo.clear();
    }

    fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.redo, &mut self.undo)
        } else {
            (&mut self.undo, &mut self.redo)
        };
        if let Some((slides, index)) = from.pop() {
            to.push((std::mem::replace(&mut self.deck.slides, slides), self.slide));
            self.goto(index);
            self.mark();
        }
    }

    fn open(&mut self) -> Task<Msg> {
        if self.busy {
            return Task::none();
        }
        if self.dirty {
            self.status = "请先保存当前演示文稿".into();
            return Task::none();
        }
        let (root, input) = (self.root.clone(), self.input.clone());
        self.busy = true;
        self.status = "正在打开演示文稿…".into();
        work(
            move || {
                let path = local_path(&root, &input)?.canonicalize()?;
                let deck = Deck::open(&path)?;
                Ok((path, deck))
            },
            Msg::Opened,
        )
    }
    fn save(&mut self, replace: bool) -> Task<Msg> {
        if self.busy {
            return Task::none();
        }
        let path = self.path.clone().filter(|_| replace);
        let (root, target, deck) = (self.root.clone(), self.target.clone(), self.deck.clone());
        self.busy = true;
        self.status = "正在保存 PPTX…".into();
        work(
            move || {
                if let Some(path) = path {
                    deck.export(&path, true)?;
                    let reopened = Deck::open(&path)?;
                    Ok((path, Some(reopened)))
                } else {
                    let path = local_path(&root, &target)?;
                    deck.export(&path, false)?;
                    let reopened = Deck::open(&path)?;
                    Ok((path, Some(reopened)))
                }
            },
            Msg::Saved,
        )
    }
    fn mark(&mut self) {
        self.dirty = true;
        self.status = "有未保存的更改".into();
    }
    fn resize_canvas(&self) -> Task<Msg> {
        iced::widget::operation::scroll_to(CENTER, scrollable::AbsoluteOffset { x: 0., y: 0. })
    }
    pub fn update_ui(&mut self, msg: Msg) -> Task<Msg> {
        if self.present && matches!(msg, Msg::EditText | Msg::RemoveText | Msg::Undo | Msg::Redo) {
            return Task::none();
        }
        if self.busy
            && !matches!(
                msg,
                Msg::Opened(_)
                    | Msg::Saved(_)
                    | Msg::Synced(_)
                    | Msg::Tone
                    | Msg::Zoom(_)
                    | Msg::Fit
                    | Msg::Present
                    | Msg::Escape
                    | Msg::EndText
            )
        {
            return Task::none();
        }
        match msg {
            Msg::Path(s) => self.input = s,
            Msg::Open => return self.open(),
            Msg::Drop(p) => {
                self.input = p.to_string_lossy().into_owned();
                return self.open();
            }
            Msg::Opened(r) => {
                self.busy = false;
                match r {
                    Ok((p, d)) => {
                        self.target = format!(
                            "{}-edited.pptx",
                            p.file_stem().unwrap_or_default().to_string_lossy()
                        );
                        self.path = Some(p);
                        self.deck = d;
                        self.undo.clear();
                        self.redo.clear();
                        self.goto(0);
                        self.status = "演示文稿已打开".into();
                    }
                    Err(e) => self.status = e,
                }
            }
            Msg::Target(s) => self.target = s,
            Msg::Save => return self.save(true),
            Msg::Export => return self.save(false),
            Msg::Saved(r) => {
                self.busy = false;
                match r {
                    Ok((p, d)) => {
                        self.status = format!(
                            "已保存 {}",
                            p.file_name().unwrap_or_default().to_string_lossy()
                        );
                        self.input = normalize_posix_path(&p.to_string_lossy());
                        self.target = format!(
                            "{}-copy.pptx",
                            p.file_stem().unwrap_or_default().to_string_lossy()
                        );
                        self.path = Some(p);
                        self.dirty = false;
                        if let Some(d) = d {
                            self.deck = d;
                            self.undo.clear();
                            self.redo.clear();
                            self.goto(self.slide);
                        }
                    }
                    Err(e) => self.status = e,
                }
            }
            Msg::Select(i) => self.goto(i),
            Msg::Step(d) => self.goto(self.slide.saturating_add_signed(d as isize)),
            Msg::New | Msg::Duplicate => {
                if self.deck.slides.len() >= 500 {
                    self.status = "The native editor is limited to 500 slides".into();
                    return Task::none();
                }
                self.record();
                let mut s = if matches!(msg, Msg::New) {
                    Deck::blank()
                } else {
                    self.active().clone()
                };
                s.primary = false;
                self.deck.slides.insert(self.slide + 1, s);
                self.goto(self.slide + 1);
                self.mark();
            }
            Msg::Delete => {
                if self.deck.slides.len() > 1 {
                    self.record();
                    self.deck.slides.remove(self.slide);
                    self.goto(self.slide);
                    self.mark();
                } else {
                    self.status = "至少保留一张幻灯片".into();
                }
            }
            Msg::Move(d) => {
                let dest = self
                    .slide
                    .saturating_add_signed(d as isize)
                    .min(self.deck.slides.len() - 1);
                if dest != self.slide {
                    self.record();
                    self.deck.slides.swap(self.slide, dest);
                    self.goto(dest);
                    self.mark();
                }
            }
            Msg::CanvasSelection(i) => {
                if let Some(i) = i {
                    self.select_shape(i);
                } else {
                    self.clear_selection();
                }
            }
            Msg::NewDeck => {
                if self.dirty {
                    self.status = "请先保存当前演示文稿".into();
                    return Task::none();
                }
                self.deck = Deck::new();
                self.path = None;
                self.input.clear();
                self.target = "演示文稿.pptx".into();
                self.undo.clear();
                self.redo.clear();
                self.goto(0);
                self.status = "新建演示文稿".into();
            }
            Msg::AddText => {
                self.record();
                self.deck.slides[self.slide].shapes.push(Shape::text_box());
                self.select_shape(self.active().shapes.len() - 1);
                self.edit_checkpoint = true;
                self.editing = true;
                self.mark();
                return iced::widget::operation::focus(SLIDE_EDITOR);
            }
            Msg::EditText => return self.edit_text(),
            Msg::EndText => {
                self.editing = false;
                self.edit_checkpoint = false;
            }
            Msg::RemoveText => {
                if let Some(i) = self
                    .shape
                    .filter(|_| self.selected().is_some_and(|s| s.text_box))
                {
                    self.record();
                    self.deck.slides[self.slide].shapes.remove(i);
                    self.clear_selection();
                    self.mark();
                }
            }
            Msg::Transform(i, xywh, begin) => {
                if self.shape == Some(i)
                    && !self.present
                    && !self.editing
                    && self
                        .selected()
                        .is_some_and(|s| s.text_box && s.xywh != xywh)
                {
                    if begin {
                        self.record();
                    }
                    self.deck.slides[self.slide].shapes[i].xywh = xywh;
                    self.mark();
                }
            }
            Msg::Undo => self.history(false),
            Msg::Redo => self.history(true),
            Msg::ToggleNotes => {
                self.notes_open = !self.notes_open;
                self.notes_checkpoint = false;
                self.editing = false;
                self.edit_checkpoint = false;
            }
            Msg::FontSize(delta) => {
                if let Some(i) = self
                    .shape
                    .filter(|_| self.selected().is_some_and(|s| s.text_box))
                {
                    let size = (self.active().shapes[i].size + delta).clamp(8., 160.);
                    if size != self.active().shapes[i].size {
                        self.record();
                        self.edit_checkpoint = false;
                        self.deck.slides[self.slide].shapes[i].size = size;
                        self.mark();
                    }
                }
            }
            Msg::Bold => {
                if let Some(i) = self
                    .shape
                    .filter(|_| self.selected().is_some_and(|s| s.text_box))
                {
                    self.record();
                    self.edit_checkpoint = false;
                    let shape = &mut self.deck.slides[self.slide].shapes[i];
                    shape.bold = !shape.bold;
                    self.mark();
                }
            }
            Msg::Text(a) => {
                if self.editing
                    && let Some(i) = self.shape
                {
                    let edit = a.is_edit();
                    self.body.perform(a);
                    if edit {
                        let value = editor_text(&self.body);
                        if value != self.active().shapes[i].text {
                            if !self.edit_checkpoint {
                                self.record();
                                self.edit_checkpoint = true;
                            }
                            self.deck.slides[self.slide].shapes[i].text = value;
                            self.mark();
                        }
                    }
                }
            }
            Msg::Notes(a) => {
                let edit = a.is_edit();
                self.notes.perform(a);
                if edit {
                    let value = editor_text(&self.notes);
                    if value != self.active().notes {
                        if !self.notes_checkpoint {
                            self.record();
                            self.notes_checkpoint = true;
                        }
                        self.deck.slides[self.slide].notes = value;
                        self.mark();
                    }
                }
            }
            Msg::Align(align) => {
                if let Some(i) = self.shape.filter(|_| {
                    self.selected()
                        .is_some_and(|s| s.text_box && s.align != align)
                }) {
                    self.record();
                    self.edit_checkpoint = false;
                    self.deck.slides[self.slide].shapes[i].align = align;
                    self.mark();
                }
            }
            Msg::Tone => self.tone = self.tone.next(),
            Msg::Zoom(d) => {
                self.zoom = Some((self.zoom.unwrap_or(100) + d).clamp(50, 200));
                return self.resize_canvas();
            }
            Msg::Fit => {
                self.zoom = None;
                return self.resize_canvas();
            }
            Msg::Present => {
                self.editing = false;
                self.edit_checkpoint = false;
                self.present = !self.present;
                self.zoom = None;
                return self.resize_canvas();
            }
            Msg::Escape => {
                if self.editing {
                    self.editing = false;
                    self.edit_checkpoint = false;
                    return Task::none();
                }
                if !self.present {
                    self.clear_selection();
                    return Task::none();
                }
                self.present = false;
                self.zoom = None;
                return self.resize_canvas();
            }
            Msg::Sync => {
                let s = self.active();
                let api = self.api.clone();
                let page = format!("{} / {}", self.slide + 1, self.deck.slides.len());
                let file = self
                    .path
                    .as_ref()
                    .map(|p| normalize_posix_path(&p.to_string_lossy()))
                    .unwrap_or_else(|| self.file_name());
                let detail = format!("Slide {page} · {}", short(s.title(), 80));
                let outlines = s
                    .shapes
                    .iter()
                    .take(30)
                    .map(|s| format!("- {}: {}", short(&s.name, 48), short(&s.text, 110)))
                    .collect::<Vec<_>>()
                    .join("\n");
                let prompt = format!(
                    "Presentation: {file}\nSlide: {page}\nTitle: {}\nElements:\n{outlines}\nSpeaker notes: {}",
                    short(s.title(), 180),
                    short(&s.notes, 3000)
                );
                self.busy = true;
                self.status = "Syncing slide…".into();
                return work(move || api.sync(detail, prompt), Msg::Synced);
            }
            Msg::Synced(r) => {
                self.busy = false;
                self.status = r.map_or_else(|e| e, |_| "Slide synced to AI".into());
            }
            Msg::PollStudioActions => {
                if self.api.url.is_none() {
                    return Task::none();
                }
                let api = self.api.clone();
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
            let norm = normalize_posix_path(path);
            let cur = self
                .path
                .as_ref()
                .map(|p| normalize_posix_path(&p.to_string_lossy()))
                .unwrap_or_default();
            if cur != norm && !self.dirty {
                self.input = norm;
                return self.open();
            }
        }
        if let Some(slide_no) = params["slide"].as_u64() {
            let idx =
                (slide_no.saturating_sub(1) as usize).min(self.deck.slides.len().saturating_sub(1));
            self.goto(idx);
            self.status = format!("AI focused slide {}", self.slide + 1);
        }
        if let Some(shape_idx) = params["element_index"]
            .as_u64()
            .or_else(|| params["shape"].as_u64())
        {
            self.select_shape(shape_idx as usize);
        } else if let Some(q) = params["query"].as_str().filter(|s| !s.trim().is_empty()) {
            let needle = q.trim().to_ascii_lowercase();
            'outer: for (si, slide) in self.deck.slides.iter().enumerate() {
                for (ei, sh) in slide.shapes.iter().enumerate() {
                    if sh.text.to_ascii_lowercase().contains(&needle) {
                        self.goto(si);
                        self.select_shape(ei);
                        self.status = format!("AI found `{q}` on slide {}", si + 1);
                        break 'outer;
                    }
                }
            }
        }
        Task::none()
    }
    fn sidebar(&self, p: Palette) -> Element<'_, Msg> {
        let mut list = column![].spacing(9).padding([1, 7]);
        for (i, s) in self.deck.slides.iter().enumerate() {
            let selected = i == self.slide;
            let w = 148.;
            let h = (w * self.deck.height / self.deck.width).clamp(48., 124.);
            let thumb = canvas(Paint {
                slide: s,
                selected: None,
                editing: None,
                base_width: self.deck.width,
                interactive: false,
            })
            .width(w)
            .height(h);
            let caption = row![
                text(format!("{:02}", i + 1))
                    .size(11)
                    .color(p.ink_2)
                    .font(theme::mono_font()),
                container(text(short(s.title(), 20)).size(11).color(p.ink_1))
                    .width(127)
                    .clip(true)
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            list = list.push(
                button(column![thumb, caption].spacing(5))
                    .padding(6)
                    .on_press(Msg::Select(i))
                    .style(theme::pill_button(
                        if selected { p.brand_soft } else { p.bg_subtle },
                        p.bg_hover,
                        p.ink_1,
                        5.,
                    )),
            );
        }
        let controls = row![
            icon("+", "新建幻灯片", Msg::New, p),
            icon("⧉", "复制幻灯片", Msg::Duplicate, p),
            icon("×", "删除幻灯片", Msg::Delete, p),
            icon("↑", "上移幻灯片", Msg::Move(-1), p),
            icon("↓", "下移幻灯片", Msg::Move(1), p)
        ]
        .spacing(2);
        container(
            column![
                container(row![
                    label("幻灯片", p),
                    Space::new().width(Length::Fill),
                    text(self.deck.slides.len()).size(12).color(p.ink_2)
                ])
                .padding([0, 7]),
                container(controls).padding([0, 6]),
                scrollable(list).height(Length::Fill).width(Length::Fill)
            ]
            .spacing(9),
        )
        .padding([11, 4])
        .width(199)
        .height(Length::Fill)
        .style(move |_| theme::flat_surface(p.bg_panel, 0.))
        .into()
    }
    fn editing_tools(&self, p: Palette) -> Element<'_, Msg> {
        let selected = self.selected().filter(|s| s.text_box);
        let tool = |symbol: &'static str, hint: &'static str, action, enabled: bool| {
            let b = button(text(symbol).size(14))
                .padding([5, 8])
                .style(theme::pill_button(p.bg_panel, p.bg_hover, p.ink_1, 4.));
            tooltip(
                b.on_press_maybe(enabled.then_some(action)),
                text(hint).size(12),
                tooltip::Position::Bottom,
            )
            .style(move |_| theme::bordered_card(p.bg_card, p.border, 4.))
        };
        row![
            tool("↶", "撤销", Msg::Undo, !self.undo.is_empty()),
            tool("↷", "重做", Msg::Redo, !self.redo.is_empty()),
            container(theme::divider_v(p)).height(22),
            ctrl("＋ 文本框", Msg::AddText, p),
            tool("✎", "编辑文本", Msg::EditText, selected.is_some()),
            tool("⌫", "删除文本框", Msg::RemoveText, selected.is_some()),
            container(theme::divider_v(p)).height(22),
            tool("B", "粗体", Msg::Bold, selected.is_some()),
            tool("−", "减小字号", Msg::FontSize(-2.), selected.is_some()),
            container(
                text(selected.map_or_else(|| "—".into(), |s| format!("{:.0}", s.size))).size(12)
            )
            .center_x(32)
            .center_y(25),
            tool("＋", "增大字号", Msg::FontSize(2.), selected.is_some()),
            tool("≡", "左对齐", Msg::Align(Align::Left), selected.is_some()),
            tool("☰", "居中", Msg::Align(Align::Center), selected.is_some()),
            tool("≣", "右对齐", Msg::Align(Align::Right), selected.is_some()),
            Space::new().width(Length::Fill),
            ctrl(
                if self.notes_open {
                    "收起备注"
                } else {
                    "备注"
                },
                Msg::ToggleNotes,
                p
            ),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .into()
    }

    fn notes_view(&self, p: Palette) -> Element<'_, Msg> {
        container(
            column![
                label("演讲者备注", p),
                text_editor(&self.notes)
                    .on_action(Msg::Notes)
                    .padding(7)
                    .height(77)
                    .size(13)
                    .style(theme::studio_editor_style(p)),
            ]
            .spacing(4),
        )
        .padding([6, 12])
        .width(Length::Fill)
        .into()
    }
    fn center(&self, p: Palette) -> Element<'_, Msg> {
        let warning = self.active().unsupported;
        let center = responsive(move |size| {
            let avail = Size::new((size.width - 28.).max(1.), (size.height - 28.).max(1.));
            let aspect = (self.deck.width / self.deck.height).clamp(0.05, 20.);
            let w = if let Some(z) = self.zoom {
                (self.deck.width / 9525.).clamp(200., 1800.) * z as f32 / 100.
            } else {
                avail.width.min(avail.height * aspect)
            };
            let h = (w / aspect).max(1.);
            let editing = (!self.present && self.editing)
                .then_some(self.shape)
                .flatten();
            let paint = canvas(Paint {
                slide: self.active(),
                selected: (!self.present).then_some(self.shape).flatten(),
                editing,
                base_width: self.deck.width,
                interactive: !self.present,
            })
            .width(w)
            .height(h);
            let mut surface = stack![paint];
            if let Some(shape) = editing.and_then(|i| self.active().shapes.get(i)) {
                let area = Size::new(w, h);
                if let Some(r) =
                    slide_canvas::rect(shape, area).intersection(&iced::Rectangle::with_size(area))
                {
                    let editor = text_editor(&self.body)
                        .id(SLIDE_EDITOR)
                        .on_action(Msg::Text)
                        .width(r.width.max(1.))
                        .height(r.height.max(1.))
                        .padding(0)
                        .size(slide_canvas::font_px(shape, w, self.deck.width))
                        .font(if shape.bold {
                            theme::bold_font()
                        } else {
                            theme::ui_font()
                        })
                        .key_binding(slide_keys)
                        .style(move |_, _| text_editor::Style {
                            background: Color::TRANSPARENT.into(),
                            border: iced::Border {
                                color: p.brand,
                                width: 1.,
                                ..Default::default()
                            },
                            placeholder: p.ink_2,
                            value: slide_canvas::rgb(shape.fg),
                            selection: p.brand_soft,
                        });
                    surface = surface.push(column![
                        Space::new().height(r.y),
                        row![Space::new().width(r.x), editor]
                    ]);
                }
            }
            let paper = container(surface)
                .clip(true)
                .style(move |_| theme::bordered_card(Color::WHITE, p.border_strong, 0.));
            let inner = container(paper)
                .center_x(size.width.max(w + 26.))
                .center_y(size.height.max(h + 26.));
            scrollable(inner)
                .id(CENTER)
                .direction(Direction::Both {
                    vertical: Scrollbar::new().width(7),
                    horizontal: Scrollbar::new().width(7),
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        });
        let bar = row![
            label(
                if self.present {
                    "放映"
                } else {
                    "幻灯片画布"
                },
                p
            ),
            Space::new().width(Length::Fill),
            icon("‹", "上一张", Msg::Step(-1), p),
            text(format!("{} / {}", self.slide + 1, self.deck.slides.len()))
                .size(12)
                .color(p.ink_2),
            icon("›", "下一张", Msg::Step(1), p)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let mut body = column![container(bar).padding([8, 13]), center]
            .height(Length::Fill)
            .width(Length::Fill);
        if warning {
            body = body.push(
                container(
                    text("复杂对象已保留，原生预览可能与 PowerPoint 不同。")
                        .size(12)
                        .color(p.ink_1),
                )
                .padding([7, 12]),
            );
        }
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| theme::flat_surface(p.bg_subtle, 0.))
            .into()
    }
    pub fn view_ui(&self) -> Element<'_, Msg> {
        let p = self.tone.palette();
        let file = format!(
            "{}{}",
            short(&self.file_name(), 28),
            if self.dirty { " •" } else { "" }
        );
        let zoom = self.zoom.map_or_else(|| "适应".into(), |n| format!("{n}%"));
        let top = row![
            text("PPTX")
                .size(12)
                .color(p.brand)
                .font(theme::bold_font()),
            text(file).size(19).font(theme::bold_font()),
            Space::new().width(Length::Fill),
            icon("−", "缩小", Msg::Zoom(-10), p),
            button(text(zoom).size(13))
                .padding([7, 9])
                .width(55)
                .style(theme::pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 5.))
                .on_press(Msg::Fit),
            icon("+", "放大", Msg::Zoom(10), p),
            ctrl(
                if self.present {
                    "退出放映"
                } else {
                    "放映"
                },
                Msg::Present,
                p
            ),
            ctrl(self.tone.label(), Msg::Tone, p),
            button(text("同步到 AI").size(13))
                .padding([7, 12])
                .style(theme::primary_button(p))
                .on_press(Msg::Sync)
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        let paths = row![
            ctrl("新建", Msg::NewDeck, p),
            input("打开 .pptx 文件路径", &self.input, Msg::Path, p)
                .on_submit(Msg::Open)
                .width(Length::Fill),
            ctrl("打开", Msg::Open, p),
            ctrl("保存", Msg::Save, p),
            input("另存为路径", &self.target, Msg::Target, p)
                .on_submit(Msg::Export)
                .width(182),
            ctrl("另存为", Msg::Export, p)
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        let mut header = column![top].spacing(8);
        if !self.present {
            header = header
                .push(paths)
                .push(theme::divider_h(p))
                .push(self.editing_tools(p));
        }
        let work: Element<'_, Msg> = if self.present {
            self.center(p)
        } else {
            let main = if self.notes_open {
                column![self.center(p), theme::divider_h(p), self.notes_view(p)]
            } else {
                column![self.center(p)]
            };
            row![
                self.sidebar(p),
                theme::divider_v(p),
                main.width(Length::Fill)
            ]
            .height(Length::Fill)
            .into()
        };
        let footer = row![
            container(text(short(&self.status, 106)).size(12).color(p.ink_2))
                .width(Length::Fill)
                .clip(true),
            text(format!(
                "{} elements · {} slide{}",
                self.active().shapes.len(),
                self.deck.slides.len(),
                if self.deck.slides.len() == 1 { "" } else { "s" }
            ))
            .size(12)
            .color(p.ink_2)
        ]
        .spacing(9);
        container(column![
            container(header).padding([10, 14]),
            theme::divider_h(p),
            work,
            theme::divider_h(p),
            container(footer).padding([6, 14])
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| theme::flat_surface(p.bg_canvas, 0.))
        .into()
    }
}
fn editor_text(editor: &text_editor::Content) -> String {
    editor
        .lines()
        .map(|l| l.text.into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}
pub fn subscription(ppt: &Ppt) -> Subscription<Msg> {
    Subscription::batch([
        event::listen_with(|e, status, _| match e {
            Event::Window(iced::window::Event::FileDropped(p)) => Some(Msg::Drop(p)),
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) if status == event::Status::Ignored => Some(Msg::Escape),
            _ => None,
        }),
        if ppt.present {
            event::listen_with(|e, _, _| key(e))
        } else {
            event::listen_with(|e, status, _| {
                if status == event::Status::Ignored {
                    key(e)
                } else {
                    None
                }
            })
        },
        if ppt.api.url.is_some() {
            iced::time::every(std::time::Duration::from_millis(800)).map(|_| Msg::PollStudioActions)
        } else {
            Subscription::none()
        },
    ])
}
fn slide_keys(press: text_editor::KeyPress) -> Option<text_editor::Binding<Msg>> {
    use text_editor::Binding;
    match &press.key {
        keyboard::Key::Named(keyboard::key::Named::Escape) => Some(Binding::Custom(Msg::EndText)),
        keyboard::Key::Character(c) if press.modifiers.command() && c.eq_ignore_ascii_case("s") => {
            Some(Binding::Custom(Msg::Save))
        }
        keyboard::Key::Character(c) if press.modifiers.command() && c.eq_ignore_ascii_case("z") => {
            Some(Binding::Custom(if press.modifiers.shift() {
                Msg::Redo
            } else {
                Msg::Undo
            }))
        }
        _ => Binding::from_key_press(press),
    }
}

fn key(e: Event) -> Option<Msg> {
    use keyboard::key::Named::*;
    match e {
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(k),
            ..
        }) => match k {
            PageUp => Some(Msg::Step(-1)),
            PageDown => Some(Msg::Step(1)),
            ArrowLeft | ArrowUp => Some(Msg::Step(-1)),
            ArrowRight | ArrowDown => Some(Msg::Step(1)),
            F2 => Some(Msg::EditText),
            Delete | Backspace => Some(Msg::RemoveText),
            _ => None,
        },
        Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Character(c),
            modifiers,
            ..
        }) if modifiers.command() => match c.to_ascii_lowercase().as_str() {
            "s" => Some(Msg::Save),
            "z" => Some(if modifiers.shift() {
                Msg::Redo
            } else {
                Msg::Undo
            }),
            "y" => Some(Msg::Redo),
            _ => None,
        },
        _ => None,
    }
}
impl HeadlessStudioApp for Ppt {
    type Message = Msg;
    fn studio_name() -> &'static str {
        "ppt-iced"
    }
    fn presets() -> &'static [&'static str] {
        &["light", "dark", "present", "milestones"]
    }
    fn boot_headless(args: &StudioLaunchArgs) -> (Self, Task<Msg>) {
        Self::start(args)
    }
    fn apply_preset(&mut self, name: &str) -> Task<Msg> {
        match name {
            "light" | "dark" | "present" | "milestones" => {
                self.deck = Deck::demo();
                self.goto(if name == "milestones" { 2 } else { 0 });
                self.present = name == "present";
                self.tone = if name == "dark" {
                    StudioTone::Dark
                } else {
                    StudioTone::PureWhite
                };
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
    fn update(&mut self, m: Msg) -> Task<Msg> {
        self.update_ui(m)
    }
    fn view(&self) -> Element<'_, Msg> {
        self.view_ui()
    }
    fn info_json(&self) -> Value {
        json!({"studio":Self::studio_name(),"theme":self.tone.as_str(),"slide":self.slide+1,"slides":self.deck.slides.len(),"title":self.active().title(),"notes":self.active().notes,"present":self.present,"status":self.status,"editing":self.editing,"dirty":self.dirty,"selection":self.shape,"objects":self.active().shapes.iter().map(|s|json!({"text":s.text,"xywh":s.xywh,"bold":s.bold})).collect::<Vec<_>>()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_mark_dirty_and_navigation_keeps_slide_notes() {
        let (mut s, _) = Ppt::start(&StudioLaunchArgs::default_for("ppt"));
        s.deck = Deck::demo();
        s.goto(0);
        let _ = s.update_ui(Msg::CanvasSelection(s.active().title_index()));
        let _ = s.update_ui(Msg::EditText);
        let _ = s.update_ui(Msg::Text(text_editor::Action::SelectAll));
        for c in "Quarter review".chars() {
            let _ = s.update_ui(Msg::Text(text_editor::Action::Edit(
                text_editor::Edit::Insert(c),
            )));
        }
        assert!(s.dirty);
        let old = s.active().notes.clone();
        let _ = s.update_ui(Msg::Duplicate);
        assert_eq!(s.active().notes, old);
        let _ = s.update_ui(Msg::Move(-1));
        assert_eq!(s.slide, 0);
        let _ = s.update_ui(Msg::Delete);
        assert_eq!(s.deck.slides.len(), 4);
        assert_eq!(s.active().title(), "Quarter review");
    }
    #[test]
    fn new_deck_creates_and_moves_a_text_box_with_undo() {
        let (mut s, _) = Ppt::start(&StudioLaunchArgs::default_for("ppt"));
        assert!(s.active().shapes.is_empty());
        let _ = s.update_ui(Msg::AddText);
        assert!(s.editing && s.dirty);
        let _ = s.update_ui(Msg::Text(text_editor::Action::Edit(
            text_editor::Edit::Insert('中'),
        )));
        assert_eq!(s.active().shapes[0].text, "中");
        let _ = s.update_ui(Msg::EndText);
        let original = s.active().shapes[0].xywh;
        let final_rect = [0.13, 0.18, 0.57, 0.24];
        let _ = s.update_ui(Msg::Transform(0, [0.15, 0.2, 0.5, 0.2], true));
        let _ = s.update_ui(Msg::Transform(0, final_rect, false));
        let _ = s.update_ui(Msg::Undo);
        assert_eq!(s.active().shapes[0].xywh, original);
        let _ = s.update_ui(Msg::Redo);
        assert_eq!(s.active().shapes[0].xywh, final_rect);
        let _ = s.update_ui(Msg::CanvasSelection(Some(0)));
        let _ = s.update_ui(Msg::RemoveText);
        assert!(s.active().shapes.is_empty());
        let _ = s.update_ui(Msg::Undo);
        assert_eq!(s.active().shapes[0].text, "中");
    }
}
