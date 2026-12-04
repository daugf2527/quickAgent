//! Embedded in-window PDF Studio (`.pdf`) state, powered in-process by `rust_pdf`.

use iced::widget::image;
use rust_pdf::{
    annotate::{self, Annotation, Mark},
    inspect::{self, Outline},
    transform::{self, PageOp},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfNavTab {
    #[default]
    Pages,
    Files,
    Outline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfInspectorTab {
    #[default]
    Annotate,
    Search,
    Organize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfAnnotKind {
    #[default]
    TextNote,
    Highlight,
    BoxFrame,
}

impl PdfAnnotKind {
    pub const ALL: [Self; 3] = [Self::TextNote, Self::Highlight, Self::BoxFrame];
}

impl std::fmt::Display for PdfAnnotKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TextNote => write!(f, "文字批注"),
            Self::Highlight => write!(f, "重点高亮"),
            Self::BoxFrame => write!(f, "框选标注"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfAnnotZone {
    #[default]
    Top,
    Middle,
    Bottom,
}

impl PdfAnnotZone {
    pub const ALL: [Self; 3] = [Self::Top, Self::Middle, Self::Bottom];
}

impl std::fmt::Display for PdfAnnotZone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Top => write!(f, "页面上方"),
            Self::Middle => write!(f, "页面中部"),
            Self::Bottom => write!(f, "页面下方"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PdfFileEntry {
    pub name: String,
    pub rel_path: String,
    pub abs_path: String,
}

#[derive(Debug, Clone)]
pub struct PdfOutlineEntry {
    pub title: String,
    pub page: Option<u32>,
    pub depth: usize,
}

#[derive(Debug, Clone)]
pub struct PdfPageData {
    pub page_num: u32,
    pub width_pt: f32,
    pub height_pt: f32,
    pub rotation: i64,
    pub text: String,
    pub image_handle: Option<image::Handle>,
    pub thumb_handle: Option<image::Handle>,
}

#[derive(Debug, Clone)]
pub struct PdfSearchHit {
    pub page: u32,
    pub excerpt: String,
}

#[derive(Debug, Clone)]
pub struct PdfReadingNote {
    pub id: u64,
    pub page: u32,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct LoadedPdfPayload {
    pub path: Option<String>,
    pub bytes: Vec<u8>,
    pub title: String,
    pub author: String,
    pub pages: Vec<PdfPageData>,
    pub outline: Vec<PdfOutlineEntry>,
    pub render_notice: Option<String>,
}

#[derive(Debug, Clone)]
pub enum PdfMessage {
    Enter(Option<String>),
    RefreshFiles,
    FilesLoaded(Vec<PdfFileEntry>),
    OpenFile(String),
    LoadSample,
    DocumentLoaded(Result<LoadedPdfPayload, String>),
    PagesRendered(u64, Result<Vec<(u32, Vec<u8>)>, String>, bool),
    ToggleSidebar,
    SetNavTab(PdfNavTab),
    ToggleInspector,
    SetInspectorTab(PdfInspectorTab),
    FileSearchChanged(String),
    GoToPage(usize),
    PrevPage,
    NextPage,
    PageInputChanged(String),
    JumpToPageInput,
    SetZoom(u16),
    ToggleTextDrawer,
    CopyPageText,
    SearchQueryChanged(String),
    ToggleSearchCase,
    RunSearch,
    SetAnnotKind(PdfAnnotKind),
    SetAnnotZone(PdfAnnotZone),
    AnnotTextChanged(String),
    ApplyPdfAnnotation,
    NoteDraftChanged(String),
    AddReadingNote,
    RemoveReadingNote(u64),
    RotateCurrentPage(i64),
    MoveCurrentPage(isize),
    DeleteCurrentPage,
    SplitRangeChanged(String),
    SplitOutputChanged(String),
    RunSplitExport,
    MergeFilesChanged(String),
    AppendMergeFile(String),
    MergeOutputChanged(String),
    RunMergeExport,
    Undo,
    Redo,
    Save,
    Saved(Result<String, String>),
    RevealFile,
}

const MAX_UNDO: usize = 20;

pub struct PdfStudioState {
    pub file_path: Option<String>,
    pub pdf_bytes: Vec<u8>,
    pub revision: u64,
    pub title: String,
    pub author: String,
    pub pages: Vec<PdfPageData>,
    pub outline: Vec<PdfOutlineEntry>,
    pub current_page: usize, // 1-based
    pub page_input: String,
    pub zoom_pct: u16,
    pub show_text_drawer: bool,
    pub dirty: bool,
    pub loading: bool,
    pub saving: bool,
    pub sidebar_open: bool,
    pub nav_tab: PdfNavTab,
    pub inspector_open: bool,
    pub inspector_tab: PdfInspectorTab,
    pub files: Vec<PdfFileEntry>,
    pub file_search: String,
    pub search_query: String,
    pub search_case_sensitive: bool,
    pub search_hits: Vec<PdfSearchHit>,
    pub annot_kind: PdfAnnotKind,
    pub annot_zone: PdfAnnotZone,
    pub annot_text: String,
    pub note_draft: String,
    pub notes: Vec<PdfReadingNote>,
    next_note_id: u64,
    pub split_range: String,
    pub split_output: String,
    pub merge_files: String,
    pub merge_output: String,
    pub undo_stack: Vec<Vec<u8>>,
    pub redo_stack: Vec<Vec<u8>>,
    pub render_fallback_reason: Option<String>,
    pub notice: Option<String>,
    pub error: Option<String>,
}

impl Default for PdfStudioState {
    fn default() -> Self {
        let mut s = Self {
            file_path: None,
            pdf_bytes: Vec::new(),
            revision: 1,
            title: "QuickAgent 示例 PDF.pdf".into(),
            author: "QuickAgent".into(),
            pages: Vec::new(),
            outline: Vec::new(),
            current_page: 1,
            page_input: "1".into(),
            zoom_pct: 100,
            show_text_drawer: false,
            dirty: false,
            loading: false,
            saving: false,
            sidebar_open: true,
            nav_tab: PdfNavTab::Pages,
            inspector_open: true,
            inspector_tab: PdfInspectorTab::Annotate,
            files: Vec::new(),
            file_search: String::new(),
            search_query: String::new(),
            search_case_sensitive: false,
            search_hits: Vec::new(),
            annot_kind: PdfAnnotKind::TextNote,
            annot_zone: PdfAnnotZone::Top,
            annot_text: String::new(),
            note_draft: String::new(),
            notes: Vec::new(),
            next_note_id: 1,
            split_range: "1-2".into(),
            split_output: "exports/split.pdf".into(),
            merge_files: String::new(),
            merge_output: "exports/merged.pdf".into(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            render_fallback_reason: None,
            notice: None,
            error: None,
        };
        if let Ok(bytes) = rust_pdf::sample::generate()
            && let Ok(payload) = inspect_pdf_bytes(None, bytes, false)
        {
            s.apply_loaded(payload, false);
        }
        s
    }
}

impl PdfStudioState {
    pub fn apply_loaded(&mut self, payload: LoadedPdfPayload, keep_dirty: bool) {
        self.revision += 1;
        self.file_path = payload.path;
        self.pdf_bytes = payload.bytes;
        self.title = payload.title;
        self.author = payload.author;
        self.pages = payload.pages;
        self.outline = payload.outline;
        self.current_page = self.current_page.clamp(1, self.pages.len().max(1));
        self.page_input = self.current_page.to_string();
        self.loading = false;
        self.saving = false;
        self.error = None;
        self.render_fallback_reason = payload.render_notice;
        if !keep_dirty {
            self.dirty = false;
            self.undo_stack.clear();
            self.redo_stack.clear();
            self.search_hits.clear();
        }
    }

    pub fn current_page_data(&self) -> Option<&PdfPageData> {
        self.pages.get(self.current_page.saturating_sub(1))
    }

    pub fn push_undo(&mut self) {
        if self.pdf_bytes.is_empty() {
            return;
        }
        self.undo_stack.push(self.pdf_bytes.clone());
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn add_reading_note(&mut self, text: String) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }
        let id = self.next_note_id;
        self.next_note_id += 1;
        self.notes.push(PdfReadingNote {
            id,
            page: self.current_page as u32,
            text: trimmed.to_owned(),
        });
    }

    pub fn run_search(&mut self) -> Result<usize, String> {
        let q = self.search_query.trim().to_owned();
        if q.is_empty() {
            self.search_hits.clear();
            return Ok(0);
        }
        let doc = rust_pdf::load(&self.pdf_bytes).map_err(|e| format!("解析 PDF 失败：{e}"))?;
        let res = inspect::search(&doc, &q, self.search_case_sensitive, 1, 0, 80)
            .map_err(|e| format!("全文检索失败：{e}"))?;
        self.search_hits = res
            .matches
            .into_iter()
            .map(|m| PdfSearchHit {
                page: m.page,
                excerpt: m.excerpt,
            })
            .collect();
        Ok(self.search_hits.len())
    }
}

fn flatten_outline(items: &[Outline], depth: usize, out: &mut Vec<PdfOutlineEntry>) {
    for item in items {
        out.push(PdfOutlineEntry {
            title: item.title.clone(),
            page: item.page,
            depth,
        });
        flatten_outline(&item.children, depth + 1, out);
    }
}

/// Inspect PDF bytes in-process (`rust_pdf::load`, `inspect::inspect`, `inspect::read_pages`)
/// and optionally render the first pages via `rust_pdf::render::pages` when poppler is available.
pub fn inspect_pdf_bytes(
    path: Option<String>,
    bytes: Vec<u8>,
    render_first_page: bool,
) -> Result<LoadedPdfPayload, String> {
    let doc = rust_pdf::load(&bytes).map_err(|e| format!("无法打开 PDF：{e}"))?;
    let info = inspect::inspect(&doc);
    let reading = inspect::read_pages(&doc, 1, None, 0, 30_000).ok();
    let mut text_by_page = std::collections::BTreeMap::new();
    if let Some(r) = reading {
        for tp in r.pages {
            text_by_page.insert(tp.page, tp.text);
        }
    }
    let mut outline = Vec::new();
    flatten_outline(&info.outline, 0, &mut outline);

    let mut pages: Vec<PdfPageData> = info
        .pages
        .into_iter()
        .map(|pg| PdfPageData {
            page_num: pg.page,
            width_pt: pg.width,
            height_pt: pg.height,
            rotation: pg.rotation,
            text: text_by_page.remove(&pg.page).unwrap_or_default(),
            image_handle: None,
            thumb_handle: None,
        })
        .collect();

    let mut render_notice = None;
    if render_first_page && !pages.is_empty() {
        let initial_pages: Vec<u32> = (1..=pages.len().min(3) as u32).collect();
        match rust_pdf::render::pages(&bytes, &initial_pages, 130) {
            Ok(rendered) => {
                for (pno, png) in rendered {
                    if let Some(slot) = pages.get_mut(pno.saturating_sub(1) as usize) {
                        let handle = image::Handle::from_bytes(png);
                        slot.image_handle = Some(handle.clone());
                        slot.thumb_handle = Some(handle);
                    }
                }
            }
            Err(err) => {
                render_notice = Some(format!(
                    "当前环境未启用位图渲染（{err}），已自动切换为纯文本阅读模式"
                ));
            }
        }
    }

    let fallback_title = path
        .as_deref()
        .map(crate::kernel::workspace_basename)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "未命名.pdf".into());
    let title = info
        .title
        .filter(|t| !t.trim().is_empty())
        .unwrap_or(fallback_title);
    let author = info.author.unwrap_or_default();

    Ok(LoadedPdfPayload {
        path,
        bytes,
        title,
        author,
        pages,
        outline,
        render_notice,
    })
}

pub fn bake_annotation_into_pdf(
    bytes: &[u8],
    page: u32,
    width_pt: f32,
    height_pt: f32,
    kind: PdfAnnotKind,
    zone: PdfAnnotZone,
    note_text: &str,
) -> Result<Vec<u8>, String> {
    let mut doc = rust_pdf::load(bytes).map_err(|e| format!("加载 PDF 失败：{e}"))?;
    let y = match zone {
        PdfAnnotZone::Top => (height_pt - 92.0).max(40.0),
        PdfAnnotZone::Middle => (height_pt * 0.50).max(40.0),
        PdfAnnotZone::Bottom => 72.0f32.min(height_pt * 0.35),
    };
    let rect_w = (width_pt - 110.0).max(120.0);
    let mark = match kind {
        PdfAnnotKind::TextNote => {
            let trimmed = note_text.trim();
            if trimmed.is_empty() {
                return Err("请输入批注文字内容".into());
            }
            Mark::Text {
                at: [56.0, y],
                text: trimmed.to_owned(),
                size: 14.0,
            }
        }
        PdfAnnotKind::Highlight => Mark::Highlight {
            rect: [54.0, y - 6.0, rect_w, 26.0],
        },
        PdfAnnotKind::BoxFrame => Mark::Box {
            rect: [52.0, y - 10.0, rect_w, 42.0],
        },
    };
    annotate::add(&mut doc, &[Annotation { page, mark }])
        .map_err(|e| format!("写入 PDF 批注失败：{e}"))?;
    rust_pdf::save(doc).map_err(|e| format!("保存批注后 PDF 失败：{e}"))
}

pub fn apply_page_ops_to_pdf(bytes: &[u8], ops: &[PageOp]) -> Result<Vec<u8>, String> {
    let mut doc = rust_pdf::load(bytes).map_err(|e| format!("加载 PDF 失败：{e}"))?;
    transform::modify(&mut doc, ops).map_err(|e| format!("调整页面失败：{e}"))?;
    rust_pdf::save(doc).map_err(|e| format!("编码 PDF 失败：{e}"))
}

/// Cross-platform relative path normalizer for exported `.pdf` files.
pub fn normalize_new_pdf_relpath(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().replace('\\', "/");
    let stripped = trimmed.trim_start_matches("./");
    if stripped.is_empty() {
        return Err("请输入输出 PDF 路径（例如 exports/output.pdf）".into());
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
    if lower.ends_with(".pdf") {
        Ok(stripped.to_owned())
    } else {
        Ok(format!("{stripped}.pdf"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pdf_sample_inspects_searches_rotates_and_annotates_in_process() {
        let raw = rust_pdf::sample::generate().expect("generate sample pdf");
        let payload = inspect_pdf_bytes(None, raw, false).expect("inspect sample pdf");
        assert!(payload.pages.len() >= 2);
        let mut st = PdfStudioState::default();
        st.apply_loaded(payload, false);

        // Rotate page 1 by 90 deg via rust_pdf::transform::modify
        let ops: Vec<PageOp> = st
            .pages
            .iter()
            .map(|p| PageOp {
                page: p.page_num,
                rotation: if p.page_num == 1 { 90 } else { 0 },
            })
            .collect();
        let rotated = apply_page_ops_to_pdf(&st.pdf_bytes, &ops).expect("rotate page 1");
        let p2 = inspect_pdf_bytes(None, rotated, false).expect("re-inspect rotated");
        assert_eq!(p2.pages[0].rotation, 90);

        // Bake a highlight annotation directly into PDF bytes
        let annotated = bake_annotation_into_pdf(
            &p2.bytes,
            1,
            p2.pages[0].width_pt,
            p2.pages[0].height_pt,
            PdfAnnotKind::Highlight,
            PdfAnnotZone::Top,
            "",
        )
        .expect("bake highlight");
        assert!(annotated.len() > p2.bytes.len());
    }

    #[test]
    fn normalize_new_pdf_relpath_enforces_cross_platform_bounds() {
        assert_eq!(
            normalize_new_pdf_relpath("exports\\q4-part1"),
            Ok("exports/q4-part1.pdf".into())
        );
        assert_eq!(
            normalize_new_pdf_relpath("merged.PDF"),
            Ok("merged.PDF".into())
        );
        assert!(normalize_new_pdf_relpath("../bad.pdf").is_err());
        assert!(normalize_new_pdf_relpath("C:\\out\\bad.pdf").is_err());
        assert!(normalize_new_pdf_relpath("/tmp/bad.pdf").is_err());
    }
}
