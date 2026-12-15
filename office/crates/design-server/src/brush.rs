//! Krita-inspired procedural multi-preset brush engine.
//! Supports elliptical/calligraphic nibs, paper grain texture, scatter dabs,
//! flow/opacity buildup, and start/end stroke taper.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrushPresetId {
    #[default]
    InkPen,
    SoftAirbrush,
    CharcoalPencil,
    SmudgeBlender,
    MarkerChisel,
    Watercolor,
    Calligraphy,
    SparkleScatter,
    SoftEraser,
}

impl BrushPresetId {
    pub const ALL: [Self; 9] = [
        Self::InkPen,
        Self::SoftAirbrush,
        Self::CharcoalPencil,
        Self::SmudgeBlender,
        Self::MarkerChisel,
        Self::Watercolor,
        Self::Calligraphy,
        Self::SparkleScatter,
        Self::SoftEraser,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::InkPen => "勾线硬笔",
            Self::SoftAirbrush => "柔边喷枪",
            Self::CharcoalPencil => "素描炭笔",
            Self::SmudgeBlender => "涂抹擦笔",
            Self::MarkerChisel => "扁头马克笔",
            Self::Watercolor => "水彩晕染",
            Self::Calligraphy => "书法平尖",
            Self::SparkleScatter => "星尘散点",
            Self::SoftEraser => "柔边橡皮",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::InkPen => "锐利收尖 · 线稿",
            Self::SoftAirbrush => "羽化过渡 · 体积光",
            Self::CharcoalPencil => "纸纹颗粒 · 素描",
            Self::SmudgeBlender => "揉匀明暗 · 擦笔",
            Self::MarkerChisel => "斜角扁头 · 叠色",
            Self::Watercolor => "柔边低流量 · 晕染",
            Self::Calligraphy => "35° 平尖 · 手写体",
            Self::SparkleScatter => "高间距散布 · 粒子",
            Self::SoftEraser => "柔和擦除 · 通道",
        }
    }

    pub fn from_name(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "ink_pen" | "ink" | "pen" => Some(Self::InkPen),
            "soft_airbrush" | "airbrush" => Some(Self::SoftAirbrush),
            "charcoal_pencil" | "charcoal" | "pencil" => Some(Self::CharcoalPencil),
            "smudge_blender" | "smudge" | "blender" | "rub" => Some(Self::SmudgeBlender),
            "marker_chisel" | "marker" => Some(Self::MarkerChisel),
            "watercolor" | "water" => Some(Self::Watercolor),
            "calligraphy" | "flat" => Some(Self::Calligraphy),
            "sparkle_scatter" | "sparkle" | "scatter" => Some(Self::SparkleScatter),
            "soft_eraser" | "eraser" => Some(Self::SoftEraser),
            _ => None,
        }
    }

    pub fn default_settings(self) -> BrushSettings {
        match self {
            Self::InkPen => BrushSettings {
                preset: self,
                radius: 4.5,
                hardness: 0.92,
                opacity: 1.0,
                spacing: 0.16,
                roundness: 1.0,
                angle_deg: 0.0,
                grain: 0.0,
                scatter: 0.0,
                taper: true,
            },
            Self::SoftAirbrush => BrushSettings {
                preset: self,
                radius: 26.0,
                hardness: 0.08,
                opacity: 0.22,
                spacing: 0.22,
                roundness: 1.0,
                angle_deg: 0.0,
                grain: 0.0,
                scatter: 0.0,
                taper: false,
            },
            Self::CharcoalPencil => BrushSettings {
                preset: self,
                radius: 6.5,
                hardness: 0.58,
                opacity: 0.72,
                spacing: 0.24,
                roundness: 0.78,
                angle_deg: 25.0,
                grain: 0.68,
                scatter: 0.14,
                taper: true,
            },
            Self::SmudgeBlender => BrushSettings {
                preset: self,
                radius: 18.0,
                hardness: 0.22,
                opacity: 0.62,
                spacing: 0.16,
                roundness: 0.90,
                angle_deg: 20.0,
                grain: 0.22,
                scatter: 0.0,
                taper: true,
            },
            Self::MarkerChisel => BrushSettings {
                preset: self,
                radius: 16.0,
                hardness: 0.85,
                opacity: 0.34,
                spacing: 0.18,
                roundness: 0.36,
                angle_deg: -38.0,
                grain: 0.06,
                scatter: 0.0,
                taper: false,
            },
            Self::Watercolor => BrushSettings {
                preset: self,
                radius: 22.0,
                hardness: 0.32,
                opacity: 0.26,
                spacing: 0.24,
                roundness: 0.88,
                angle_deg: 15.0,
                grain: 0.36,
                scatter: 0.08,
                taper: false,
            },
            Self::Calligraphy => BrushSettings {
                preset: self,
                radius: 11.0,
                hardness: 0.94,
                opacity: 0.95,
                spacing: 0.12,
                roundness: 0.22,
                angle_deg: -35.0,
                grain: 0.0,
                scatter: 0.0,
                taper: true,
            },
            Self::SparkleScatter => BrushSettings {
                preset: self,
                radius: 7.0,
                hardness: 0.45,
                opacity: 0.82,
                spacing: 1.35,
                roundness: 1.0,
                angle_deg: 0.0,
                grain: 0.0,
                scatter: 1.85,
                taper: false,
            },
            Self::SoftEraser => BrushSettings {
                preset: self,
                radius: 18.0,
                hardness: 0.45,
                opacity: 0.85,
                spacing: 0.22,
                roundness: 1.0,
                angle_deg: 0.0,
                grain: 0.0,
                scatter: 0.0,
                taper: false,
            },
        }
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
    /// Procedural paper grain strength (`0.0..=1.0`).
    pub grain: f32,
    /// Dab scatter jitter multiplier relative to radius (`0.0..=2.5`).
    pub scatter: f32,
    /// Taper stroke width smoothly near start & end of path.
    pub taper: bool,
}

impl Default for BrushSettings {
    fn default() -> Self {
        BrushPresetId::InkPen.default_settings()
    }
}
