//! Krita-inspired procedural multi-preset brush engine.
//! Supports elliptical/calligraphic nibs, Oklab wet-paint color mixing,
//! Color Dynamics (hue/value jitter), dry-brush broken edges, paper grain texture,
//! scatter dabs, flow/opacity buildup, and start/end stroke taper.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrushPresetId {
    #[default]
    InkPen,
    FlowLine,
    SoftAirbrush,
    CharcoalPencil,
    PencilHatch,
    CrossHatch,
    SmudgeBlender,
    ImpastoMix,
    PaletteKnife,
    FlatPainter,
    BristleRake,
    FoliageScatter,
    MarkerChisel,
    Watercolor,
    CleanWater,
    Calligraphy,
    SparkleScatter,
    SoftEraser,
}

impl BrushPresetId {
    pub const ALL: [Self; 18] = [
        Self::InkPen,
        Self::FlowLine,
        Self::SoftAirbrush,
        Self::CharcoalPencil,
        Self::PencilHatch,
        Self::CrossHatch,
        Self::SmudgeBlender,
        Self::ImpastoMix,
        Self::PaletteKnife,
        Self::FlatPainter,
        Self::BristleRake,
        Self::FoliageScatter,
        Self::MarkerChisel,
        Self::Watercolor,
        Self::CleanWater,
        Self::Calligraphy,
        Self::SparkleScatter,
        Self::SoftEraser,
    ];

    /// Presets whose elliptical tip follows the configured nib angle, not the path tangent.
    pub fn supports_nib_turn(self) -> bool {
        matches!(self, Self::CharcoalPencil | Self::InkPen | Self::FlowLine | Self::SoftAirbrush
            | Self::MarkerChisel | Self::Calligraphy | Self::FlatPainter)
    }

    pub fn is_hatch(self) -> bool {
        matches!(self, Self::PencilHatch | Self::CrossHatch)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::InkPen => "勾线硬笔",
            Self::FlowLine => "流线笔",
            Self::SoftAirbrush => "柔边喷枪",
            Self::CharcoalPencil => "素描炭笔",
            Self::PencilHatch => "素描排线",
            Self::CrossHatch => "交叉排线",
            Self::SmudgeBlender => "涂抹擦笔",
            Self::ImpastoMix => "厚涂混色",
            Self::PaletteKnife => "油画刮刀",
            Self::FlatPainter => "平头厚涂",
            Self::BristleRake => "鬃毛排毛",
            Self::FoliageScatter => "树影光斑",
            Self::MarkerChisel => "扁头马克笔",
            Self::Watercolor => "水彩晕染",
            Self::CleanWater => "水彩清水笔",
            Self::Calligraphy => "书法平尖",
            Self::SparkleScatter => "星尘散点",
            Self::SoftEraser => "柔边橡皮",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::InkPen => "锐利收尖 · 线稿",
            Self::FlowLine => "柳叶渐宽 · 独立浓淡",
            Self::SoftAirbrush => "羽化过渡 · 体积光",
            Self::CharcoalPencil => "纸纹颗粒 · 素描",
            Self::PencilHatch => "世界坐标 · 平行排线",
            Self::CrossHatch => "60° 菱形 · 暗部叠线",
            Self::SmudgeBlender => "揉匀明暗 · 擦笔",
            Self::ImpastoMix => "Oklab 湿混 · 暖冷块面",
            Self::PaletteKnife => "硬切飞白 · 刮刀肌理",
            Self::FlatPainter => "方头切面 · 皮肤厚涂",
            Self::BristleRake => "多股拉丝 · 发丝花瓣",
            Self::FoliageScatter => "斑驳叶影 · 阳光散点",
            Self::MarkerChisel => "斜角扁头 · 叠色",
            Self::Watercolor => "柔边低流量 · 晕染",
            Self::CleanWater => "0颜料加水 · 柔化洗亮",
            Self::Calligraphy => "35° 平尖 · 手写体",
            Self::SparkleScatter => "高间距散布 · 粒子",
            Self::SoftEraser => "柔和擦除 · 通道",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ink_pen" | "ink" | "pen" => Some(Self::InkPen),
            "flow_line" => Some(Self::FlowLine),
            "soft_airbrush" | "airbrush" => Some(Self::SoftAirbrush),
            "charcoal_pencil" | "charcoal" | "pencil" => Some(Self::CharcoalPencil),
            "pencil_hatch" | "hatch" | "hatching" | "sketch_hatch" => Some(Self::PencilHatch),
            "cross_hatch" | "crosshatch" | "diamond_hatch" => Some(Self::CrossHatch),
            "smudge_blender" | "smudge" | "blender" | "rub" => Some(Self::SmudgeBlender),
            "impasto_mix" | "mixer_brush" | "wet_impasto" | "oil_mix" | "oil_paint" => {
                Some(Self::ImpastoMix)
            }
            "palette_knife" | "knife" | "scraper" | "impasto_knife" => Some(Self::PaletteKnife),
            "flat_painter" | "flat_brush" | "impasto" | "square_chalk" => Some(Self::FlatPainter),
            "bristle_rake" | "bristle" | "rake" | "hair_brush" => Some(Self::BristleRake),
            "foliage_scatter" | "foliage" | "dappled" | "dappled_light" | "leaf_scatter" => {
                Some(Self::FoliageScatter)
            }
            "marker_chisel" | "marker" => Some(Self::MarkerChisel),
            "watercolor" | "water" => Some(Self::Watercolor),
            "clean_water" | "cleanwater" | "clear_water" | "water_brush" | "waterbrush"
            | "清水笔" => Some(Self::CleanWater),
            "calligraphy" | "flat" => Some(Self::Calligraphy),
            "sparkle_scatter" | "sparkle" | "scatter" => Some(Self::SparkleScatter),
            "soft_eraser" | "eraser" => Some(Self::SoftEraser),
            _ => None,
        }
    }

    pub fn default_settings(self) -> BrushSettings {
        let base = |preset: Self| BrushSettings {
            preset,
            radius: 12.0,
            hardness: 0.75,
            opacity: 0.8,
            spacing: 0.18,
            roundness: 1.0,
            angle_deg: 0.0,
            turn_deg: 0.0,
            flow: Default::default(),
            grain: 0.0,
            scatter: 0.0,
            taper: false,
            wet_mix: 0.0,
            hue_jitter: 0.0,
            value_jitter: 0.0,
            dry_edge: 0.0,
            water_load: 0.0,
            pigment_depletion: 0.0,
            watercolor: WatercolorTexture::default(),
        };
        match self {
            Self::InkPen => BrushSettings {
                radius: 4.5,
                hardness: 0.92,
                opacity: 1.0,
                spacing: 0.16,
                taper: true,
                ..base(self)
            },
            Self::FlowLine => BrushSettings {
                radius: 10.0,
                hardness: 0.8,
                opacity: 1.0,
                spacing: 0.12,
                ..base(self)
            },
            Self::SoftAirbrush => BrushSettings {
                radius: 26.0,
                hardness: 0.08,
                opacity: 0.22,
                spacing: 0.22,
                ..base(self)
            },
            Self::CharcoalPencil => BrushSettings {
                radius: 6.5,
                hardness: 0.58,
                opacity: 0.72,
                spacing: 0.24,
                roundness: 0.78,
                angle_deg: 25.0,
                grain: 0.68,
                scatter: 0.14,
                taper: true,
                dry_edge: 0.35,
                ..base(self)
            },
            Self::PencilHatch => BrushSettings {
                radius: 26.0,
                hardness: 0.36,
                opacity: 0.72,
                spacing: 0.24,
                roundness: 0.88,
                angle_deg: -45.0,
                grain: 0.65,
                scatter: 0.18,
                taper: true,
                ..base(self)
            },
            Self::CrossHatch => BrushSettings {
                radius: 24.0,
                hardness: 0.34,
                opacity: 0.76,
                spacing: 0.26,
                roundness: 0.88,
                angle_deg: -45.0,
                grain: 0.68,
                scatter: 0.20,
                taper: true,
                ..base(self)
            },
            Self::SmudgeBlender => BrushSettings {
                radius: 18.0,
                hardness: 0.22,
                opacity: 0.62,
                spacing: 0.16,
                roundness: 0.90,
                angle_deg: 20.0,
                grain: 0.22,
                taper: true,
                ..base(self)
            },
            Self::ImpastoMix => BrushSettings {
                radius: 24.0,
                hardness: 0.78,
                opacity: 0.84,
                spacing: 0.13,
                roundness: 0.44,
                angle_deg: -24.0,
                grain: 0.34,
                taper: true,
                wet_mix: 0.56,
                hue_jitter: 5.5,
                value_jitter: 0.07,
                dry_edge: 0.42,
                ..base(self)
            },
            Self::PaletteKnife => BrushSettings {
                radius: 28.0,
                hardness: 0.88,
                opacity: 0.90,
                spacing: 0.12,
                roundness: 0.24,
                angle_deg: -18.0,
                grain: 0.48,
                taper: false,
                wet_mix: 0.42,
                hue_jitter: 4.0,
                value_jitter: 0.09,
                dry_edge: 0.65,
                ..base(self)
            },
            Self::FlatPainter => BrushSettings {
                radius: 20.0,
                hardness: 0.76,
                opacity: 0.74,
                spacing: 0.14,
                roundness: 0.42,
                angle_deg: -24.0,
                grain: 0.28,
                taper: true,
                wet_mix: 0.28,
                hue_jitter: 3.5,
                value_jitter: 0.05,
                dry_edge: 0.30,
                ..base(self)
            },
            Self::BristleRake => BrushSettings {
                radius: 18.0,
                hardness: 0.72,
                opacity: 0.76,
                spacing: 0.14,
                roundness: 0.48,
                angle_deg: 0.0,
                grain: 0.26,
                scatter: 0.04,
                taper: true,
                wet_mix: 0.22,
                hue_jitter: 3.0,
                value_jitter: 0.06,
                dry_edge: 0.24,
                ..base(self)
            },
            Self::FoliageScatter => BrushSettings {
                radius: 22.0,
                hardness: 0.66,
                opacity: 0.62,
                spacing: 0.92,
                roundness: 0.78,
                grain: 0.20,
                scatter: 1.15,
                hue_jitter: 6.0,
                value_jitter: 0.08,
                dry_edge: 0.18,
                ..base(self)
            },
            Self::MarkerChisel => BrushSettings {
                radius: 16.0,
                hardness: 0.85,
                opacity: 0.34,
                spacing: 0.18,
                roundness: 0.36,
                angle_deg: -38.0,
                grain: 0.06,
                ..base(self)
            },
            Self::Watercolor => BrushSettings {
                radius: 22.0,
                hardness: 0.32,
                opacity: 0.30,
                spacing: 0.20,
                roundness: 0.88,
                angle_deg: 15.0,
                grain: 0.42,
                scatter: 0.05,
                wet_mix: 0.45,
                water_load: 0.65,
                pigment_depletion: 0.30,
                ..base(self)
            },
            Self::CleanWater => BrushSettings {
                radius: 24.0,
                hardness: 0.25,
                opacity: 0.58,
                spacing: 0.18,
                roundness: 0.90,
                angle_deg: 0.0,
                grain: 0.38,
                scatter: 0.03,
                wet_mix: 0.88,
                water_load: 0.92,
                pigment_depletion: 0.0,
                ..base(self)
            },
            Self::Calligraphy => BrushSettings {
                radius: 11.0,
                hardness: 0.94,
                opacity: 0.95,
                spacing: 0.12,
                roundness: 0.22,
                angle_deg: -35.0,
                taper: true,
                ..base(self)
            },
            Self::SparkleScatter => BrushSettings {
                radius: 7.0,
                hardness: 0.45,
                opacity: 0.82,
                spacing: 1.35,
                scatter: 1.85,
                hue_jitter: 8.0,
                ..base(self)
            },
            Self::SoftEraser => BrushSettings {
                radius: 18.0,
                hardness: 0.45,
                opacity: 0.85,
                spacing: 0.22,
                ..base(self)
            },
        }
    }
}

/// Independent watercolor material controls, normalized to 0..=1. Neutral settings
/// reproduce the original wash, including when reading older saved brushes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatercolorTexture {
    pub backrun_strength: f32,
    /// Small values give fine fractured rings, large values broad pools.
    pub backrun_scale: f32,
    pub sediment: f32,
    pub wet_edge: f32,
    pub capillary: f32,
    pub paper_roughness: f32,
}

impl Default for WatercolorTexture {
    fn default() -> Self {
        Self {
            backrun_strength: 0.5,
            backrun_scale: 0.5,
            sediment: 0.5,
            wet_edge: 0.5,
            capillary: 0.5,
            paper_roughness: 0.5,
        }
    }
}

impl WatercolorTexture {
    pub(crate) fn relief(self, height: f32) -> f32 {
        (height + (height - 0.5) * (2.0 * self.paper_roughness - 1.0)).clamp(0.0, 1.0)
    }

    pub fn normalized(self) -> Self {
        let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 };
        Self {
            backrun_strength: unit(self.backrun_strength),
            backrun_scale: unit(self.backrun_scale),
            sediment: unit(self.sediment),
            wet_edge: unit(self.wet_edge),
            capillary: unit(self.capillary),
            paper_roughness: unit(self.paper_roughness),
        }
    }
}

/// Material recipes, not separate brush tools. Applying one preserves size,
/// opacity, pressure, nib and other drawing controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatercolorStyle {
    Clear,
    Traditional,
    Granulating,
    WetOnWet,
    DryBrush,
}

impl WatercolorStyle {
    pub const ALL: [Self; 5] = [
        Self::Clear,
        Self::Traditional,
        Self::Granulating,
        Self::WetOnWet,
        Self::DryBrush,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Clear => "清透水彩",
            Self::Traditional => "传统水彩",
            Self::Granulating => "重颗粒水彩",
            Self::WetOnWet => "湿画法水彩",
            Self::DryBrush => "干笔水彩",
        }
    }

    pub fn apply(self, brush: &mut BrushSettings) {
        let (wet, water, depletion, dry, grain, texture) = match self {
            Self::Clear => (0.48, 0.72, 0.18, 0.0, 0.18, WatercolorTexture {
                backrun_strength: 0.08, backrun_scale: 0.78, sediment: 0.12,
                wet_edge: 0.18, capillary: 0.27, paper_roughness: 0.2,
            }),
            Self::Traditional => (0.90, 0.81, 0.30, 0.12, 0.54, WatercolorTexture {
                backrun_strength: 0.94, backrun_scale: 0.17, sediment: 0.62,
                wet_edge: 0.74, capillary: 0.42, paper_roughness: 0.58,
            }),
            Self::Granulating => (0.83, 0.74, 0.25, 0.24, 0.92, WatercolorTexture {
                backrun_strength: 0.96, backrun_scale: 0.10, sediment: 1.0,
                wet_edge: 0.82, capillary: 0.24, paper_roughness: 0.89,
            }),
            Self::WetOnWet => (1.0, 1.0, 0.16, 0.0, 0.38, WatercolorTexture {
                backrun_strength: 0.80, backrun_scale: 0.72, sediment: 0.40,
                wet_edge: 0.66, capillary: 1.0, paper_roughness: 0.43,
            }),
            Self::DryBrush => (0.0, 0.10, 0.78, 0.89, 0.85, WatercolorTexture {
                backrun_strength: 0.0, backrun_scale: 0.32, sediment: 0.78,
                wet_edge: 0.24, capillary: 0.0, paper_roughness: 0.97,
            }),
        };
        brush.wet_mix = wet;
        brush.water_load = water;
        brush.pigment_depletion = depletion;
        brush.dry_edge = dry;
        brush.grain = grain;
        brush.watercolor = texture;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BrushSettings {
    pub preset: BrushPresetId,
    /// Brush tip radius in artboard pixels (`1.0..=96.0`).
    pub radius: f32,
    /// Inner solid core ratio (`0.0..=1.0`).
    pub hardness: f32,
    /// Per-dab flow / opacity (`0.05..=1.0`).
    pub opacity: f32,
    /// Step spacing as a fraction of radius (`0.08..=2.5`).
    pub spacing: f32,
    /// Elliptical nib aspect ratio (`0.15..=1.0`; `< 1` produces flat/chisel nibs).
    pub roundness: f32,
    /// Nib rotation angle in degrees (`-90..=90`).
    pub angle_deg: f32,
    /// Mid-stroke nib turn in degrees. Zero keeps the original static tip.
    #[serde(default)]
    pub turn_deg: f32,
    #[serde(default)]
    pub flow: crate::flow::FlowProfile,
    /// Procedural paper grain strength (`0.0..=1.0`).
    pub grain: f32,
    /// Dab scatter jitter multiplier relative to radius (`0.0..=2.5`).
    pub scatter: f32,
    /// Taper stroke width smoothly near start & end of path.
    pub taper: bool,
    /// Wet pigment pickup for oil brushes; built-in watercolor uses 0 for dry glazing
    /// and 0..=1 for local diffusion, with a narrow capillary fringe at high water loads.
    #[serde(default)]
    pub wet_mix: f32,
    /// Color Dynamics: per-dab hue jitter in degrees (`0.0..=30.0`).
    #[serde(default)]
    pub hue_jitter: f32,
    /// Color Dynamics: per-dab brightness/value jitter (`0.0..=0.35`).
    #[serde(default)]
    pub value_jitter: f32,
    /// Dual-brush / dry-edge canvas tooth breakup (`0.0..=1.0`, creates organic "干笔飞白" edges).
    #[serde(default)]
    pub dry_edge: f32,
    /// Watercolor belly water content (`0.0..=1.0`, controls capillary diffusion, backrun blooms,
    /// and dry-brush breakup on paper peaks).
    #[serde(default)]
    pub water_load: f32,
    /// Watercolor tip pigment exhaustion along a stroke (`0.0..=1.0`, rich start to airy tail).
    #[serde(default)]
    pub pigment_depletion: f32,
    #[serde(default)]
    pub watercolor: WatercolorTexture,
}

impl BrushSettings {
    /// Signed excursion at mid-stroke; start and finish at the original angle.
    /// Use the same easing for the paint engine and the desktop preview.
    pub fn nib_angle_at(&self, progress: f32) -> f32 {
        if self.turn_deg == 0.0 || !self.preset.supports_nib_turn() {
            return self.angle_deg;
        }
        let t = progress.clamp(0.0, 1.0);
        let u = 2.0 * t.min(1.0 - t);
        self.angle_deg + self.turn_deg * u * u * (3.0 - 2.0 * u)
    }
}

impl Default for BrushSettings {
    fn default() -> Self {
        BrushPresetId::InkPen.default_settings()
    }
}
