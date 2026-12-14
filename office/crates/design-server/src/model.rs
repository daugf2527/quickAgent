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
}

impl BlendMode {
    pub const ALL: [Self; 4] = [Self::Normal, Self::Multiply, Self::Screen, Self::Overlay];

    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "正常",
            Self::Multiply => "正片叠底",
            Self::Screen => "滤色",
            Self::Overlay => "叠加",
        }
    }

    pub fn svg_css(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
            Self::Overlay => "overlay",
        }
    }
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
}

impl Paint {
    pub fn solid(color: Rgba8) -> Self {
        Self::Solid { color }
    }

    pub fn solid_color(&self) -> Option<Rgba8> {
        match self {
            Self::Solid { color } => Some(*color),
            Self::LinearGradient { from, .. } => Some(*from),
            Self::None => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StrokeStyle {
    pub color: Rgba8,
    pub width: f32,
    #[serde(default)]
    pub dashed: bool,
}

impl StrokeStyle {
    pub fn new(color: Rgba8, width: f32) -> Self {
        Self {
            color,
            width,
            dashed: false,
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
            kind,
        }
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
    }

    pub fn set_bounds(&mut self, nx: f32, ny: f32, nw: f32, nh: f32) {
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
    }

    pub fn hit_test(&self, px: f32, py: f32) -> bool {
        if !self.visible || self.locked {
            return false;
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
pub struct DesignDocument {
    pub version: u32,
    pub artboard: Artboard,
    pub layers: Vec<DesignNode>,
    #[serde(default = "default_swatches")]
    pub swatches: Vec<Rgba8>,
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
}

impl DesignTemplate {
    pub const ALL: [Self; 4] = [
        Self::VectorLeafIcon,
        Self::UiDashboardCard,
        Self::MobileAppScreen,
        Self::BlankSvg512,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::VectorLeafIcon => "SVG 矢量徽标",
            Self::UiDashboardCard => "桌面 UI 卡片",
            Self::MobileAppScreen => "移动端界面",
            Self::BlankSvg512 => "空白 512 画布",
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
        }
    }

    pub fn from_template(template: DesignTemplate) -> Self {
        match template {
            DesignTemplate::BlankSvg512 => Self::blank(ArtboardPreset::Icon512),
            DesignTemplate::VectorLeafIcon => Self::starter_svg_icon(),
            DesignTemplate::UiDashboardCard => Self::starter_ui_dashboard(),
            DesignTemplate::MobileAppScreen => Self::starter_mobile_screen(),
        }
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
            .find(|n| !n.is_raster() && n.hit_test(px, py))
            .map(|n| n.id.clone())
    }
}
