//! Embedded Vector + UI + Tiled-Raster Design Studio state (`.svg` / `.qdesign`).
//! Borrows Krita's layer-tree & tiled-bitmap model + Illustrator's Bezier SVG tools.

use iced::widget::image;
use rust_design::{
    ArtboardPreset, BezierPoint, BlendMode, BrushPresetId, BrushSettings, DesignDocument,
    DesignNode, DesignTemplate, NodeKind, Paint, Rgba8, StrokeStyle, TextAlign, TiledBitmap,
    export_svg, smooth_freehand_to_bezier,
};
use std::collections::HashMap;

pub const DESIGN_MAX_HISTORY: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesignTool {
    #[default]
    Select,
    DirectSelect,
    Crop,
    Pen,
    Pencil,
    Rect,
    Ellipse,
    Line,
    Text,
    Brush,
    Eraser,
    Hand,
}

impl DesignTool {
    pub const ALL: [Self; 12] = [
        Self::Select,
        Self::DirectSelect,
        Self::Crop,
        Self::Pen,
        Self::Pencil,
        Self::Rect,
        Self::Ellipse,
        Self::Line,
        Self::Text,
        Self::Brush,
        Self::Eraser,
        Self::Hand,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Select => "选择",
            Self::DirectSelect => "锚点",
            Self::Crop => "裁剪",
            Self::Pen => "钢笔",
            Self::Pencil => "铅笔",
            Self::Rect => "矩形",
            Self::Ellipse => "椭圆",
            Self::Line => "直线",
            Self::Text => "文字",
            Self::Brush => "画笔",
            Self::Eraser => "橡皮",
            Self::Hand => "抓手",
        }
    }

    pub fn shortcut(self) -> &'static str {
        match self {
            Self::Select => "V",
            Self::DirectSelect => "A",
            Self::Crop => "C",
            Self::Pen => "P",
            Self::Pencil => "N",
            Self::Rect => "R",
            Self::Ellipse => "O",
            Self::Line => "L",
            Self::Text => "T",
            Self::Brush => "B",
            Self::Eraser => "E",
            Self::Hand => "H",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesignLeftTab {
    #[default]
    Layers,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesignInspectorTab {
    #[default]
    Properties,
    Brushes,
    SvgSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesignAlign {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BezierHandleKind {
    Anchor,
    In,
    Out,
}

#[derive(Debug, Clone)]
pub struct DesignFileEntry {
    pub path: String,
    pub rel_path: String,
    pub name: String,
    pub ext: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoAdjField {
    Exposure,
    Contrast,
    Highlights,
    Shadows,
    Temperature,
    Saturation,
    Clarity,
    Sharpen,
    Vignette,
}

#[derive(Debug, Clone)]
pub enum DesignMessage {
    Enter(Option<String>),
    Exit,
    RefreshFiles,
    FilesScanned(Vec<DesignFileEntry>),
    FilterChanged(String),
    SetLeftTab(DesignLeftTab),
    ToggleLeftPanel,
    ToggleInspector,
    SetInspectorTab(DesignInspectorTab),

    // Document lifecycle
    OpenFile(String),
    Loaded(Result<(String, DesignDocument), String>),
    LoadTemplate(DesignTemplate),
    NewFilePathChanged(String),
    CreateNewFile,
    Save,
    Saved(Result<String, String>),
    ExportPng(f32),
    ExportSvgDownload,
    ApplySvgSource,
    SvgSourceChanged(String),
    CopySvgSource,

    // Viewport & Tool
    SelectTool(DesignTool),
    ZoomIn,
    ZoomOut,
    ZoomReset,
    PanDelta(f32, f32),
    SetArtboardPreset(ArtboardPreset),
    ArtboardBgHexChanged(String),
    ApplyArtboardBg(Rgba8),

    // Layer operations & multi-selection
    SelectNode(Option<String>),
    ToggleSelectNode(String),
    SetMultiSelection(Vec<String>),
    SelectAllLayers,
    AddRect,
    AddEllipse,
    AddText,
    AddRasterLayer,
    DuplicateSelected,
    DeleteSelected,
    CopySelected,
    PasteClipboard,
    MoveLayerUp(String),
    MoveLayerDown(String),
    BringToFront,
    SendToBack,
    BringForward,
    SendBackward,
    ToggleVisible(String),
    ToggleLocked(String),
    ToggleClippingMask(String),
    RenameSelected(String),

    // Canvas interactions (artboard coordinates)
    CreateShapeFromDrag {
        tool: DesignTool,
        start: [f32; 2],
        end: [f32; 2],
    },
    MoveNode {
        id: String,
        dx: f32,
        dy: f32,
        commit_undo: bool,
    },
    MoveSelectedNodes {
        dx: f32,
        dy: f32,
        commit_undo: bool,
    },
    AltCloneSelectedAndMove {
        dx: f32,
        dy: f32,
    },
    ResizeNode {
        id: String,
        bounds: [f32; 4],
        commit_undo: bool,
    },
    ResizeSelectedGroup {
        orig_union: [f32; 4],
        new_union: [f32; 4],
        snapshots: Vec<(String, [f32; 4])>,
        commit_undo: bool,
    },
    NudgeSelected {
        dx: f32,
        dy: f32,
    },
    FlipSelectedHorizontal,
    FlipSelectedVertical,
    DistributeSelected {
        horizontal: bool,
    },
    StartLayerCrop,
    UpdateCropDraft([f32; 4]),
    ApplyCropDraft,
    CancelCropDraft,
    ClearLayerCrop(String),
    ToggleLockAspectRatio,
    UpdateBezierPoint {
        id: String,
        index: usize,
        handle: BezierHandleKind,
        pos: [f32; 2],
        break_tangent: bool,
        commit_undo: bool,
    },
    PenAddPoint {
        anchor: [f32; 2],
        handle_in: Option<[f32; 2]>,
        handle_out: Option<[f32; 2]>,
    },
    PenCutLastHandleOut,
    InsertBezierPoint {
        id: String,
        seg_index: usize,
        t: f32,
    },
    DeleteBezierPoint {
        id: String,
        index: usize,
    },
    SelectBezierAnchor(Option<(String, usize)>),
    BendBezierSegment {
        id: String,
        seg_index: usize,
        t: f32,
        delta: [f32; 2],
        commit_undo: bool,
    },
    PenFinish {
        closed: bool,
    },
    PenCancel,
    CommitPencilStroke(Vec<[f32; 2]>),
    CommitRasterStroke {
        points: Vec<[f32; 2]>,
        erase: bool,
    },

    // Property inspector
    SetFillColor(Rgba8),
    SetFillNone,
    ToggleLinearGradient,
    FillHexChanged(String),
    ApplyFillHex,
    SetStrokeColor(Rgba8),
    SetStrokeNone,
    StrokeHexChanged(String),
    ApplyStrokeHex,
    AdjustStrokeWidth(f32),
    ToggleStrokeDashed,
    AdjustCornerRadius(f32),
    AdjustOpacity(f32),
    SetBlendMode(BlendMode),
    SetTextContent(String),
    AdjustFontSize(f32),
    ToggleTextBold,
    SetTextAlign(TextAlign),
    AlignSelected(DesignAlign),

    // Brush settings & Krita/Photoshop brush library
    SelectBrushPreset(BrushPresetId),
    LoadBrushLibrary,
    BrushLibraryLoaded(Vec<rust_design::ImportedBrush>),
    ImportBrushPack,
    BrushPackImported(Result<(usize, Vec<rust_design::ImportedBrush>), String>),
    SelectImportedBrush(String),
    SetBrushColor(Rgba8),
    SetBrushRadius(f32),
    SetBrushHardness(f32),
    SetBrushOpacity(f32),
    SetBrushSpacing(f32),
    SetBrushRoundness(f32),
    SetBrushAngle(f32),
    SetBrushGrain(f32),
    SetBrushScatter(f32),
    ToggleBrushTaper,
    AdjustBrushRadius(f32),
    AdjustBrushHardness(f32),

    // Direct slider & HSV color wheel controls
    SetHsv { h: f32, s: f32, v: f32 },
    SwapFillStroke,
    SetOpacity(f32),
    SetStrokeWidth(f32),
    SetCornerRadius(f32),
    ToggleRulers,
    ToggleGrid,
    ToggleSnap,

    // Pure-Rust PS Photo Editing UI
    PickPhotoFile,
    PhotoFilesPicked(Vec<String>),
    CropAspect(&'static str),
    ExtractSubjectLayer,
    ApplyColorGradePreset(&'static str),
    ApplyFrequencySeparation { radius: u32, strength: f32 },
    ApplyKeystoneStep { vertical: f32, horizontal: f32 },
    SetPhotoAdjustment(PhotoAdjField, f32),
    ResetPhotoAdjustments,

    // History & AI stroke reveal / replay animation
    Undo,
    Redo,
    DismissNotice,
    ReplayDrawing,
    RevealTick,
    SkipReveal,

    // Interactive AI Drawing Coach (demo / ghost trace / red-pen critique / homework submit)
    CoachToggleDemo,
    CoachToggleGhost,
    CoachToggleCritique,
    CoachSubmitHomework,
    CoachStartQuickLesson,
    CoachDismiss,
    CoachSynced {
        path: String,
        doc: DesignDocument,
        action: String,
        step_title: String,
        instruction: String,
        demo_layer_name: String,
        practice_layer_name: String,
        critique_layer_name: String,
        recommended_tool: Option<DesignTool>,
        recommended_preset: Option<BrushPresetId>,
        recommended_color: Option<Rgba8>,
        recommended_radius: Option<f32>,
    },

    // Live AI studio-actions bridge
    ActionPoll(Result<serde_json::Value, String>),
    AiSyncedReload {
        path: String,
        doc: DesignDocument,
        layer_id: Option<String>,
        tool: Option<DesignTool>,
        zoom: Option<f32>,
        inspector_tab: Option<DesignInspectorTab>,
        show_left_panel: Option<bool>,
        show_inspector: Option<bool>,
        source_tool: String,
        message: Option<String>,
        bitmap_strokes: Vec<AnimatedBitmapStroke>,
    },
}

#[derive(Debug, Clone)]
pub struct AnimatedBitmapStroke {
    pub points: Vec<[f32; 2]>,
    pub color: Rgba8,
    pub radius: f32,
    pub opacity: f32,
    pub smudge: bool,
    pub erase: bool,
}

#[derive(Debug, Clone)]
pub struct DesignCoachState {
    pub active: bool,
    pub phase: String,
    pub step_title: String,
    pub instruction: String,
    pub demo_layer_name: String,
    pub practice_layer_name: String,
    pub critique_layer_name: String,
}

impl Default for DesignCoachState {
    fn default() -> Self {
        Self {
            active: false,
            phase: String::new(),
            step_title: String::new(),
            instruction: String::new(),
            demo_layer_name: "AI 示范层".into(),
            practice_layer_name: "学员练习层".into(),
            critique_layer_name: "AI 红笔批注层".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CachedRasterTexture {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub handle: image::Handle,
}

#[derive(Debug, Clone)]
pub struct DesignRevealAnim {
    pub visible_layers: usize,
    pub layer_progress: f32,
    pub target_layers: usize,
    pub seconds_per_layer: f32,
    pub is_replay: bool,
    pub last_tick: std::time::Instant,
    /// Optional bitmap brush strokes painted by AI (e.g. charcoal/smudge demo)
    /// played smoothly with the live glowing pen tip on top of the canvas.
    pub bitmap_strokes: Vec<AnimatedBitmapStroke>,
    pub bitmap_stroke_idx: usize,
    pub bitmap_stroke_progress: f32,
}

impl DesignRevealAnim {
    pub fn start(from_layer: usize, target_layers: usize, is_replay: bool) -> Option<Self> {
        let clamped_from = from_layer.min(target_layers);
        let delta = target_layers.saturating_sub(clamped_from);
        if delta == 0 {
            return None;
        }
        let seconds_per_layer = Self::pace_for(delta, is_replay);
        Some(Self {
            visible_layers: clamped_from,
            layer_progress: 0.0,
            target_layers,
            seconds_per_layer,
            is_replay,
            last_tick: std::time::Instant::now(),
            bitmap_strokes: Vec::new(),
            bitmap_stroke_idx: 0,
            bitmap_stroke_progress: 0.0,
        })
    }

    pub fn start_bitmap_strokes(total_layers: usize, strokes: Vec<AnimatedBitmapStroke>) -> Option<Self> {
        if strokes.is_empty() {
            return None;
        }
        let seconds_per_layer = (2.6 / strokes.len() as f32).clamp(0.08, 0.36);
        Some(Self {
            visible_layers: total_layers,
            layer_progress: 1.0,
            target_layers: total_layers,
            seconds_per_layer,
            is_replay: false,
            last_tick: std::time::Instant::now(),
            bitmap_strokes: strokes,
            bitmap_stroke_idx: 0,
            bitmap_stroke_progress: 0.0,
        })
    }

    pub fn extend_to(&mut self, new_target: usize) {
        self.target_layers = new_target;
        self.visible_layers = self.visible_layers.min(new_target);
        let remaining = new_target.saturating_sub(self.visible_layers).max(1);
        self.seconds_per_layer = Self::pace_for(remaining, self.is_replay);
    }

    fn pace_for(delta: usize, is_replay: bool) -> f32 {
        if is_replay {
            if delta <= 12 {
                0.15
            } else if delta <= 40 {
                (3.6 / delta as f32).clamp(0.06, 0.14)
            } else {
                (6.0 / delta as f32).clamp(0.018, 0.075)
            }
        } else if delta <= 6 {
            0.13
        } else if delta <= 30 {
            (2.2 / delta as f32).clamp(0.055, 0.13)
        } else {
            (3.2 / delta as f32).clamp(0.022, 0.065)
        }
    }

    /// Advance using elapsed wall-clock seconds (`dt`). Returns `true` when finished.
    pub fn advance(&mut self, dt_secs: f32) -> bool {
        let dt = dt_secs.clamp(0.001, 0.085);
        if !self.bitmap_strokes.is_empty() {
            let step = dt / self.seconds_per_layer.max(0.04);
            self.bitmap_stroke_progress += step;
            while self.bitmap_stroke_progress >= 1.0
                && self.bitmap_stroke_idx < self.bitmap_strokes.len()
            {
                self.bitmap_stroke_progress -= 1.0;
                self.bitmap_stroke_idx += 1;
            }
            return self.bitmap_stroke_idx >= self.bitmap_strokes.len();
        }
        let step = dt / self.seconds_per_layer.max(0.008);
        self.layer_progress += step;
        while self.layer_progress >= 1.0 && self.visible_layers < self.target_layers {
            self.layer_progress -= 1.0;
            self.visible_layers += 1;
        }
        if self.visible_layers >= self.target_layers {
            self.visible_layers = self.target_layers;
            self.layer_progress = 1.0;
            true
        } else {
            false
        }
    }
}

pub struct DesignStudioState {
    pub doc: DesignDocument,
    pub current_path: Option<String>,
    pub dirty: bool,
    pub loading: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub notice: Option<String>,

    // Navigation & files
    pub files: Vec<DesignFileEntry>,
    pub filter: String,
    pub new_file_path: String,
    pub left_tab: DesignLeftTab,
    pub show_left_panel: bool,
    pub show_inspector: bool,
    pub inspector_tab: DesignInspectorTab,

    // Interactive editor state
    pub tool: DesignTool,
    pub selected_id: Option<String>,
    pub selected_ids: Vec<String>,
    pub selected_anchor: Option<(String, usize)>,
    pub clipboard: Vec<DesignNode>,
    pub crop_rect_draft: Option<[f32; 4]>,
    pub lock_aspect_ratio: bool,
    pub zoom: f32,
    pub pan: [f32; 2],
    pub pen_draft: Vec<BezierPoint>,
    pub brush: BrushSettings,
    pub brush_color: Rgba8,
    pub brush_radius: f32,
    pub brush_hardness: f32,
    pub hsv: [f32; 3],
    pub active_fill: Rgba8,
    pub active_stroke: Rgba8,
    pub active_stroke_width: f32,
    pub show_rulers: bool,
    pub show_grid: bool,
    pub snap_enabled: bool,

    // Property inputs & synced SVG source
    pub fill_hex_input: String,
    pub stroke_hex_input: String,
    pub artboard_bg_input: String,
    pub svg_source_draft: String,

    // Cached textures & history
    pub raster_textures: HashMap<String, CachedRasterTexture>,
    pub undo_stack: Vec<DesignDocument>,
    pub redo_stack: Vec<DesignDocument>,
    pub canvas_revision: u64,

    // Live AI studio-actions poll cursor, reveal animation, drawing coach & imported brush library
    pub action_seq: u64,
    pub action_polling: bool,
    pub reveal_anim: Option<DesignRevealAnim>,
    pub coach: DesignCoachState,
    pub imported_brushes: Vec<rust_design::ImportedBrush>,
    pub active_imported_brush_id: Option<String>,
    pub brushes_loaded: bool,
}

impl Default for DesignStudioState {
    fn default() -> Self {
        let doc = DesignDocument::from_template(DesignTemplate::VectorLeafIcon);
        let selected_id = doc.layers.get(2).map(|n| n.id.clone());
        let selected_ids = selected_id.iter().cloned().collect();
        let svg_source_draft = export_svg(&doc);
        let bg_hex = doc.artboard.background.to_hex();
        let mut st = Self {
            doc,
            current_path: None,
            dirty: false,
            loading: false,
            saving: false,
            error: None,
            notice: None,
            files: Vec::new(),
            filter: String::new(),
            new_file_path: "artwork.svg".into(),
            left_tab: DesignLeftTab::Layers,
            show_left_panel: true,
            show_inspector: true,
            inspector_tab: DesignInspectorTab::Properties,
            tool: DesignTool::Select,
            selected_id,
            selected_ids,
            selected_anchor: None,
            clipboard: Vec::new(),
            crop_rect_draft: None,
            lock_aspect_ratio: false,
            zoom: 1.0,
            pan: [0.0, 0.0],
            pen_draft: Vec::new(),
            brush: BrushPresetId::InkPen.default_settings(),
            brush_color: Rgba8::rgb(0x1D, 0x9E, 0x75),
            brush_radius: 4.5,
            brush_hardness: 0.92,
            hsv: rgb_to_hsv(Rgba8::rgb(0x1D, 0x9E, 0x75)),
            active_fill: Rgba8::rgb(0x1D, 0x9E, 0x75),
            active_stroke: Rgba8::rgb(0x11, 0x18, 0x27),
            active_stroke_width: 2.5,
            show_rulers: true,
            show_grid: false,
            snap_enabled: true,
            fill_hex_input: "#FFFFFF".into(),
            stroke_hex_input: "#D1FAE5".into(),
            artboard_bg_input: bg_hex,
            svg_source_draft,
            raster_textures: HashMap::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            canvas_revision: 1,
            action_seq: 0,
            action_polling: false,
            reveal_anim: None,
            coach: DesignCoachState::default(),
            imported_brushes: Vec::new(),
            active_imported_brush_id: None,
            brushes_loaded: false,
        };
        st.sync_inspector_inputs();
        st.rebuild_raster_textures();
        st
    }
}

impl DesignStudioState {
    pub fn push_undo(&mut self) {
        self.undo_stack.push(self.doc.clone());
        if self.undo_stack.len() > DESIGN_MAX_HISTORY {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.dirty = true;
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(std::mem::replace(&mut self.doc, prev));
        self.dirty = true;
        self.pen_draft.clear();
        self.selected_anchor = None;
        self.ensure_valid_selection();
        self.mark_changed(true);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(std::mem::replace(&mut self.doc, next));
        self.dirty = true;
        self.pen_draft.clear();
        self.selected_anchor = None;
        self.ensure_valid_selection();
        self.mark_changed(true);
        true
    }

    pub fn mark_changed(&mut self, rebuild_rasters: bool) {
        self.canvas_revision = self.canvas_revision.wrapping_add(1);
        self.svg_source_draft = export_svg(&self.doc);
        self.sync_inspector_inputs();
        if rebuild_rasters {
            self.rebuild_raster_textures();
        }
    }

    pub fn apply_document(&mut self, path: Option<String>, doc: DesignDocument) {
        self.doc = doc;
        self.current_path = path;
        self.dirty = false;
        self.error = None;
        self.reveal_anim = None;
        self.pen_draft.clear();
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selected_id = self.doc.layers.last().map(|n| n.id.clone());
        self.selected_ids = self.selected_id.iter().cloned().collect();
        self.crop_rect_draft = None;
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
        self.artboard_bg_input = self.doc.artboard.background.to_hex();
        self.mark_changed(true);
    }

    pub fn set_single_selection(&mut self, id: Option<String>) {
        self.selected_id = id.clone();
        self.selected_ids = id.into_iter().collect();
        self.sync_inspector_inputs();
    }

    pub fn set_multi_selection(&mut self, ids: Vec<String>) {
        let mut unique = Vec::new();
        for id in ids {
            if self.doc.find_node(&id).is_some() && !unique.contains(&id) {
                unique.push(id);
            }
        }
        self.selected_id = unique.last().cloned();
        self.selected_ids = unique;
        self.sync_inspector_inputs();
    }

    pub fn toggle_selection(&mut self, id: String) {
        if self.doc.find_node(&id).is_none() {
            return;
        }
        if let Some(pos) = self.selected_ids.iter().position(|x| x == &id) {
            self.selected_ids.remove(pos);
        } else {
            self.selected_ids.push(id);
        }
        self.selected_id = self.selected_ids.last().cloned();
        self.sync_inspector_inputs();
    }

    pub fn is_selected(&self, id: &str) -> bool {
        if self.selected_ids.is_empty() {
            self.selected_id.as_deref() == Some(id)
        } else {
            self.selected_ids.iter().any(|x| x == id)
        }
    }

    pub fn effective_selected_ids(&self) -> Vec<String> {
        if !self.selected_ids.is_empty() {
            self.selected_ids
                .iter()
                .filter(|id| self.doc.find_node(id).is_some())
                .cloned()
                .collect()
        } else {
            self.selected_id
                .iter()
                .filter(|id| self.doc.find_node(id).is_some())
                .cloned()
                .collect()
        }
    }

    pub fn selection_union_bounds(&self) -> Option<[f32; 4]> {
        let ids = self.effective_selected_ids();
        self.doc.union_bounds(&ids)
    }

    pub fn ensure_valid_selection(&mut self) {
        self.selected_ids.retain(|id| self.doc.find_node(id).is_some());
        if let Some(ref id) = self.selected_id
            && self.doc.find_node(id).is_none()
        {
            self.selected_id = self.selected_ids.last().cloned().or_else(|| {
                self.doc.layers.last().map(|n| n.id.clone())
            });
        }
        if self.selected_ids.is_empty()
            && let Some(ref id) = self.selected_id
        {
            self.selected_ids.push(id.clone());
        }
    }

    pub fn selected_node(&self) -> Option<&DesignNode> {
        let id = self.selected_id.as_deref()?;
        self.doc.find_node(id)
    }

    pub fn selected_node_mut(&mut self) -> Option<&mut DesignNode> {
        let id = self.selected_id.clone()?;
        self.doc.find_node_mut(&id)
    }

    pub fn sync_inspector_inputs(&mut self) {
        self.artboard_bg_input = self.doc.artboard.background.to_hex();
        let (fill_hex, stroke_hex) = match self.selected_node().map(|n| &n.kind) {
            Some(
                NodeKind::Rect { fill, stroke, .. }
                | NodeKind::Ellipse { fill, stroke, .. }
                | NodeKind::Path { fill, stroke, .. },
            ) => (
                fill.solid_color().map(|c| c.to_hex()),
                stroke.as_ref().map(|st| st.color.to_hex()),
            ),
            Some(NodeKind::Line { stroke, .. }) => (None, Some(stroke.color.to_hex())),
            Some(NodeKind::Text { color, .. }) => (Some(color.to_hex()), None),
            Some(NodeKind::Raster { .. } | NodeKind::Image { .. }) | None => (None, None),
        };
        if let Some(hex) = fill_hex {
            self.fill_hex_input = hex;
        }
        if let Some(hex) = stroke_hex {
            self.stroke_hex_input = hex;
        }
    }

    pub fn rebuild_raster_textures(&mut self) {
        self.raster_textures.clear();
        let ids: Vec<String> = self
            .doc
            .layers
            .iter()
            .filter(|n| n.is_raster() || n.is_image())
            .map(|n| n.id.clone())
            .collect();
        for id in ids {
            self.rebuild_single_raster_texture(&id);
        }
    }

    pub fn rebuild_single_raster_texture(&mut self, id: &str) {
        let Some(node) = self.doc.find_node(id) else {
            self.raster_textures.remove(id);
            return;
        };
        match &node.kind {
            NodeKind::Raster { bitmap } => {
                if let Some((x, y, w, h, rgba)) = bitmap.flatten_tight() {
                    self.raster_textures.insert(
                        id.to_owned(),
                        CachedRasterTexture {
                            x,
                            y,
                            width: w as f32,
                            height: h as f32,
                            handle: image::Handle::from_rgba(w, h, rgba),
                        },
                    );
                } else {
                    self.raster_textures.remove(id);
                }
            }
            NodeKind::Image {
                x,
                y,
                width,
                height,
                png_base64,
                adjustments,
                ..
            } => {
                if let Ok(raw) = rust_design::RgbaImageBuf::from_png_base64(png_base64) {
                    let graded = rust_design::apply_photo_adjustments(&raw, adjustments, None);
                    self.raster_textures.insert(
                        id.to_owned(),
                        CachedRasterTexture {
                            x: *x,
                            y: *y,
                            width: *width,
                            height: *height,
                            handle: image::Handle::from_rgba(
                                graded.width,
                                graded.height,
                                graded.data,
                            ),
                        },
                    );
                }
            }
            _ => {}
        }
    }

    /// Ensure there is an unlocked visible raster layer for brush/eraser strokes.
    pub fn ensure_active_raster_layer(&mut self) -> String {
        if let Some(id) = self.selected_id.clone()
            && let Some(node) = self.doc.find_node(&id)
            && node.is_raster()
            && !node.locked
        {
            return id;
        }
        if let Some(existing) = self
            .doc
            .layers
            .iter()
            .rev()
            .find(|n| n.is_raster() && !n.locked)
        {
            let id = existing.id.clone();
            self.selected_id = Some(id.clone());
            return id;
        }
        let count = self.doc.layers.iter().filter(|n| n.is_raster()).count() + 1;
        let node = DesignNode::new(
            format!("位图图层 {count}"),
            NodeKind::Raster {
                bitmap: TiledBitmap::new(),
            },
        );
        let id = node.id.clone();
        self.doc.layers.push(node);
        self.selected_id = Some(id.clone());
        id
    }

    pub fn commit_pencil_points(&mut self, raw: &[[f32; 2]]) {
        let points = smooth_freehand_to_bezier(raw, 2.2);
        if points.len() < 2 {
            return;
        }
        self.push_undo();
        let idx = self.doc.layers.len() + 1;
        let node = DesignNode::new(
            format!("手绘路径 {idx}"),
            NodeKind::Path {
                points,
                closed: false,
                fill: Paint::None,
                stroke: Some(StrokeStyle::new(
                    self.active_stroke,
                    self.active_stroke_width.max(2.0),
                )),
            },
        );
        let id = node.id.clone();
        self.doc.layers.push(node);
        self.selected_id = Some(id);
        self.mark_changed(false);
    }

    pub fn align_selected_to_artboard(&mut self, align: DesignAlign) {
        let aw = self.doc.artboard.width;
        let ah = self.doc.artboard.height;
        let Some(id) = self.selected_id.clone() else {
            return;
        };
        let Some(node) = self.doc.find_node(&id) else {
            return;
        };
        if node.locked {
            return;
        }
        let [x, y, w, h] = node.bounds();
        let (dx, dy) = match align {
            DesignAlign::Left => (24.0 - x, 0.0),
            DesignAlign::CenterH => ((aw - w) * 0.5 - x, 0.0),
            DesignAlign::Right => (aw - 24.0 - w - x, 0.0),
            DesignAlign::Top => (0.0, 24.0 - y),
            DesignAlign::CenterV => (0.0, (ah - h) * 0.5 - y),
            DesignAlign::Bottom => (0.0, ah - 24.0 - h - y),
        };
        if dx.abs() < 0.01 && dy.abs() < 0.01 {
            return;
        }
        self.push_undo();
        if let Some(node) = self.doc.find_node_mut(&id) {
            node.translate(dx, dy);
        }
        self.mark_changed(true);
    }

    pub fn display_title(&self) -> String {
        if let Some(path) = &self.current_path {
            crate::kernel::workspace_basename(path)
        } else {
            self.doc.artboard.name.clone()
        }
    }

    pub fn active_imported_brush(&self) -> Option<&rust_design::ImportedBrush> {
        let id = self.active_imported_brush_id.as_deref()?;
        self.imported_brushes.iter().find(|b| b.id == id)
    }

    pub fn active_brush_display_name(&self) -> String {
        if let Some(imp) = self.active_imported_brush() {
            imp.name.clone()
        } else {
            self.brush.preset.label().to_owned()
        }
    }

    pub fn apply_brush_preset(&mut self, preset: BrushPresetId) {
        self.active_imported_brush_id = None;
        let s = preset.default_settings();
        self.brush = s;
        self.brush_radius = s.radius;
        self.brush_hardness = s.hardness;
        if preset == BrushPresetId::SoftEraser {
            self.tool = DesignTool::Eraser;
        } else if self.tool == DesignTool::Eraser {
            self.tool = DesignTool::Brush;
        }
    }
}

pub fn rgb_to_hsv(c: Rgba8) -> [f32; 3] {
    let r = c.r as f32 / 255.0;
    let g = c.g as f32 / 255.0;
    let b = c.b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-5 {
        0.0
    } else if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    let s = if max < 1e-5 { 0.0 } else { d / max };
    [h, s, max]
}

pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Rgba8 {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0).floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Rgba8::rgb(
        ((r + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}
