//! Photoshop-grade Tone Curves (Monotone Cubic Hermite Spline RGB/R/G/B LUTs)
//! and 8-band Camera Raw HSL Color Mixer (Red, Orange, Yellow, Green, Aqua, Blue, Purple, Magenta).

use super::RgbaImageBuf;
use serde::{Deserialize, Serialize};

/// Per-hue-band adjustment matching Adobe Camera Raw / Lightroom HSL panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct HslBandAdjust {
    /// Hue shift in degrees (`-60.0..=60.0`).
    #[serde(default)]
    pub hue: f32,
    /// Saturation shift (`-1.0..=1.0`, `-1.0` = fully desaturated, `+1.0` = boosted).
    #[serde(default)]
    pub saturation: f32,
    /// Luminance shift (`-1.0..=1.0`, positive brightens this color band, negative deepens it).
    #[serde(default)]
    pub luminance: f32,
}

impl HslBandAdjust {
    pub fn is_zero(&self) -> bool {
        self.hue.abs() < 1e-3 && self.saturation.abs() < 1e-4 && self.luminance.abs() < 1e-4
    }
}

/// 8-band HSL mixer matching Photoshop Camera Raw.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HslMixer {
    #[serde(default)]
    pub red: HslBandAdjust,
    #[serde(default)]
    pub orange: HslBandAdjust,
    #[serde(default)]
    pub yellow: HslBandAdjust,
    #[serde(default)]
    pub green: HslBandAdjust,
    #[serde(default)]
    pub aqua: HslBandAdjust,
    #[serde(default)]
    pub blue: HslBandAdjust,
    #[serde(default)]
    pub purple: HslBandAdjust,
    #[serde(default)]
    pub magenta: HslBandAdjust,
}

impl HslMixer {
    pub fn is_identity(&self) -> bool {
        self.red.is_zero()
            && self.orange.is_zero()
            && self.yellow.is_zero()
            && self.green.is_zero()
            && self.aqua.is_zero()
            && self.blue.is_zero()
            && self.purple.is_zero()
            && self.magenta.is_zero()
    }

    fn bands(&self) -> [(f32, HslBandAdjust); 8] {
        // Standard ACR hue centers (degrees on 0..360 wheel)
        [
            (0.0, self.red),
            (30.0, self.orange),
            (60.0, self.yellow),
            (120.0, self.green),
            (180.0, self.aqua),
            (235.0, self.blue),
            (280.0, self.purple),
            (325.0, self.magenta),
        ]
    }
}

/// Photoshop RGB + Master Curves: control points are `[in_0_to_255, out_0_to_255]` (or normalized `0.0..=1.0`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToneCurves {
    /// Master luminance RGB curve control points.
    #[serde(default)]
    pub rgb: Vec<[f32; 2]>,
    /// Red channel curve control points.
    #[serde(default)]
    pub red: Vec<[f32; 2]>,
    /// Green channel curve control points.
    #[serde(default)]
    pub green: Vec<[f32; 2]>,
    /// Blue channel curve control points.
    #[serde(default)]
    pub blue: Vec<[f32; 2]>,
}

impl ToneCurves {
    pub fn is_identity(&self) -> bool {
        self.rgb.is_empty() && self.red.is_empty() && self.green.is_empty() && self.blue.is_empty()
    }
}

/// Combined Pro Color Grading parameters (Curves + 8-band HSL).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProColorGrade {
    #[serde(default)]
    pub curves: ToneCurves,
    #[serde(default)]
    pub hsl: HslMixer,
}

impl ProColorGrade {
    /// Built-in photographer presets for 1-click desktop & Agent grading.
    pub fn preset(name: &str) -> Option<Self> {
        match name {
            "film_warm" | "胶片暖调" => Some(Self {
                curves: ToneCurves {
                    // Lift black point slightly (fade matte shadows) + gentle S-curve
                    rgb: vec![[0.0, 14.0], [64.0, 58.0], [192.0, 202.0], [255.0, 248.0]],
                    red: vec![[0.0, 4.0], [128.0, 134.0], [255.0, 255.0]],
                    green: vec![],
                    blue: vec![[0.0, 12.0], [128.0, 122.0], [255.0, 240.0]],
                },
                hsl: HslMixer {
                    orange: HslBandAdjust {
                        hue: -4.0,
                        saturation: 0.12,
                        luminance: 0.10,
                    },
                    green: HslBandAdjust {
                        hue: 12.0,
                        saturation: -0.28,
                        luminance: -0.06,
                    },
                    blue: HslBandAdjust {
                        hue: -10.0,
                        saturation: -0.18,
                        luminance: -0.08,
                    },
                    ..Default::default()
                },
            }),
            "teal_orange" | "青橙电影" => Some(Self {
                curves: ToneCurves {
                    rgb: vec![[0.0, 8.0], [64.0, 54.0], [192.0, 206.0], [255.0, 252.0]],
                    red: vec![[0.0, 0.0], [140.0, 148.0], [255.0, 255.0]],
                    green: vec![],
                    blue: vec![[0.0, 16.0], [128.0, 130.0], [255.0, 238.0]],
                },
                hsl: HslMixer {
                    orange: HslBandAdjust {
                        hue: -5.0,
                        saturation: 0.22,
                        luminance: 0.08,
                    },
                    yellow: HslBandAdjust {
                        hue: -18.0,
                        saturation: -0.15,
                        luminance: 0.05,
                    },
                    aqua: HslBandAdjust {
                        hue: 6.0,
                        saturation: 0.25,
                        luminance: -0.06,
                    },
                    blue: HslBandAdjust {
                        hue: -18.0,
                        saturation: 0.20,
                        luminance: -0.12,
                    },
                    ..Default::default()
                },
            }),
            "japanese_fresh" | "日系清新" => Some(Self {
                curves: ToneCurves {
                    rgb: vec![[0.0, 18.0], [72.0, 82.0], [196.0, 212.0], [255.0, 255.0]],
                    red: vec![],
                    green: vec![[0.0, 4.0], [128.0, 132.0], [255.0, 255.0]],
                    blue: vec![[0.0, 18.0], [128.0, 135.0], [255.0, 255.0]],
                },
                hsl: HslMixer {
                    orange: HslBandAdjust {
                        hue: 2.0,
                        saturation: -0.10,
                        luminance: 0.16,
                    },
                    green: HslBandAdjust {
                        hue: 16.0,
                        saturation: -0.22,
                        luminance: 0.12,
                    },
                    blue: HslBandAdjust {
                        hue: -12.0,
                        saturation: 0.10,
                        luminance: 0.12,
                    },
                    ..Default::default()
                },
            }),
            "portrait_skin" | "人像通透肤色" => Some(Self {
                curves: ToneCurves {
                    rgb: vec![[0.0, 6.0], [64.0, 60.0], [190.0, 200.0], [255.0, 255.0]],
                    red: vec![],
                    green: vec![],
                    blue: vec![],
                },
                hsl: HslMixer {
                    red: HslBandAdjust {
                        hue: 5.0,
                        saturation: -0.10,
                        luminance: 0.08,
                    },
                    orange: HslBandAdjust {
                        hue: 3.0,
                        saturation: -0.12,
                        luminance: 0.18,
                    },
                    yellow: HslBandAdjust {
                        hue: -8.0,
                        saturation: -0.22,
                        luminance: 0.10,
                    },
                    ..Default::default()
                },
            }),
            _ => None,
        }
    }
}

/// Build a 256-entry LUT from Photoshop curve control points using Fritsch-Carlson
/// monotone cubic Hermite interpolation (guarantees zero ringing/overshoot).
pub fn build_curve_lut(points: &[[f32; 2]]) -> [u8; 256] {
    let mut lut = [0u8; 256];
    if points.is_empty() {
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = i as u8;
        }
        return lut;
    }

    // Auto-detect normalized 0..1 points vs 0..255 points.
    let max_coord = points
        .iter()
        .fold(0.0f32, |m, p| m.max(p[0].abs()).max(p[1].abs()));
    let scale = if max_coord <= 1.05 { 255.0 } else { 1.0 };

    let mut pts: Vec<[f32; 2]> = points
        .iter()
        .map(|p| {
            [
                (p[0] * scale).clamp(0.0, 255.0),
                (p[1] * scale).clamp(0.0, 255.0),
            ]
        })
        .collect();
    pts.sort_by(|a, b| a[0].partial_cmp(&b[0]).unwrap_or(std::cmp::Ordering::Equal));
    // Deduplicate near-identical X values (keep last).
    let mut clean: Vec<[f32; 2]> = Vec::with_capacity(pts.len() + 2);
    for p in pts {
        if let Some(last) = clean.last_mut()
            && (p[0] - last[0]).abs() < 0.5
        {
            *last = p;
            continue;
        }
        clean.push(p);
    }
    if clean[0][0] > 0.5 {
        clean.insert(0, [0.0, clean[0][1]]);
    }
    if clean.last().unwrap()[0] < 254.5 {
        let y_end = clean.last().unwrap()[1];
        clean.push([255.0, y_end]);
    }
    let n = clean.len();
    if n == 1 {
        let v = clean[0][1].round().clamp(0.0, 255.0) as u8;
        lut.fill(v);
        return lut;
    }

    // Secant slopes
    let mut h = vec![0.0f32; n - 1];
    let mut d = vec![0.0f32; n - 1];
    for i in 0..(n - 1) {
        h[i] = (clean[i + 1][0] - clean[i][0]).max(1e-4);
        d[i] = (clean[i + 1][1] - clean[i][1]) / h[i];
    }

    // Fritsch-Carlson tangents
    let mut m = vec![0.0f32; n];
    m[0] = d[0];
    m[n - 1] = d[n - 2];
    for i in 1..(n - 1) {
        if d[i - 1] * d[i] <= 0.0 {
            m[i] = 0.0;
        } else {
            m[i] = 0.5 * (d[i - 1] + d[i]);
        }
    }
    for i in 0..(n - 1) {
        if d[i].abs() < 1e-6 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
        } else {
            let a = m[i] / d[i];
            let b = m[i + 1] / d[i];
            let s = a * a + b * b;
            if s > 9.0 {
                let tau = 3.0 / s.sqrt();
                m[i] = tau * a * d[i];
                m[i + 1] = tau * b * d[i];
            }
        }
    }

    let mut seg = 0usize;
    for (x_u8, slot) in lut.iter_mut().enumerate() {
        let x = x_u8 as f32;
        while seg + 1 < n - 1 && x > clean[seg + 1][0] {
            seg += 1;
        }
        let t = ((x - clean[seg][0]) / h[seg]).clamp(0.0, 1.0);
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        let y = h00 * clean[seg][1]
            + h10 * h[seg] * m[seg]
            + h01 * clean[seg + 1][1]
            + h11 * h[seg] * m[seg + 1];
        *slot = y.round().clamp(0.0, 255.0) as u8;
    }
    lut
}

/// Apply Tone Curves (Master + R/G/B) and 8-band Camera Raw HSL grading to `src`,
/// optionally scoped by a single-channel `mask` (`0..=255`).
pub fn apply_pro_color_grade(
    src: &RgbaImageBuf,
    grade: &ProColorGrade,
    mask: Option<&[u8]>,
) -> RgbaImageBuf {
    let has_curves = !grade.curves.is_identity();
    let has_hsl = !grade.hsl.is_identity();
    if !has_curves && !has_hsl {
        return src.clone();
    }

    let lut_rgb = build_curve_lut(&grade.curves.rgb);
    let lut_r = build_curve_lut(&grade.curves.red);
    let lut_g = build_curve_lut(&grade.curves.green);
    let lut_b = build_curve_lut(&grade.curves.blue);
    let bands = grade.hsl.bands();

    let mut out = src.clone();
    let total = (src.width as usize) * (src.height as usize);
    for idx in 0..total {
        let m = match mask {
            Some(ms) if idx < ms.len() => ms[idx] as f32 / 255.0,
            _ => 1.0,
        };
        if m <= 1e-4 {
            continue;
        }
        let p = idx * 4;
        let orig_r = src.data[p];
        let orig_g = src.data[p + 1];
        let orig_b = src.data[p + 2];

        // 1. Tone Curves (per-channel then master RGB)
        let (mut r, mut g, mut b) = if has_curves {
            (
                lut_rgb[lut_r[orig_r as usize] as usize] as f32 / 255.0,
                lut_rgb[lut_g[orig_g as usize] as usize] as f32 / 255.0,
                lut_rgb[lut_b[orig_b as usize] as usize] as f32 / 255.0,
            )
        } else {
            (
                orig_r as f32 / 255.0,
                orig_g as f32 / 255.0,
                orig_b as f32 / 255.0,
            )
        };

        // 2. 8-Band Camera Raw HSL Color Mixer
        if has_hsl {
            let (h, s, l) = rgb_to_hsl(r, g, b);
            // Smoothly taper off HSL shifts on near-neutral grays so white walls/blacks stay clean.
            let chroma_gate = (s / 0.12).clamp(0.0, 1.0);
            if chroma_gate > 1e-3 {
                let mut dh = 0.0f32;
                let mut ds = 0.0f32;
                let mut dl = 0.0f32;
                for &(center, adj) in &bands {
                    if adj.is_zero() {
                        continue;
                    }
                    let dist = angular_distance_deg(h, center);
                    // Smooth 48-degree overlapping cosine window across adjacent bands
                    if dist < 48.0 {
                        let w_band = 0.5 * (1.0 + (std::f32::consts::PI * dist / 48.0).cos());
                        dh += adj.hue.clamp(-60.0, 60.0) * w_band;
                        ds += adj.saturation.clamp(-1.0, 1.0) * w_band;
                        dl += adj.luminance.clamp(-1.0, 1.0) * w_band;
                    }
                }
                let nh = (h + dh * chroma_gate).rem_euclid(360.0);
                let ns = if ds >= 0.0 {
                    (s + (1.0 - s) * ds * 0.75 * chroma_gate).clamp(0.0, 1.0)
                } else {
                    (s * (1.0 + ds * chroma_gate)).clamp(0.0, 1.0)
                };
                // Luminance shift scales smoothly with midtone chroma so pure white/black don't clip abruptly
                let l_factor = (4.0 * l * (1.0 - l)).sqrt() * chroma_gate;
                let nl = (l + dl * 0.35 * l_factor).clamp(0.0, 1.0);
                let (nr, ng, nb) = hsl_to_rgb(nh, ns, nl);
                r = nr;
                g = ng;
                b = nb;
            }
        }

        let nr_u8 = (r * 255.0).round().clamp(0.0, 255.0);
        let ng_u8 = (g * 255.0).round().clamp(0.0, 255.0);
        let nb_u8 = (b * 255.0).round().clamp(0.0, 255.0);

        if m >= 0.999 {
            out.data[p] = nr_u8 as u8;
            out.data[p + 1] = ng_u8 as u8;
            out.data[p + 2] = nb_u8 as u8;
        } else {
            let inv = 1.0 - m;
            out.data[p] = (orig_r as f32 * inv + nr_u8 * m).round().clamp(0.0, 255.0) as u8;
            out.data[p + 1] = (orig_g as f32 * inv + ng_u8 * m).round().clamp(0.0, 255.0) as u8;
            out.data[p + 2] = (orig_b as f32 * inv + nb_u8 * m).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

#[inline]
fn angular_distance_deg(a: f32, b: f32) -> f32 {
    let d = (a - b).abs() % 360.0;
    if d > 180.0 { 360.0 - d } else { d }
}

fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = 0.5 * (max + min);
    let delta = max - min;
    if delta < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = delta / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let mut h = if (max - r).abs() < 1e-6 {
        60.0 * (((g - b) / delta) % 6.0)
    } else if (max - g).abs() < 1e-6 {
        60.0 * (((b - r) / delta) + 2.0)
    } else {
        60.0 * (((r - g) / delta) + 4.0)
    };
    if h < 0.0 {
        h += 360.0;
    }
    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - 0.5 * c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (
        (r1 + m).clamp(0.0, 1.0),
        (g1 + m).clamp(0.0, 1.0),
        (b1 + m).clamp(0.0, 1.0),
    )
}
