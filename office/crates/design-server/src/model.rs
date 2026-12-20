//! Core document tree: Krita-inspired layer hierarchy + Illustrator cubic Bezier
//! vector primitives + UI artboard presets + sparse tiled raster layers.

use crate::bezier::path_bounds;
use crate::photo::PhotoAdjustments;
use crate::raster::TiledBitmap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const TRANSPARENT: Self = Self::new(0, 0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    pub const BLACK: Self = Self::rgb(17, 24, 39);

    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub fn from_hex(raw: &str) -> Option<Self> {
        let s = raw.trim().trim_start_matches('#');
        match s.len() {
            3 => {
                let r = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
                Some(Self::rgb(r, g, b))
            }
            6 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                Some(Self::rgb(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&s[0..2], 16).ok()?;
                let g = u8::from_str_radix(&s[2..4], 16).ok()?;
                let b = u8::from_str_radix(&s[4..6], 16).ok()?;
                let a = u8::from_str_radix(&s[6..8], 16).ok()?;
                Some(Self::new(r, g, b, a))
            }
            _ => None,
        }
    }

    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }

    pub fn alpha_f32(self) -> f32 {
        self.a as f32 / 255.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    ColorDodge,
    LinearDodge,
    SoftLight,
    HardLight,
    ColorBurn,
    Darken,
    Color,
    Luminosity,
}

impl BlendMode {
    pub const ALL: [Self; 12] = [
        Self::Normal,
        Self::Multiply,
        Self::Screen,
        Self::Overlay,
        Self::ColorDodge,
        Self::LinearDodge,
        Self::SoftLight,
        Self::HardLight,
        Self::ColorBurn,
        Self::Darken,
        Self::Color,
        Self::Luminosity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "正常",
            Self::Multiply => "正片叠底",
            Self::Screen => "滤色",
            Self::Overlay => "叠加",
            Self::ColorDodge => "颜色减淡",
            Self::LinearDodge => "线性减淡",
            Self::SoftLight => "柔光",
            Self::HardLight => "强光",
            Self::ColorBurn => "颜色加深",
            Self::Darken => "变暗",
            Self::Color => "颜色",
            Self::Luminosity => "明度",
        }
    }

    pub fn svg_css(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
            Self::ColorDodge => "color-dodge",
            Self::LinearDodge => "plus-lighter",
            Self::SoftLight => "soft-light",
            Self::HardLight => "hard-light",
            Self::ColorBurn => "color-burn",
            Self::Darken => "darken",
            Self::Color => "color",
            Self::Luminosity => "luminosity",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Rgba8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Paint {
    None,
    Solid { color: Rgba8 },
    LinearGradient {
        /// Normalized 0..1 coordinates within the shape bounding box.
        start: [f32; 2],
        end: [f32; 2],
        from: Rgba8,
        to: Rgba8,
    },
    MultiLinearGradient {
        start: [f32; 2],
        end: [f32; 2],
        stops: Vec<GradientStop>,
    },
    RadialGradient {
        /// Normalized 0..1 center in objectBoundingBox space (default `[0.5, 0.5]`).
        center: [f32; 2],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focal: Option<[f32; 2]>,
        /// Normalized radius in objectBoundingBox space (default `0.5`).
        radius: f32,
        stops: Vec<GradientStop>,
    },
}

impl Paint {
    pub fn solid(color: Rgba8) -> Self {
        Self::Solid { color }
    }

    pub fn solid_color(&self) -> Option<Rgba8> {
        match self {
            Self::Solid { color } => Some(*color),
            Self::LinearGradient { from, .. } => Some(*from),
            Self::MultiLinearGradient { stops, .. } | Self::RadialGradient { stops, .. } => {
                stops.first().map(|s| s.color)
            }
            Self::None => None,
        }
    }

    pub fn effective_stops(&self) -> Vec<GradientStop> {
        match self {
            Self::LinearGradient { from, to, .. } => vec![
                GradientStop { offset: 0.0, color: *from },
                GradientStop { offset: 1.0, color: *to },
            ],
            Self::MultiLinearGradient { stops, .. } | Self::RadialGradient { stops, .. } => {
                stops.clone()
            }
            Self::Solid { color } => vec![GradientStop { offset: 0.0, color: *color }],
            Self::None => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrokeStyle {
    pub color: Rgba8,
    pub width: f32,
    #[serde(default)]
    pub dashed: bool,
    /// Optional gradient paint override for SVG `stroke="url(#...)"` (falls back to `color`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paint: Option<Paint>,
}

impl StrokeStyle {
    pub fn new(color: Rgba8, width: f32) -> Self {
        Self {
            color,
            width,
            dashed: false,
            paint: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BezierPoint {
    pub anchor: [f32; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_in: Option<[f32; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle_out: Option<[f32; 2]>,
}

impl BezierPoint {
    pub fn corner(x: f32, y: f32) -> Self {
        Self {
            anchor: [x, y],
            handle_in: None,
            handle_out: None,
        }
    }

    pub fn smooth(anchor: [f32; 2], handle_in: [f32; 2], handle_out: [f32; 2]) -> Self {
        Self {
            anchor,
            handle_in: Some(handle_in),
            handle_out: Some(handle_out),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeKind {
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        radius: f32,
        fill: Paint,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<StrokeStyle>,
    },
    Ellipse {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        fill: Paint,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<StrokeStyle>,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        stroke: StrokeStyle,
    },
    Path {
        points: Vec<BezierPoint>,
        #[serde(default)]
        closed: bool,
        fill: Paint,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<StrokeStyle>,
    },
    Text {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        content: String,
        font_size: f32,
        #[serde(default)]
        bold: bool,
        color: Rgba8,
        #[serde(default)]
        align: TextAlign,
    },
    Raster {
        bitmap: TiledBitmap,
    },
    Image {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        png_base64: String,
        img_width: u32,
        img_height: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mask_png_base64: Option<String>,
        #[serde(default)]
        adjustments: PhotoAdjustments,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DropShadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub color: Rgba8,
}

impl DropShadow {
    pub fn soft(dy: f32, blur: f32, alpha: u8) -> Self {
        Self {
            dx: 0.0,
            dy,
            blur,
            color: Rgba8::new(15, 23, 42, alpha),
        }
    }
}

fn default_bloom_radius() -> f32 {
    14.0
}

/// Non-destructive grayscale Layer Mask (`图层黑白蒙版`) attachable to ANY layer.
/// - `inverted = true` ("Reveal All" default): untouched pixels (`alpha == 0`) are 100% visible;
///   painting into `bitmap` hides (`mask = 255 - alpha`), erasing reveals. Allocates zero memory until painted!
/// - `inverted = false` ("Hide All" / Selection-to-Mask): `bitmap` alpha directly controls visibility.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerMask {
    #[serde(default = "default_true")]
    pub inverted: bool,
    #[serde(default)]
    pub bitmap: TiledBitmap,
}

impl LayerMask {
    pub fn reveal_all() -> Self {
        Self {
            inverted: true,
            bitmap: TiledBitmap::new(),
        }
    }

    pub fn hide_all() -> Self {
        Self {
            inverted: false,
            bitmap: TiledBitmap::new(),
        }
    }

    /// Evaluate effective mask visibility `0..=255` at artboard coordinate `(doc_x, doc_y)`.
    #[inline]
    pub fn visibility_at(&self, doc_x: f32, doc_y: f32) -> u8 {
        let a = self.bitmap.alpha_at(doc_x, doc_y);
        if self.inverted { 255 - a } else { a }
    }
}

/// Cinematic Gradient Map (`渐变映射`) presets for commercial posters & illustration grading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GradientMapPreset {
    #[default]
    None,
    TealOrange,
    WarmSunset,
    CyberNeon,
    InkMonochrome,
    SakuraPastel,
    EmeraldNoir,
}

impl GradientMapPreset {
    pub const ALL: [Self; 7] = [
        Self::None,
        Self::TealOrange,
        Self::WarmSunset,
        Self::CyberNeon,
        Self::InkMonochrome,
        Self::SakuraPastel,
        Self::EmeraldNoir,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "关闭",
            Self::TealOrange => "电影青橙",
            Self::WarmSunset => "落日鎏金",
            Self::CyberNeon => "赛博霓虹",
            Self::InkMonochrome => "水墨胶片",
            Self::SakuraPastel => "樱粉清新",
            Self::EmeraldNoir => "翡翠暗调",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "none" | "off" => Some(Self::None),
            "teal_orange" | "teal-orange" | "cinema" => Some(Self::TealOrange),
            "warm_sunset" | "sunset" | "gold" => Some(Self::WarmSunset),
            "cyber_neon" | "cyber" | "neon" => Some(Self::CyberNeon),
            "ink_monochrome" | "ink" | "mono" | "bw" => Some(Self::InkMonochrome),
            "sakura_pastel" | "sakura" | "pastel" => Some(Self::SakuraPastel),
            "emerald_noir" | "emerald" | "noir" => Some(Self::EmeraldNoir),
            _ => None,
        }
    }
}

/// Commercial poster font-family category (cross-platform Linux / macOS / Windows matching).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PosterFontStyle {
    #[default]
    Sans,
    Serif,
    Display,
    Mono,
}

impl PosterFontStyle {
    pub const ALL: [Self; 4] = [Self::Sans, Self::Serif, Self::Display, Self::Mono];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sans => "黑体",
            Self::Serif => "宋体",
            Self::Display => "海报粗黑",
            Self::Mono => "等宽",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "sans" | "heiti" | "gothic" => Some(Self::Sans),
            "serif" | "songti" | "song" | "ming" => Some(Self::Serif),
            "display" | "poster" | "heavy" | "black" => Some(Self::Display),
            "mono" | "monospace" | "code" => Some(Self::Mono),
            _ => None,
        }
    }
}

/// Commercial poster typography styling attached to `DesignNode` (applies to `NodeKind::Text`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PosterTextStyle {
    /// Font category (`Sans` / `Serif` / `Display` / `Mono`).
    #[serde(default)]
    pub font_style: PosterFontStyle,
    /// Extra tracking / letter spacing in artboard pixels (`-4.0..=40.0`).
    #[serde(default)]
    pub letter_spacing: f32,
    /// Line-height multiplier (`0.0` = auto font metric, otherwise `0.85..=3.0`).
    #[serde(default)]
    pub line_height: f32,
    /// Classic East Asian vertical poster typesetting (columns flow right-to-left).
    #[serde(default)]
    pub vertical: bool,
    /// Optional poster outline stroke color rendered behind glyph fill.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_color: Option<Rgba8>,
    /// Poster outline stroke width in pixels (`0.0..=24.0`).
    #[serde(default)]
    pub stroke_width: f32,
    /// Optional outer glow / neon halo color behind text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow_color: Option<Rgba8>,
    /// Outer glow blur radius in pixels (`0.0..=48.0`).
    #[serde(default)]
    pub glow_radius: f32,
}

impl Default for PosterTextStyle {
    fn default() -> Self {
        Self {
            font_style: PosterFontStyle::Sans,
            letter_spacing: 0.0,
            line_height: 0.0,
            vertical: false,
            stroke_color: None,
            stroke_width: 0.0,
            glow_color: None,
            glow_radius: 0.0,
        }
    }
}

impl PosterTextStyle {
    pub fn is_default(&self) -> bool {
        self.font_style == PosterFontStyle::Sans
            && self.letter_spacing.abs() <= 0.05
            && self.line_height <= 0.05
            && !self.vertical
            && self.stroke_color.is_none()
            && self.stroke_width <= 0.05
            && self.glow_color.is_none()
            && self.glow_radius <= 0.05
    }
}

/// Non-destructive per-layer & document-wide painterly post-processing filters
/// (Gaussian blur, motion blur, bloom, chromatic aberration, HSL, brightness/contrast & Gradient Map).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayerFilters {
    /// Separable Gaussian blur radius in artboard pixels (`0.0..=64.0`).
    #[serde(default)]
    pub blur_px: f32,
    /// Directional motion blur length in pixels (`0.0..=64.0`).
    #[serde(default)]
    pub motion_blur_px: f32,
    /// Directional motion blur angle in degrees (`-180.0..=180.0`).
    #[serde(default)]
    pub motion_blur_angle_deg: f32,
    /// Soft luminous bloom intensity (`0.0..=2.0`).
    #[serde(default)]
    pub bloom_strength: f32,
    /// Bloom blur radius in pixels (`2.0..=64.0`).
    #[serde(default = "default_bloom_radius")]
    pub bloom_radius: f32,
    /// Subtle RGB chromatic aberration shift in pixels (`0.0..=12.0`).
    #[serde(default)]
    pub chromatic_aberration_px: f32,
    /// Per-layer hue shift in degrees (`-180.0..=180.0`).
    #[serde(default)]
    pub hue_shift_deg: f32,
    /// Per-layer saturation offset (`-1.0..=1.0`).
    #[serde(default)]
    pub saturation: f32,
    /// Per-layer lightness offset (`-1.0..=1.0`).
    #[serde(default)]
    pub lightness: f32,
    /// Brightness adjustment (`-0.5..=0.5`).
    #[serde(default)]
    pub brightness: f32,
    /// S-curve contrast adjustment (`-0.5..=0.5`).
    #[serde(default)]
    pub contrast: f32,
    /// Cinematic Gradient Map palette preset (`None` = disabled).
    #[serde(default)]
    pub gradient_map: GradientMapPreset,
    /// Gradient Map blend strength (`0.0..=1.0`).
    #[serde(default)]
    pub gradient_map_strength: f32,
}

impl Default for LayerFilters {
    fn default() -> Self {
        Self {
            blur_px: 0.0,
            motion_blur_px: 0.0,
            motion_blur_angle_deg: 0.0,
            bloom_strength: 0.0,
            bloom_radius: default_bloom_radius(),
            chromatic_aberration_px: 0.0,
            hue_shift_deg: 0.0,
            saturation: 0.0,
            lightness: 0.0,
            brightness: 0.0,
            contrast: 0.0,
            gradient_map: GradientMapPreset::None,
            gradient_map_strength: 0.0,
        }
    }
}

impl LayerFilters {
    pub fn is_default(&self) -> bool {
        self.blur_px.abs() <= 0.05
            && self.motion_blur_px.abs() <= 0.1
            && self.bloom_strength.abs() <= 0.005
            && self.chromatic_aberration_px.abs() <= 0.05
            && self.hue_shift_deg.abs() <= 0.05
            && self.saturation.abs() <= 0.002
            && self.lightness.abs() <= 0.002
            && self.brightness.abs() <= 0.002
            && self.contrast.abs() <= 0.002
            && (self.gradient_map == GradientMapPreset::None
                || self.gradient_map_strength <= 0.005)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignNode {
    pub id: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default = "default_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub blend_mode: BlendMode,
    /// Optional non-destructive rectangular crop region `[x, y, w, h]` in artboard space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_rect: Option<[f32; 4]>,
    /// Optional arbitrary vector `<clipPath>` closed cubic-Bezier mask in document space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_path: Option<Vec<BezierPoint>>,
    /// Photoshop Clipping Mask (`剪切蒙版`): clip this layer's rendering to the base layer below it.
    #[serde(default)]
    pub clip_to_below: bool,
    /// Optional UI card/button elevation drop shadow (`box-shadow` in CSS / `<feDropShadow>` in SVG).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<DropShadow>,
    /// Optional non-destructive layer filters (Gaussian blur, motion blur, bloom, chromatic aberration, HSL, gradient map).
    #[serde(default, skip_serializing_if = "LayerFilters::is_default")]
    pub filters: LayerFilters,
    /// Optional non-destructive grayscale Layer Mask (`图层黑白蒙版`) painted with black/white brushes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_mask: Option<LayerMask>,
    /// Optional commercial poster typography styling (applies when `kind` is `NodeKind::Text`).
    #[serde(default, skip_serializing_if = "PosterTextStyle::is_default")]
    pub text_style: PosterTextStyle,
    pub kind: NodeKind,
}

fn default_true() -> bool {
    true
}

fn default_opacity() -> f32 {
    1.0
}

impl DesignNode {
    pub fn new(name: impl Into<String>, kind: NodeKind) -> Self {
        Self {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].to_owned(),
            name: name.into(),
            visible: true,
            locked: false,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            clip_rect: None,
            clip_path: None,
            clip_to_below: false,
            shadow: None,
            filters: LayerFilters::default(),
            layer_mask: None,
            text_style: PosterTextStyle::default(),
            kind,
        }
    }

    pub fn with_id(id: impl Into<String>, name: impl Into<String>, kind: NodeKind) -> Self {
        let mut node = Self::new(name, kind);
        node.id = id.into();
        node
    }

    pub fn kind_badge(&self) -> &'static str {
        match &self.kind {
            NodeKind::Rect { .. } => "矩形",
            NodeKind::Ellipse { .. } => "椭圆",
            NodeKind::Line { .. } => "直线",
            NodeKind::Path { .. } => "路径",
            NodeKind::Text { .. } => "文本",
            NodeKind::Raster { .. } => "位图",
            NodeKind::Image { .. } => "照片",
        }
    }

    pub fn is_raster(&self) -> bool {
        matches!(self.kind, NodeKind::Raster { .. })
    }

    pub fn is_image(&self) -> bool {
        matches!(self.kind, NodeKind::Image { .. })
    }

    /// Axis-aligned bounding box `[x, y, width, height]` in artboard coordinates.
    pub fn bounds(&self) -> [f32; 4] {
        match &self.kind {
            NodeKind::Rect { x, y, width, height, .. }
            | NodeKind::Ellipse { x, y, width, height, .. }
            | NodeKind::Text { x, y, width, height, .. }
            | NodeKind::Image { x, y, width, height, .. } => [*x, *y, width.max(1.0), height.max(1.0)],
            NodeKind::Line { x1, y1, x2, y2, .. } => {
                let min_x = x1.min(*x2);
                let min_y = y1.min(*y2);
                [min_x, min_y, (x2 - x1).abs().max(4.0), (y2 - y1).abs().max(4.0)]
            }
            NodeKind::Path { points, .. } => path_bounds(points),
            NodeKind::Raster { bitmap } => bitmap.bounds().unwrap_or([0.0, 0.0, 64.0, 64.0]),
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        match &mut self.kind {
            NodeKind::Rect { x, y, .. }
            | NodeKind::Ellipse { x, y, .. }
            | NodeKind::Text { x, y, .. }
            | NodeKind::Image { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            NodeKind::Line { x1, y1, x2, y2, .. } => {
                *x1 += dx;
                *y1 += dy;
                *x2 += dx;
                *y2 += dy;
            }
            NodeKind::Path { points, .. } => {
                for pt in points.iter_mut() {
                    pt.anchor[0] += dx;
                    pt.anchor[1] += dy;
                    if let Some(h) = &mut pt.handle_in {
                        h[0] += dx;
                        h[1] += dy;
                    }
                    if let Some(h) = &mut pt.handle_out {
                        h[0] += dx;
                        h[1] += dy;
                    }
                }
            }
            NodeKind::Raster { bitmap } => {
                bitmap.offset[0] += dx;
                bitmap.offset[1] += dy;
            }
        }
        if let Some(cr) = &mut self.clip_rect {
            cr[0] += dx;
            cr[1] += dy;
        }
        if let Some(cp) = &mut self.clip_path {
            for pt in cp.iter_mut() {
                pt.anchor[0] += dx;
                pt.anchor[1] += dy;
                if let Some(h) = &mut pt.handle_in {
                    h[0] += dx;
                    h[1] += dy;
                }
                if let Some(h) = &mut pt.handle_out {
                    h[0] += dx;
                    h[1] += dy;
                }
            }
        }
    }

    pub fn set_bounds(&mut self, nx: f32, ny: f32, nw: f32, nh: f32) {
        let [ox_all, oy_all, ow_all, oh_all] = self.bounds();
        let nw = nw.max(4.0);
        let nh = nh.max(4.0);
        match &mut self.kind {
            NodeKind::Rect { x, y, width, height, .. }
            | NodeKind::Ellipse { x, y, width, height, .. }
            | NodeKind::Text { x, y, width, height, .. }
            | NodeKind::Image { x, y, width, height, .. } => {
                *x = nx;
                *y = ny;
                *width = nw;
                *height = nh;
            }
            NodeKind::Line { x1, y1, x2, y2, .. } => {
                let left_to_right = *x2 >= *x1;
                let top_to_bottom = *y2 >= *y1;
                if left_to_right {
                    *x1 = nx;
                    *x2 = nx + nw;
                } else {
                    *x1 = nx + nw;
                    *x2 = nx;
                }
                if top_to_bottom {
                    *y1 = ny;
                    *y2 = ny + nh;
                } else {
                    *y1 = ny + nh;
                    *y2 = ny;
                }
            }
            NodeKind::Path { points, .. } => {
                let [ox, oy, ow, oh] = path_bounds(points);
                let sx = if ow > 0.001 { nw / ow } else { 1.0 };
                let sy = if oh > 0.001 { nh / oh } else { 1.0 };
                for pt in points.iter_mut() {
                    pt.anchor[0] = nx + (pt.anchor[0] - ox) * sx;
                    pt.anchor[1] = ny + (pt.anchor[1] - oy) * sy;
                    if let Some(h) = &mut pt.handle_in {
                        h[0] = nx + (h[0] - ox) * sx;
                        h[1] = ny + (h[1] - oy) * sy;
                    }
                    if let Some(h) = &mut pt.handle_out {
                        h[0] = nx + (h[0] - ox) * sx;
                        h[1] = ny + (h[1] - oy) * sy;
                    }
                }
            }
            NodeKind::Raster { bitmap } => {
                let [ox, oy, _, _] = bitmap.bounds().unwrap_or([0.0, 0.0, 64.0, 64.0]);
                bitmap.offset[0] += nx - ox;
                bitmap.offset[1] += ny - oy;
            }
        }
        if let Some(cr) = &mut self.clip_rect {
            let sx = if ow_all > 0.001 { nw / ow_all } else { 1.0 };
            let sy = if oh_all > 0.001 { nh / oh_all } else { 1.0 };
            cr[0] = nx + (cr[0] - ox_all) * sx;
            cr[1] = ny + (cr[1] - oy_all) * sy;
            cr[2] = (cr[2] * sx).max(2.0);
            cr[3] = (cr[3] * sy).max(2.0);
        }
        if let Some(cp) = &mut self.clip_path {
            let sx = if ow_all > 0.001 { nw / ow_all } else { 1.0 };
            let sy = if oh_all > 0.001 { nh / oh_all } else { 1.0 };
            for pt in cp.iter_mut() {
                pt.anchor[0] = nx + (pt.anchor[0] - ox_all) * sx;
                pt.anchor[1] = ny + (pt.anchor[1] - oy_all) * sy;
                if let Some(h) = &mut pt.handle_in {
                    h[0] = nx + (h[0] - ox_all) * sx;
                    h[1] = ny + (h[1] - oy_all) * sy;
                }
                if let Some(h) = &mut pt.handle_out {
                    h[0] = nx + (h[0] - ox_all) * sx;
                    h[1] = ny + (h[1] - oy_all) * sy;
                }
            }
        }
    }

    /// Crop this layer to `[cx, cy, cw, ch]` in artboard space:
    /// - For `NodeKind::Image`, losslessly crops the underlying image pixels and subject mask;
    /// - For vector/text/raster layers, applies a non-destructive `clip_rect`.
    pub fn crop_to_rect(&mut self, cx: f32, cy: f32, cw: f32, ch: f32) -> bool {
        let cw = cw.max(4.0);
        let ch = ch.max(4.0);
        if let NodeKind::Image {
            x,
            y,
            width,
            height,
            png_base64,
            img_width,
            img_height,
            mask_png_base64,
            ..
        } = &mut self.kind
        {
            let ix0 = cx.max(*x);
            let iy0 = cy.max(*y);
            let ix1 = (cx + cw).min(*x + *width);
            let iy1 = (cy + ch).min(*y + *height);
            if ix1 <= ix0 + 1.0 || iy1 <= iy0 + 1.0 || *width <= 1.0 || *height <= 1.0 {
                return false;
            }
            let sx = *img_width as f32 / *width;
            let sy = *img_height as f32 / *height;
            let px0 = ((ix0 - *x) * sx).floor().max(0.0) as u32;
            let py0 = ((iy0 - *y) * sy).floor().max(0.0) as u32;
            let pw = ((ix1 - ix0) * sx).round().max(1.0) as u32;
            let ph = ((iy1 - iy0) * sy).round().max(1.0) as u32;
            if let Ok(raw) = crate::photo::RgbaImageBuf::from_png_base64(png_base64) {
                let cropped = raw.crop(px0, py0, pw, ph);
                if let Ok(b64) = cropped.to_png_base64() {
                    if let Some(mb64) = mask_png_base64.as_deref()
                        && let Ok((mw, mh, m)) = crate::photo::RgbaImageBuf::mask_from_png_base64(mb64)
                        && mw == raw.width
                        && mh == raw.height
                    {
                        let cm = crate::photo::crop_mask(mw, mh, &m, px0, py0, cropped.width, cropped.height);
                        if let Ok(nb64) =
                            crate::photo::RgbaImageBuf::mask_to_png_base64(cropped.width, cropped.height, &cm)
                        {
                            *mask_png_base64 = Some(nb64);
                        }
                    }
                    *png_base64 = b64;
                    *img_width = cropped.width;
                    *img_height = cropped.height;
                    *x = ix0;
                    *y = iy0;
                    *width = ix1 - ix0;
                    *height = iy1 - iy0;
                    self.clip_rect = None;
                    return true;
                }
            }
            return false;
        }
        self.clip_rect = Some([cx, cy, cw, ch]);
        true
    }

    /// Mirror this layer horizontally around `pivot_x` in artboard space.
    pub fn flip_horizontal(&mut self, pivot_x: f32) {
        let mirror = |vx: f32| 2.0 * pivot_x - vx;
        match &mut self.kind {
            NodeKind::Rect { x, width, .. }
            | NodeKind::Ellipse { x, width, .. }
            | NodeKind::Text { x, width, .. } => {
                *x = mirror(*x + *width);
            }
            NodeKind::Image {
                x,
                width,
                png_base64,
                mask_png_base64,
                ..
            } => {
                *x = mirror(*x + *width);
                if let Ok(raw) = crate::photo::RgbaImageBuf::from_png_base64(png_base64) {
                    let mut flipped = crate::photo::RgbaImageBuf::new(raw.width, raw.height);
                    for row in 0..raw.height {
                        for col in 0..raw.width {
                            flipped.set_pixel(raw.width - 1 - col, row, raw.pixel(col, row));
                        }
                    }
                    if let Ok(b64) = flipped.to_png_base64() {
                        *png_base64 = b64;
                    }
                    if let Some(mb64) = mask_png_base64.as_deref()
                        && let Ok((mw, mh, m)) = crate::photo::RgbaImageBuf::mask_from_png_base64(mb64)
                    {
                        let mut fm = vec![0u8; m.len()];
                        for row in 0..mh as usize {
                            for col in 0..mw as usize {
                                fm[row * mw as usize + (mw as usize - 1 - col)] =
                                    m[row * mw as usize + col];
                            }
                        }
                        if let Ok(nb64) = crate::photo::RgbaImageBuf::mask_to_png_base64(mw, mh, &fm) {
                            *mask_png_base64 = Some(nb64);
                        }
                    }
                }
            }
            NodeKind::Line { x1, x2, .. } => {
                *x1 = mirror(*x1);
                *x2 = mirror(*x2);
            }
            NodeKind::Path { points, .. } => {
                for pt in points.iter_mut() {
                    pt.anchor[0] = mirror(pt.anchor[0]);
                    if let Some(h) = &mut pt.handle_in {
                        h[0] = mirror(h[0]);
                    }
                    if let Some(h) = &mut pt.handle_out {
                        h[0] = mirror(h[0]);
                    }
                }
            }
            NodeKind::Raster { bitmap } => {
                if let Some([bx, _, bw, _]) = bitmap.bounds() {
                    bitmap.offset[0] += mirror(bx + bw) - bx;
                }
            }
        }
        if let Some(cr) = &mut self.clip_rect {
            cr[0] = mirror(cr[0] + cr[2]);
        }
        if let Some(cp) = &mut self.clip_path {
            for pt in cp.iter_mut() {
                pt.anchor[0] = mirror(pt.anchor[0]);
                if let Some(h) = &mut pt.handle_in {
                    h[0] = mirror(h[0]);
                }
                if let Some(h) = &mut pt.handle_out {
                    h[0] = mirror(h[0]);
                }
            }
        }
    }

    /// Mirror this layer vertically around `pivot_y` in artboard space.
    pub fn flip_vertical(&mut self, pivot_y: f32) {
        let mirror = |vy: f32| 2.0 * pivot_y - vy;
        match &mut self.kind {
            NodeKind::Rect { y, height, .. }
            | NodeKind::Ellipse { y, height, .. }
            | NodeKind::Text { y, height, .. } => {
                *y = mirror(*y + *height);
            }
            NodeKind::Image {
                y,
                height,
                png_base64,
                mask_png_base64,
                ..
            } => {
                *y = mirror(*y + *height);
                if let Ok(raw) = crate::photo::RgbaImageBuf::from_png_base64(png_base64) {
                    let mut flipped = crate::photo::RgbaImageBuf::new(raw.width, raw.height);
                    for row in 0..raw.height {
                        for col in 0..raw.width {
                            flipped.set_pixel(col, raw.height - 1 - row, raw.pixel(col, row));
                        }
                    }
                    if let Ok(b64) = flipped.to_png_base64() {
                        *png_base64 = b64;
                    }
                    if let Some(mb64) = mask_png_base64.as_deref()
                        && let Ok((mw, mh, m)) = crate::photo::RgbaImageBuf::mask_from_png_base64(mb64)
                    {
                        let mut fm = vec![0u8; m.len()];
                        for row in 0..mh as usize {
                            for col in 0..mw as usize {
                                fm[(mh as usize - 1 - row) * mw as usize + col] =
                                    m[row * mw as usize + col];
                            }
                        }
                        if let Ok(nb64) = crate::photo::RgbaImageBuf::mask_to_png_base64(mw, mh, &fm) {
                            *mask_png_base64 = Some(nb64);
                        }
                    }
                }
            }
            NodeKind::Line { y1, y2, .. } => {
                *y1 = mirror(*y1);
                *y2 = mirror(*y2);
            }
            NodeKind::Path { points, .. } => {
                for pt in points.iter_mut() {
                    pt.anchor[1] = mirror(pt.anchor[1]);
                    if let Some(h) = &mut pt.handle_in {
                        h[1] = mirror(h[1]);
                    }
                    if let Some(h) = &mut pt.handle_out {
                        h[1] = mirror(h[1]);
                    }
                }
            }
            NodeKind::Raster { bitmap } => {
                if let Some([_, by, _, bh]) = bitmap.bounds() {
                    bitmap.offset[1] += mirror(by + bh) - by;
                }
            }
        }
        if let Some(cr) = &mut self.clip_rect {
            cr[1] = mirror(cr[1] + cr[3]);
        }
        if let Some(cp) = &mut self.clip_path {
            for pt in cp.iter_mut() {
                pt.anchor[1] = mirror(pt.anchor[1]);
                if let Some(h) = &mut pt.handle_in {
                    h[1] = mirror(h[1]);
                }
                if let Some(h) = &mut pt.handle_out {
                    h[1] = mirror(h[1]);
                }
            }
        }
    }

    pub fn hit_test(&self, px: f32, py: f32) -> bool {
        if !self.visible || self.locked {
            return false;
        }
        if let NodeKind::Raster { bitmap } = &self.kind {
            return bitmap.has_opaque_near(px, py, 3, 12);
        }
        let [x, y, w, h] = self.bounds();
        let pad = match &self.kind {
            NodeKind::Line { stroke, .. } => (stroke.width * 0.5).max(6.0),
            NodeKind::Path { stroke, .. } => stroke.as_ref().map_or(6.0, |s| (s.width * 0.5).max(6.0)),
            _ => 2.0,
        };
        px >= x - pad && px <= x + w + pad && py >= y - pad && py <= y + h + pad
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtboardPreset {
    Icon512,
    Slide1280,
    Desktop1440,
    Mobile390,
    Square1024,
}

impl ArtboardPreset {
    pub const ALL: [Self; 5] = [
        Self::Icon512,
        Self::Slide1280,
        Self::Desktop1440,
        Self::Mobile390,
        Self::Square1024,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Icon512 => "SVG 图标 (512×512)",
            Self::Slide1280 => "横版画布 (1280×720)",
            Self::Desktop1440 => "桌面 UI (1440×900)",
            Self::Mobile390 => "移动端 UI (390×844)",
            Self::Square1024 => "插画方图 (1024×1024)",
        }
    }

    pub fn size(self) -> (f32, f32) {
        match self {
            Self::Icon512 => (512.0, 512.0),
            Self::Slide1280 => (1280.0, 720.0),
            Self::Desktop1440 => (1440.0, 900.0),
            Self::Mobile390 => (390.0, 844.0),
            Self::Square1024 => (1024.0, 1024.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artboard {
    pub name: String,
    pub width: f32,
    pub height: f32,
    pub background: Rgba8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignStepBookmark {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub principle: String,
    pub png_base64: String,
    pub width: u32,
    pub height: u32,
}

/// Procedural generator script ("Design-as-Code" DNA) attached to a `.qdesign` document.
/// Enables reopening any past artwork, prototype, or 3D scene in a fresh session and making
/// surgical edits to the generator code instead of blind pixel re-generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceScript {
    /// Language tag: `"js"`, `"ts"`, `"py"`, `"rs"`, `"svg"`, etc.
    pub language: String,
    /// Optional normalized POSIX relative/workspace path (e.g. `"iris-sunshower/draw.mjs"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Optional command hint to re-run the script (e.g. `"node iris-sunshower/draw.mjs"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_command: Option<String>,
    /// Embedded full source snapshot so `.qdesign` stays self-contained even if moved.
    pub code: String,
    /// Optional note describing the latest surgical edit or revision.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl SourceScript {
    /// Infer a canonical short language tag from a script path or filename.
    pub fn infer_language(path: &str) -> String {
        let lower = path.trim().to_ascii_lowercase();
        let ext = lower
            .rsplit(['/', '\\'])
            .next()
            .and_then(|base| base.rsplit_once('.').map(|(_, e)| e))
            .unwrap_or("");
        match ext {
            "mjs" | "cjs" | "js" | "jsx" => "js",
            "ts" | "tsx" | "mts" => "ts",
            "py" | "pyw" => "py",
            "rs" => "rs",
            "svg" | "xml" => "svg",
            "json" => "json",
            "sh" | "bash" | "zsh" => "sh",
            other if !other.is_empty() => other,
            _ => "js",
        }
        .to_string()
    }

    /// Infer a sensible default execution command from language & normalized path.
    pub fn infer_run_command(path: &str, language: &str) -> Option<String> {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            return None;
        }
        let quoted = if trimmed.contains(' ') {
            format!("\"{trimmed}\"")
        } else {
            trimmed.to_string()
        };
        match language {
            "js" => Some(format!("node {quoted}")),
            "py" => Some(format!("python3 {quoted}")),
            "sh" => Some(format!("bash {quoted}")),
            _ => None,
        }
    }

    /// Canonical filename extension for syntax highlighting and export.
    pub fn file_extension(&self) -> &str {
        if let Some(p) = self.path.as_deref()
            && let Some(base) = p.rsplit(['/', '\\']).next()
            && let Some((_, ext)) = base.rsplit_once('.')
            && !ext.is_empty()
        {
            return ext;
        }
        match self.language.as_str() {
            "js" | "javascript" => "mjs",
            "ts" | "typescript" => "ts",
            "py" | "python" => "py",
            "rs" | "rust" => "rs",
            "svg" => "svg",
            "sh" | "bash" => "sh",
            other if !other.is_empty() => other,
            _ => "mjs",
        }
    }

    pub fn line_count(&self) -> usize {
        self.code.lines().count()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignDocument {
    pub version: u32,
    pub artboard: Artboard,
    pub layers: Vec<DesignNode>,
    #[serde(default = "default_swatches")]
    pub swatches: Vec<Rgba8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<DesignStepBookmark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screens: Vec<crate::prototype::UiScreen>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<crate::prototype::PrototypeLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub annotations: Vec<crate::prototype::PrdAnnotation>,
    /// Multi-scale organic print paper grain overlay strength (`0.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub paper_grain: f32,
    /// Optional whole-poster cinema color grading / Gradient Map / Bloom post-processing.
    #[serde(default, skip_serializing_if = "LayerFilters::is_default")]
    pub post_grade: LayerFilters,
    /// Optional procedural source script ("Design-as-Code") attached to this artwork.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_script: Option<SourceScript>,
}

pub fn default_swatches() -> Vec<Rgba8> {
    vec![
        Rgba8::rgb(0x1D, 0x9E, 0x75), // Emerald Brand
        Rgba8::rgb(0x0F, 0x6E, 0x56), // Deep Emerald
        Rgba8::rgb(0x3B, 0x82, 0xF6), // Sky Blue
        Rgba8::rgb(0x63, 0x66, 0xF1), // Indigo
        Rgba8::rgb(0xEC, 0x48, 0x99), // Rose
        Rgba8::rgb(0xF9, 0x73, 0x16), // Coral Orange
        Rgba8::rgb(0xEA, 0xB3, 0x08), // Amber
        Rgba8::rgb(0x11, 0x18, 0x27), // Ink Dark
        Rgba8::rgb(0x4B, 0x55, 0x63), // Slate
        Rgba8::rgb(0xE5, 0xE7, 0xEB), // Border Gray
        Rgba8::rgb(0xF3, 0xF7, 0xF5), // Mist Paper
        Rgba8::WHITE,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DesignTemplate {
    BlankSvg512,
    VectorLeafIcon,
    UiDashboardCard,
    MobileAppScreen,
    MobilePrototypeFlow,
}

impl DesignTemplate {
    pub const ALL: [Self; 5] = [
        Self::VectorLeafIcon,
        Self::UiDashboardCard,
        Self::MobileAppScreen,
        Self::MobilePrototypeFlow,
        Self::BlankSvg512,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::VectorLeafIcon => "SVG 矢量徽标",
            Self::UiDashboardCard => "桌面 UI 卡片",
            Self::MobileAppScreen => "移动端界面",
            Self::MobilePrototypeFlow => "3屏蓝湖原型",
            Self::BlankSvg512 => "空白画布",
        }
    }
}

impl DesignDocument {
    pub fn blank(preset: ArtboardPreset) -> Self {
        let (width, height) = preset.size();
        Self {
            version: 1,
            artboard: Artboard {
                name: preset.label().to_owned(),
                width,
                height,
                background: Rgba8::WHITE,
            },
            layers: Vec::new(),
            swatches: default_swatches(),
            steps: Vec::new(),
            screens: Vec::new(),
            links: Vec::new(),
            annotations: Vec::new(),
            paper_grain: 0.0,
            post_grade: LayerFilters::default(),
            source_script: None,
        }
    }

    pub fn from_template(template: DesignTemplate) -> Self {
        match template {
            DesignTemplate::BlankSvg512 => {
                let mut doc = Self::blank(ArtboardPreset::Icon512);
                doc.artboard.name = "空白画布".into();
                doc
            }
            DesignTemplate::VectorLeafIcon => Self::starter_svg_icon(),
            DesignTemplate::UiDashboardCard => Self::starter_ui_dashboard(),
            DesignTemplate::MobileAppScreen => Self::starter_mobile_screen(),
            DesignTemplate::MobilePrototypeFlow => {
                crate::prototype::build_mobile_prototype_flow_template()
            }
        }
    }

    /// Deduplicate unchanged raster & layer-mask `Arc<Vec<u8>>` tile buffers against `other`.
    /// When the desktop UI reloads a `.qdesign` written by the AI backend, untouched layers
    /// immediately drop duplicate tile allocations and share the existing `Arc` buffers with
    /// the undo stack.
    pub fn share_identical_tiles_from(&mut self, other: &Self) {
        if self.layers.is_empty() || other.layers.is_empty() {
            return;
        }
        let other_by_id: std::collections::HashMap<&str, &DesignNode> =
            other.layers.iter().map(|n| (n.id.as_str(), n)).collect();
        for node in &mut self.layers {
            let Some(&prev) = other_by_id.get(node.id.as_str()) else {
                continue;
            };
            if let (NodeKind::Raster { bitmap }, NodeKind::Raster { bitmap: prev_bm }) =
                (&mut node.kind, &prev.kind)
            {
                bitmap.share_identical_tiles_from(prev_bm);
            }
            if let (Some(mask), Some(prev_mask)) = (&mut node.layer_mask, &prev.layer_mask) {
                mask.bitmap.share_identical_tiles_from(&prev_mask.bitmap);
            }
        }
    }

    /// Estimate total uncompressed raster/image/step memory owned by this document (ignoring
    /// `Arc` sharing across clones). For deduplicated multi-snapshot accounting, use
    /// `visit_tile_buffers`.
    pub fn estimated_pixel_bytes(&self) -> usize {
        let mut total = 0usize;
        for node in &self.layers {
            match &node.kind {
                NodeKind::Raster { bitmap } => total += bitmap.estimated_bytes(),
                NodeKind::Image {
                    png_base64,
                    mask_png_base64,
                    ..
                } => {
                    total += png_base64.len();
                    if let Some(m) = mask_png_base64 {
                        total += m.len();
                    }
                }
                _ => {}
            }
            if let Some(mask) = &node.layer_mask {
                total += mask.bitmap.estimated_bytes();
            }
        }
        for step in &self.steps {
            total += step.png_base64.len();
        }
        total
    }

    /// Visit `(ptr, byte_len)` for every `Arc`-backed raster/mask tile buffer in this document,
    /// enabling exact deduplicated RAM accounting across `undo_stack` / `redo_stack`.
    pub fn visit_tile_buffers(&self, mut f: impl FnMut(usize, usize)) {
        for node in &self.layers {
            if let NodeKind::Raster { bitmap } = &node.kind {
                for tile in bitmap.tiles.values() {
                    f(std::sync::Arc::as_ptr(tile) as usize, tile.len());
                }
            }
            if let Some(mask) = &node.layer_mask {
                for tile in mask.bitmap.tiles.values() {
                    f(std::sync::Arc::as_ptr(tile) as usize, tile.len());
                }
            }
        }
    }

    /// Returns explicit multi-screen pages if present, otherwise synthesizes a single screen
    /// from the primary `artboard` at `(0, 0)` so single-artboard docs work seamlessly.
    pub fn effective_screens(&self) -> Vec<crate::prototype::UiScreen> {
        if !self.screens.is_empty() {
            return self.screens.clone();
        }
        vec![crate::prototype::UiScreen {
            id: "screen_main".to_string(),
            name: self.artboard.name.clone(),
            x: 0.0,
            y: 0.0,
            width: self.artboard.width,
            height: self.artboard.height,
            background: self.artboard.background,
            description: String::new(),
        }]
    }

    /// Finds the UI screen enclosing document point `(px, py)`, falling back to the primary screen.
    pub fn screen_for_point(&self, px: f32, py: f32) -> crate::prototype::UiScreen {
        let screens = self.effective_screens();
        if let Some(found) = screens.iter().find(|s| s.contains_point(px, py)) {
            return found.clone();
        }
        screens.into_iter().next().unwrap()
    }

    /// Finds the UI screen enclosing a layer's center point.
    pub fn screen_for_node(&self, node: &DesignNode) -> crate::prototype::UiScreen {
        let [x, y, w, h] = node.bounds();
        self.screen_for_point(x + w * 0.5, y + h * 0.5)
    }

    /// Union bounding box `[x, y, width, height]` covering the primary artboard and all screens.
    pub fn world_bounds(&self) -> [f32; 4] {
        let screens = self.effective_screens();
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for s in screens {
            min_x = min_x.min(s.x);
            min_y = min_y.min(s.y);
            max_x = max_x.max(s.x + s.width);
            max_y = max_y.max(s.y + s.height);
        }
        if !min_x.is_finite() {
            return [0.0, 0.0, self.artboard.width, self.artboard.height];
        }
        [min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0)]
    }

    fn starter_svg_icon() -> Self {
        let mut doc = Self::blank(ArtboardPreset::Icon512);
        doc.artboard.name = "SVG 矢量徽标".into();
        doc.artboard.background = Rgba8::rgb(0xF6, 0xFA, 0xF8);

        // Rounded badge background with linear gradient
        doc.layers.push(DesignNode::new(
            "底板圆角",
            NodeKind::Rect {
                x: 56.0,
                y: 56.0,
                width: 400.0,
                height: 400.0,
                radius: 92.0,
                fill: Paint::LinearGradient {
                    start: [0.0, 0.0],
                    end: [1.0, 1.0],
                    from: Rgba8::rgb(0x1D, 0x9E, 0x75),
                    to: Rgba8::rgb(0x0D, 0x5C, 0x46),
                },
                stroke: Some(StrokeStyle::new(Rgba8::new(255, 255, 255, 90), 3.0)),
            },
        ));

        // Decorative subtle halo ellipse
        doc.layers.push(DesignNode::new(
            "柔光环",
            NodeKind::Ellipse {
                x: 112.0,
                y: 108.0,
                width: 288.0,
                height: 288.0,
                fill: Paint::solid(Rgba8::new(255, 255, 255, 24)),
                stroke: Some(StrokeStyle {
                    color: Rgba8::new(255, 255, 255, 80),
                    width: 2.0,
                    dashed: true,
                    paint: None,
                }),
            },
        ));

        // Editable cubic Bezier vector leaf path (Illustrator showcase)
        doc.layers.push(DesignNode::new(
            "矢量叶形路径",
            NodeKind::Path {
                points: vec![
                    BezierPoint::smooth([256.0, 128.0], [186.0, 146.0], [326.0, 146.0]),
                    BezierPoint::smooth([352.0, 258.0], [362.0, 196.0], [336.0, 320.0]),
                    BezierPoint::smooth([256.0, 384.0], [308.0, 366.0], [204.0, 366.0]),
                    BezierPoint::smooth([160.0, 258.0], [176.0, 320.0], [150.0, 196.0]),
                ],
                closed: true,
                fill: Paint::solid(Rgba8::WHITE),
                stroke: Some(StrokeStyle::new(Rgba8::rgb(0xD1, 0xFA, 0xE5), 4.0)),
            },
        ));

        // Central vein Bezier curve
        doc.layers.push(DesignNode::new(
            "叶脉曲线",
            NodeKind::Path {
                points: vec![
                    BezierPoint::smooth([256.0, 168.0], [256.0, 168.0], [244.0, 232.0]),
                    BezierPoint::smooth([256.0, 352.0], [268.0, 290.0], [256.0, 352.0]),
                ],
                closed: false,
                fill: Paint::None,
                stroke: Some(StrokeStyle::new(Rgba8::rgb(0x1D, 0x9E, 0x75), 8.0)),
            },
        ));

        // Empty raster painting layer ready for Krita-style brush sketches
        doc.layers.push(DesignNode::new(
            "手绘位图层",
            NodeKind::Raster {
                bitmap: TiledBitmap::new(),
            },
        ));
        doc
    }

    fn starter_ui_dashboard() -> Self {
        let mut doc = Self::blank(ArtboardPreset::Slide1280);
        doc.artboard.name = "桌面 UI 卡片原型".into();
        doc.artboard.background = Rgba8::rgb(0xF5, 0xF7, 0xF6);

        doc.layers.push(DesignNode::new(
            "顶栏背景",
            NodeKind::Rect {
                x: 0.0,
                y: 0.0,
                width: 1280.0,
                height: 68.0,
                radius: 0.0,
                fill: Paint::solid(Rgba8::WHITE),
                stroke: Some(StrokeStyle::new(Rgba8::rgb(0xE2, 0xE8, 0xE5), 1.0)),
            },
        ));
        doc.layers.push(DesignNode::new(
            "品牌标题",
            NodeKind::Text {
                x: 36.0,
                y: 18.0,
                width: 280.0,
                height: 32.0,
                content: "QuickAgent Design".into(),
                font_size: 22.0,
                bold: true,
                color: Rgba8::rgb(0x11, 0x18, 0x27),
                align: TextAlign::Left,
            },
        ));
        doc.layers.push(DesignNode::new(
            "主操作按钮",
            NodeKind::Rect {
                x: 1110.0,
                y: 16.0,
                width: 132.0,
                height: 36.0,
                radius: 18.0,
                fill: Paint::solid(Rgba8::rgb(0x1D, 0x9E, 0x75)),
                stroke: None,
            },
        ));
        doc.layers.push(DesignNode::new(
            "按钮文字",
            NodeKind::Text {
                x: 1126.0,
                y: 23.0,
                width: 100.0,
                height: 22.0,
                content: "导出 SVG".into(),
                font_size: 14.0,
                bold: true,
                color: Rgba8::WHITE,
                align: TextAlign::Center,
            },
        ));
        for (i, (title, accent)) in [
            ("矢量路径引擎", Rgba8::rgb(0x1D, 0x9E, 0x75)),
            ("UI 组件画板", Rgba8::rgb(0x3B, 0x82, 0xF6)),
            ("分块位图画笔", Rgba8::rgb(0xF9, 0x73, 0x16)),
        ]
        .into_iter()
        .enumerate()
        {
            let x = 48.0 + i as f32 * 404.0;
            doc.layers.push(DesignNode::new(
                format!("功能卡片 {}", i + 1),
                NodeKind::Rect {
                    x,
                    y: 112.0,
                    width: 376.0,
                    height: 240.0,
                    radius: 18.0,
                    fill: Paint::solid(Rgba8::WHITE),
                    stroke: Some(StrokeStyle::new(Rgba8::rgb(0xDF, 0xE7, 0xE3), 1.5)),
                },
            ));
            doc.layers.push(DesignNode::new(
                format!("图标底色 {}", i + 1),
                NodeKind::Ellipse {
                    x: x + 28.0,
                    y: 140.0,
                    width: 48.0,
                    height: 48.0,
                    fill: Paint::solid(accent),
                    stroke: None,
                },
            ));
            doc.layers.push(DesignNode::new(
                format!("卡片标题 {}", i + 1),
                NodeKind::Text {
                    x: x + 28.0,
                    y: 210.0,
                    width: 320.0,
                    height: 30.0,
                    content: title.into(),
                    font_size: 20.0,
                    bold: true,
                    color: Rgba8::rgb(0x11, 0x18, 0x27),
                    align: TextAlign::Left,
                },
            ));
        }
        doc
    }

    fn starter_mobile_screen() -> Self {
        let mut doc = Self::blank(ArtboardPreset::Mobile390);
        doc.artboard.name = "移动端界面原型".into();
        doc.artboard.background = Rgba8::rgb(0xF8, 0xFA, 0xFC);

        doc.layers.push(DesignNode::new(
            "Hero 渐变卡",
            NodeKind::Rect {
                x: 20.0,
                y: 64.0,
                width: 350.0,
                height: 180.0,
                radius: 24.0,
                fill: Paint::LinearGradient {
                    start: [0.0, 0.0],
                    end: [1.0, 1.0],
                    from: Rgba8::rgb(0x1D, 0x9E, 0x75),
                    to: Rgba8::rgb(0x25, 0x63, 0xEB),
                },
                stroke: None,
            },
        ));
        doc.layers.push(DesignNode::new(
            "页面主标题",
            NodeKind::Text {
                x: 42.0,
                y: 96.0,
                width: 290.0,
                height: 36.0,
                content: "灵感画布 · Mobile".into(),
                font_size: 24.0,
                bold: true,
                color: Rgba8::WHITE,
                align: TextAlign::Left,
            },
        ));
        doc.layers.push(DesignNode::new(
            "内容卡片",
            NodeKind::Rect {
                x: 20.0,
                y: 268.0,
                width: 350.0,
                height: 320.0,
                radius: 20.0,
                fill: Paint::solid(Rgba8::WHITE),
                stroke: Some(StrokeStyle::new(Rgba8::rgb(0xE2, 0xE8, 0xF0), 1.5)),
            },
        ));
        doc
    }

    pub fn find_node(&self, id: &str) -> Option<&DesignNode> {
        self.layers.iter().find(|n| n.id == id)
    }

    pub fn find_node_mut(&mut self, id: &str) -> Option<&mut DesignNode> {
        self.layers.iter_mut().find(|n| n.id == id)
    }

    pub fn hit_test_top(&self, px: f32, py: f32) -> Option<String> {
        self.layers
            .iter()
            .rev()
            .find(|n| n.hit_test(px, py))
            .map(|n| n.id.clone())
    }

    /// Return all unlocked visible layer IDs intersecting the marquee rect `[x, y, w, h]`
    /// (raster layers use pixel-alpha intersection so transparent margins never steal selection).
    pub fn hit_test_rect(&self, rx: f32, ry: f32, rw: f32, rh: f32) -> Vec<String> {
        let rx1 = rx + rw;
        let ry1 = ry + rh;
        self.layers
            .iter()
            .filter(|n| {
                if !n.visible || n.locked {
                    return false;
                }
                if let NodeKind::Raster { bitmap } = &n.kind {
                    return bitmap.intersects_opaque_rect(rx, ry, rw, rh, 12);
                }
                let [x, y, w, h] = n.bounds();
                x <= rx1 && x + w >= rx && y <= ry1 && y + h >= ry
            })
            .map(|n| n.id.clone())
            .collect()
    }

    /// Union bounding box `[x, y, w, h]` of a set of layer IDs.
    pub fn union_bounds(&self, ids: &[String]) -> Option<[f32; 4]> {
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for id in ids {
            if let Some(node) = self.find_node(id) {
                let [x, y, w, h] = node.bounds();
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x + w);
                max_y = max_y.max(y + h);
            }
        }
        if min_x.is_finite() && max_x > min_x {
            Some([min_x, min_y, (max_x - min_x).max(4.0), (max_y - min_y).max(4.0)])
        } else {
            None
        }
    }

    /// Scale a multi-selected group of layers from `orig_union` to `new_union` using each node's
    /// original snapshot bounds (zero floating-point drift during interactive drags).
    pub fn scale_group_from_snapshot(
        &mut self,
        orig_union: [f32; 4],
        new_union: [f32; 4],
        snapshots: &[(String, [f32; 4])],
    ) {
        let [oux, ouy, ouw, ouh] = orig_union;
        let [nux, nuy, nuw, nuh] = new_union;
        let sx = if ouw > 0.001 { nuw / ouw } else { 1.0 };
        let sy = if ouh > 0.001 { nuh / ouh } else { 1.0 };
        for (id, [ox, oy, ow, oh]) in snapshots {
            if let Some(node) = self.find_node_mut(id)
                && !node.locked
            {
                let nx = nux + (*ox - oux) * sx;
                let ny = nuy + (*oy - ouy) * sy;
                let nw = (*ow * sx).max(4.0);
                let nh = (*oh * sy).max(4.0);
                node.set_bounds(nx, ny, nw, nh);
            }
        }
    }

    /// Evenly distribute 3+ selected layers along the horizontal or vertical axis.
    pub fn distribute_layers(&mut self, ids: &[String], horizontal: bool) -> bool {
        let mut items: Vec<(String, [f32; 4])> = ids
            .iter()
            .filter_map(|id| {
                let n = self.find_node(id)?;
                if n.locked {
                    return None;
                }
                Some((n.id.clone(), n.bounds()))
            })
            .collect();
        if items.len() < 3 {
            return false;
        }
        if horizontal {
            items.sort_by(|a, b| a.1[0].partial_cmp(&b.1[0]).unwrap_or(std::cmp::Ordering::Equal));
            let first_x = items.first().unwrap().1[0];
            let last_end = items.last().unwrap().1[0] + items.last().unwrap().1[2];
            let total_w: f32 = items.iter().map(|i| i.1[2]).sum();
            let gap = (last_end - first_x - total_w) / (items.len() - 1) as f32;
            let mut cursor = first_x;
            for (id, b) in items {
                let dx = cursor - b[0];
                if let Some(n) = self.find_node_mut(&id) {
                    n.translate(dx, 0.0);
                }
                cursor += b[2] + gap;
            }
        } else {
            items.sort_by(|a, b| a.1[1].partial_cmp(&b.1[1]).unwrap_or(std::cmp::Ordering::Equal));
            let first_y = items.first().unwrap().1[1];
            let last_end = items.last().unwrap().1[1] + items.last().unwrap().1[3];
            let total_h: f32 = items.iter().map(|i| i.1[3]).sum();
            let gap = (last_end - first_y - total_h) / (items.len() - 1) as f32;
            let mut cursor = first_y;
            for (id, b) in items {
                let dy = cursor - b[1];
                if let Some(n) = self.find_node_mut(&id) {
                    n.translate(0.0, dy);
                }
                cursor += b[3] + gap;
            }
        }
        true
    }

    /// Find the nearest non-clipped base layer underneath `layer_index` for Clipping Mask rendering.
    pub fn clip_base_index(&self, layer_index: usize) -> Option<usize> {
        let node = self.layers.get(layer_index)?;
        if !node.clip_to_below || layer_index == 0 {
            return None;
        }
        for i in (0..layer_index).rev() {
            if !self.layers[i].clip_to_below {
                return Some(i);
            }
        }
        None
    }
}
