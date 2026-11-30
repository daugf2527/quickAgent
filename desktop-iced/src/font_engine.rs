use cosmic_text::{
    Attrs, Buffer, CacheKeyFlags, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache,
    Weight, Wrap,
};
use std::path::PathBuf;

/// Default oversampling factor adopted from `pptx-editor-engine` (`MAC_TEXT_OVERSAMPLE`).
pub const MAC_TEXT_OVERSAMPLE: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum DownsampleMode {
    /// Exact PPT-engine behavior: pass the 2x/3x oversampled bitmap directly to
    /// GPU linear filtering (`FilterMethod::Linear`), matching Canvas `drawImage`.
    GpuLinear,
    /// Rasterize at `oversample`x, then downsample on CPU with premultiplied-safe
    /// box averaging to exact 1:1 physical device pixels (zero bilinear halo).
    CpuSupersample,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRenderConfig {
    /// Physical display scale factor (e.g. 1.0, 1.25, 1.5, 2.0).
    pub device_scale: f32,
    /// Oversampling factor (1.0, 2.0 = PPT default, 3.0).
    pub oversample: f32,
    /// Disable font hinting (PPT-engine / macOS CoreText style).
    pub disable_hinting: bool,
    /// Alpha gamma curve for stem darkening / contrast tuning.
    /// `1.0` = neutral (exact PPT-engine output); `< 1.0` (e.g. `0.84`) thickens
    /// strokes on light backgrounds like macOS CoreText; `> 1.0` thins strokes.
    pub alpha_gamma: f32,
    /// How the oversampled bitmap is reduced to display pixels.
    pub downsample: DownsampleMode,
    /// Use separate Latin & CJK font families per span (matching PPT-engine).
    pub split_cjk_latin: bool,
}

impl Default for TextRenderConfig {
    fn default() -> Self {
        Self {
            device_scale: 1.0,
            oversample: MAC_TEXT_OVERSAMPLE,
            disable_hinting: true,
            alpha_gamma: 1.0,
            downsample: DownsampleMode::CpuSupersample,
            split_cjk_latin: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedFamilies {
    pub cjk_ui: String,
    pub latin_ui: String,
    pub mono: String,
}

#[derive(Debug, Clone)]
pub struct TextSpan<'a> {
    pub text: &'a str,
    pub color: [u8; 4],
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
}

#[allow(dead_code)]
impl<'a> TextSpan<'a> {
    pub fn plain(text: &'a str, color: [u8; 4]) -> Self {
        Self {
            text,
            color,
            bold: false,
            italic: false,
            mono: false,
        }
    }

    pub fn bold(text: &'a str, color: [u8; 4]) -> Self {
        Self {
            text,
            color,
            bold: true,
            italic: false,
            mono: false,
        }
    }

    pub fn mono(text: &'a str, color: [u8; 4]) -> Self {
        Self {
            text,
            color,
            bold: false,
            italic: false,
            mono: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RasterizedText {
    pub pixels: Vec<u8>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub logical_width: f32,
    pub logical_height: f32,
}

pub struct PptFontEngine {
    font_system: FontSystem,
    swash_cache: SwashCache,
    families: ResolvedFamilies,
}

impl PptFontEngine {
    pub fn new() -> Self {
        let mut font_system = FontSystem::new();
        load_extra_font_dirs(&mut font_system);
        let families = resolve_platform_families(&font_system);
        Self {
            font_system,
            swash_cache: SwashCache::new(),
            families,
        }
    }

    #[allow(dead_code)]
    pub fn families(&self) -> &ResolvedFamilies {
        &self.families
    }

    /// Rasterize a single-style text block.
    pub fn rasterize_text(
        &mut self,
        text: &str,
        font_size: f32,
        line_height: f32,
        max_width: f32,
        color: [u8; 4],
        weight: Weight,
        mono: bool,
        config: TextRenderConfig,
    ) -> RasterizedText {
        let spans = [TextSpan {
            text,
            color,
            bold: weight.0 >= Weight::SEMIBOLD.0,
            italic: false,
            mono,
        }];
        self.rasterize_spans_with_weight(
            &spans,
            font_size,
            line_height,
            max_width,
            weight,
            config,
        )
    }

    /// Rasterize a rich paragraph made of styled spans (mixed CJK/Latin/bold/code).
    pub fn rasterize_spans(
        &mut self,
        spans: &[TextSpan<'_>],
        font_size: f32,
        line_height: f32,
        max_width: f32,
        config: TextRenderConfig,
    ) -> RasterizedText {
        self.rasterize_spans_with_weight(
            spans,
            font_size,
            line_height,
            max_width,
            Weight::NORMAL,
            config,
        )
    }

    fn rasterize_spans_with_weight(
        &mut self,
        spans: &[TextSpan<'_>],
        font_size: f32,
        line_height: f32,
        max_width: f32,
        default_weight: Weight,
        config: TextRenderConfig,
    ) -> RasterizedText {
        let device_scale = config.device_scale.clamp(0.5, 4.0);
        let oversample = config.oversample.clamp(1.0, 4.0);
        let raster_scale = device_scale * oversample;
        let max_width = max_width.max(16.0);

        let metrics = Metrics::new(font_size.max(1.0), line_height.max(font_size).max(1.0));
        let mut buffer = Buffer::new(&mut self.font_system, metrics);
        buffer.set_wrap(Wrap::WordOrGlyph);
        buffer.set_size(Some(max_width), None);

        let flags = if config.disable_hinting {
            CacheKeyFlags::DISABLE_HINTING
        } else {
            CacheKeyFlags::empty()
        };

        let base_family = Family::Name(&self.families.cjk_ui);
        let base_attrs = Attrs::new()
            .family(base_family)
            .weight(default_weight)
            .cache_key_flags(flags);

        // Split spans into CJK vs Latin micro-runs when `split_cjk_latin` is enabled,
        // matching `pptx-editor-engine`'s `east_asian_font_family` vs `font_family`.
        let mut owned_runs: Vec<(String, Attrs<'_>)> = Vec::new();
        for span in spans {
            let weight = if span.bold {
                if default_weight.0 >= Weight::BOLD.0 {
                    default_weight
                } else {
                    Weight::BOLD
                }
            } else {
                default_weight
            };
            let style = if span.italic {
                Style::Italic
            } else {
                Style::Normal
            };
            let color = Color::rgba(span.color[0], span.color[1], span.color[2], span.color[3]);

            if span.mono {
                let attrs = Attrs::new()
                    .family(Family::Name(&self.families.mono))
                    .weight(weight)
                    .style(style)
                    .color(color)
                    .cache_key_flags(flags);
                owned_runs.push((span.text.to_string(), attrs));
            } else if config.split_cjk_latin {
                for (chunk, is_cjk) in split_by_script(span.text) {
                    let family_name = if is_cjk {
                        &self.families.cjk_ui
                    } else {
                        &self.families.latin_ui
                    };
                    let attrs = Attrs::new()
                        .family(Family::Name(family_name))
                        .weight(weight)
                        .style(style)
                        .color(color)
                        .cache_key_flags(flags);
                    owned_runs.push((chunk.to_string(), attrs));
                }
            } else {
                let attrs = Attrs::new()
                    .family(Family::Name(&self.families.cjk_ui))
                    .weight(weight)
                    .style(style)
                    .color(color)
                    .cache_key_flags(flags);
                owned_runs.push((span.text.to_string(), attrs));
            }
        }

        let rich_refs: Vec<(&str, Attrs<'_>)> = owned_runs
            .iter()
            .map(|(text, attrs)| (text.as_str(), attrs.clone()))
            .collect();

        buffer.set_rich_text(
            rich_refs,
            &base_attrs,
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(&mut self.font_system, false);

        // Compute tight logical bounding box from shaped layout runs.
        let mut measured_w: f32 = 1.0;
        let mut measured_h: f32 = 0.0;
        for run in buffer.layout_runs() {
            measured_w = measured_w.max(run.line_w);
            measured_h = measured_h.max(run.line_top + run.line_height);
        }
        let logical_width = measured_w.ceil().clamp(1.0, max_width);
        // Add a small vertical breathing pad (2px) so deep descenders never clip.
        let logical_height = (measured_h + 2.0).ceil().max(line_height.ceil());

        // Ensure integer output dimensions aligned with oversample factor for crisp CPU box-downsampling.
        let out_w = (logical_width * device_scale).ceil().max(1.0) as u32;
        let out_h = (logical_height * device_scale).ceil().max(1.0) as u32;
        let os_int = oversample.round().clamp(1.0, 4.0) as u32;
        let (hi_w, hi_h, effective_scale) = match config.downsample {
            DownsampleMode::CpuSupersample => {
                (out_w * os_int, out_h * os_int, device_scale * os_int as f32)
            }
            DownsampleMode::GpuLinear => (
                (logical_width * raster_scale).ceil().max(1.0) as u32,
                (logical_height * raster_scale).ceil().max(1.0) as u32,
                raster_scale,
            ),
        };

        let mut hi_pixels = vec![0_u8; (hi_w as usize) * (hi_h as usize) * 4];
        rasterize_buffer_ppt(
            &mut self.font_system,
            &mut self.swash_cache,
            &buffer,
            effective_scale,
            &mut hi_pixels,
            hi_w,
            hi_h,
        );

        let (mut final_pixels, pixel_width, pixel_height) = match config.downsample {
            DownsampleMode::CpuSupersample if os_int > 1 => (
                downsample_box_premul(&hi_pixels, hi_w, hi_h, os_int),
                out_w,
                out_h,
            ),
            _ => (hi_pixels, hi_w, hi_h),
        };

        if (config.alpha_gamma - 1.0).abs() > 0.005 {
            apply_alpha_gamma(&mut final_pixels, config.alpha_gamma);
        }

        RasterizedText {
            pixels: final_pixels,
            pixel_width,
            pixel_height,
            logical_width: out_w as f32 / device_scale,
            logical_height: out_h as f32 / device_scale,
        }
    }
}

/// Core PPT-engine glyph rasterization loop (`font_renderer.rs::rasterize_buffer`).
fn rasterize_buffer_ppt(
    font_system: &mut FontSystem,
    swash_cache: &mut SwashCache,
    buffer: &Buffer,
    raster_scale: f32,
    pixels: &mut [u8],
    bitmap_width: u32,
    bitmap_height: u32,
) {
    for run in buffer.layout_runs() {
        let baseline_y = (run.line_y * raster_scale).round() as i32;
        for glyph in run.glyphs.iter() {
            let physical = glyph.physical((0.0, 0.0), raster_scale);
            let color = glyph.color_opt.unwrap_or_else(|| Color::rgb(15, 20, 25));
            swash_cache.with_pixels(
                font_system,
                physical.cache_key,
                color,
                |offset_x, offset_y, pixel_color| {
                    let x = physical.x + offset_x;
                    let y = baseline_y + physical.y + offset_y;
                    if x < 0 || y < 0 || x >= bitmap_width as i32 || y >= bitmap_height as i32 {
                        return;
                    }
                    let index = ((y as u32 * bitmap_width + x as u32) * 4) as usize;
                    blend_pixel(pixels, index, pixel_with_text_alpha(pixel_color, color));
                },
            );
        }
    }
}

/// Exact port of `pptx-editor-engine/rust-engine/src/font_renderer.rs::pixel_with_text_alpha`.
pub fn pixel_with_text_alpha(pixel: Color, text_color: Color) -> Color {
    let alpha = (pixel.a() as u32 * text_color.a() as u32 + 127) / 255;
    Color::rgba(pixel.r(), pixel.g(), pixel.b(), alpha as u8)
}

/// Exact port of `pptx-editor-engine/rust-engine/src/font_renderer.rs::blend_pixel`.
pub fn blend_pixel(target: &mut [u8], index: usize, color: Color) {
    let source_alpha = color.a() as f32 / 255.0;
    if source_alpha <= 0.0 {
        return;
    }
    let destination_alpha = target[index + 3] as f32 / 255.0;
    let output_alpha = source_alpha + destination_alpha * (1.0 - source_alpha);
    if output_alpha <= 0.0 {
        return;
    }
    for (offset, source) in [color.r(), color.g(), color.b()].iter().enumerate() {
        let destination = target[index + offset] as f32;
        target[index + offset] = (((*source as f32 * source_alpha)
            + destination * destination_alpha * (1.0 - source_alpha))
            / output_alpha)
            .round() as u8;
    }
    target[index + 3] = (output_alpha * 255.0).round() as u8;
}

/// Premultiplied-safe box filter from `(out_w * factor, out_h * factor)` down to `(out_w, out_h)`.
/// Preserves pure foreground RGB on semi-transparent edges (no dark/white halo on any background).
pub fn downsample_box_premul(src: &[u8], src_w: u32, src_h: u32, factor: u32) -> Vec<u8> {
    let f = factor.max(1) as usize;
    let dst_w = (src_w as usize) / f;
    let dst_h = (src_h as usize) / f;
    let mut dst = vec![0_u8; dst_w * dst_h * 4];
    let inv_area = 1.0 / ((f * f) as f32);

    for dy in 0..dst_h {
        for dx in 0..dst_w {
            let mut sum_r = 0.0_f32;
            let mut sum_g = 0.0_f32;
            let mut sum_b = 0.0_f32;
            let mut sum_a = 0.0_f32;
            for sy in 0..f {
                let row = (dy * f + sy) * (src_w as usize);
                for sx in 0..f {
                    let idx = (row + dx * f + sx) * 4;
                    let a = src[idx + 3] as f32 / 255.0;
                    if a > 0.0 {
                        sum_r += src[idx] as f32 * a;
                        sum_g += src[idx + 1] as f32 * a;
                        sum_b += src[idx + 2] as f32 * a;
                        sum_a += a;
                    }
                }
            }
            let out_a = sum_a * inv_area;
            if out_a > 0.0 {
                let out_idx = (dy * dst_w + dx) * 4;
                dst[out_idx] = (sum_r / sum_a).round().clamp(0.0, 255.0) as u8;
                dst[out_idx + 1] = (sum_g / sum_a).round().clamp(0.0, 255.0) as u8;
                dst[out_idx + 2] = (sum_b / sum_a).round().clamp(0.0, 255.0) as u8;
                dst[out_idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    dst
}

/// Optional perceptual stem-darkening / contrast curve on glyph alpha channel.
pub fn apply_alpha_gamma(pixels: &mut [u8], gamma: f32) {
    let g = gamma.clamp(0.4, 2.5);
    let mut lut = [0_u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let v = (i as f32 / 255.0).powf(g);
        *slot = (v * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    for chunk in pixels.chunks_exact_mut(4) {
        chunk[3] = lut[chunk[3] as usize];
    }
}

pub fn is_east_asian_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x2FFF
            | 0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3100..=0x312F
            | 0x3130..=0x318F
            | 0x31A0..=0x31BF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF01..=0xFF65
    )
}

/// Split text into contiguous CJK vs non-CJK runs so Latin keeps its native metrics
/// while CJK renders with crisp East Asian strokes.
pub fn split_by_script(text: &str) -> Vec<(&str, bool)> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut result = Vec::new();
    let mut iter = text.char_indices();
    let Some((_, first_ch)) = iter.next() else {
        return result;
    };
    let mut start = 0;
    let mut current_cjk = is_east_asian_char(first_ch);
    for (idx, ch) in iter {
        // Keep spaces/digits attached to their preceding script to avoid micro-fragmenting kerning.
        if ch == ' ' {
            continue;
        }
        let is_cjk = is_east_asian_char(ch);
        if is_cjk != current_cjk {
            result.push((&text[start..idx], current_cjk));
            start = idx;
            current_cjk = is_cjk;
        }
    }
    result.push((&text[start..], current_cjk));
    result
}

fn load_extra_font_dirs(font_system: &mut FontSystem) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(env_dir) = std::env::var("QUICKAGENT_FONT_DIR") {
        for part in std::env::split_paths(&env_dir) {
            if !part.as_os_str().is_empty() {
                dirs.push(part);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        dirs.push(parent.join("fonts"));
    }
    for dir in dirs {
        if dir.is_dir() {
            font_system.db_mut().load_fonts_dir(&dir);
        }
    }
}

fn resolve_platform_families(font_system: &FontSystem) -> ResolvedFamilies {
    let db = font_system.db();
    let has_family = |name: &str| {
        db.faces().any(|face| {
            face.families
                .iter()
                .any(|(f, _)| f.eq_ignore_ascii_case(name))
        })
    };

    #[cfg(target_os = "macos")]
    let cjk_candidates = [
        "PingFang SC",
        "Hiragino Sans GB",
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "Source Han Sans CN",
    ];
    #[cfg(target_os = "windows")]
    let cjk_candidates = [
        "Noto Sans SC",
        "Noto Sans CJK SC",
        "Source Han Sans CN",
        "Microsoft YaHei UI",
        "Microsoft YaHei",
        "SimHei",
    ];
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let cjk_candidates = [
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "Source Han Sans CN",
        "WenQuanYi Micro Hei",
        "Droid Sans Fallback",
    ];

    #[cfg(target_os = "macos")]
    let latin_candidates = ["SF Pro Text", "Inter", "IBM Plex Sans", "Helvetica Neue"];
    #[cfg(target_os = "windows")]
    let latin_candidates = ["Inter", "Segoe UI", "Noto Sans", "IBM Plex Sans", "Arial"];
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let latin_candidates = [
        "Inter",
        "IBM Plex Sans",
        "Noto Sans",
        "Ubuntu",
        "DejaVu Sans",
    ];

    #[cfg(target_os = "macos")]
    let mono_candidates = ["SF Mono", "JetBrains Mono", "IBM Plex Mono", "Menlo"];
    #[cfg(target_os = "windows")]
    let mono_candidates = [
        "Cascadia Mono",
        "JetBrains Mono",
        "IBM Plex Mono",
        "Consolas",
    ];
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let mono_candidates = [
        "JetBrains Mono",
        "IBM Plex Mono",
        "Fira Code",
        "DejaVu Sans Mono",
    ];

    let cjk_ui = cjk_candidates
        .iter()
        .find(|f| has_family(f))
        .copied()
        .unwrap_or("sans-serif")
        .to_string();
    let latin_ui = latin_candidates
        .iter()
        .find(|f| has_family(f))
        .copied()
        .unwrap_or(&cjk_ui)
        .to_string();
    let mono = mono_candidates
        .iter()
        .find(|f| has_family(f))
        .copied()
        .unwrap_or("monospace")
        .to_string();

    ResolvedFamilies {
        cjk_ui,
        latin_ui,
        mono,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_by_script_handles_mixed_zh_en() {
        let runs = split_by_script("中文渲染 iced 0.14 清晰度测试");
        assert_eq!(
            runs,
            vec![
                ("中文渲染 ", true),
                ("iced 0.14 ", false),
                ("清晰度测试", true),
            ]
        );
    }

    #[test]
    fn downsample_box_premul_preserves_rgb_without_dark_fringe() {
        // 2x2 block: 1 white opaque pixel + 3 transparent black pixels
        let src = vec![
            255, 255, 255, 255, // (0,0)
            0, 0, 0, 0, // (1,0)
            0, 0, 0, 0, // (0,1)
            0, 0, 0, 0, // (1,1)
        ];
        let dst = downsample_box_premul(&src, 2, 2, 2);
        // Must remain pure white RGB (255,255,255) at 25% alpha (~64), never muddy gray (64,64,64,64).
        assert_eq!(dst[0], 255);
        assert_eq!(dst[1], 255);
        assert_eq!(dst[2], 255);
        assert!((dst[3] as i32 - 64).abs() <= 1);
    }

    #[test]
    fn rasterize_produces_non_empty_bitmap() {
        let mut engine = PptFontEngine::new();
        let out = engine.rasterize_text(
            "你好 QuickAgent 2026",
            14.0,
            22.0,
            320.0,
            [15, 20, 25, 255],
            Weight::NORMAL,
            false,
            TextRenderConfig::default(),
        );
        assert!(out.pixel_width > 10);
        assert!(out.pixel_height >= 20);
        assert!(out.pixels.chunks_exact(4).any(|px| px[3] > 128));
    }
}
