#![allow(dead_code)]

use cosmic_text::{
    Attrs, Buffer, CacheKeyFlags, Color, Family, FontSystem, Hinting, Metrics, Shaping, Style,
    SwashCache, Weight, Wrap,
};
use std::path::PathBuf;
use std::sync::Arc;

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

#[derive(Debug, Clone, Copy)]
pub struct SelectableGlyph {
    pub x0: f32,
    pub x1: f32,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Debug, Clone)]
pub struct SelectableLine {
    pub y_top: f32,
    pub y_bottom: f32,
    pub byte_start: usize,
    pub byte_end: usize,
    pub glyphs: Vec<SelectableGlyph>,
}

/// Lightweight logical-coordinate glyph map captured from `cosmic_text::Buffer`
/// for zero-cost mouse drag selection, double-click word select, and `Ctrl+C` copy.
#[derive(Debug, Clone, Default)]
pub struct SelectableTextLayout {
    pub plain_text: String,
    pub lines: Vec<SelectableLine>,
}

impl SelectableTextLayout {
    /// Extract exact logical-pixel line and glyph hit-test coordinates directly from a shaped
    /// `cosmic_text::Buffer` (zero extra shaping — matches `cryoglyph` GPU rendering 1:1).
    pub fn from_buffer(buffer: &Buffer) -> Self {
        let mut plain_text = String::new();
        let mut line_base_offsets = Vec::with_capacity(buffer.lines.len());
        for (i, line) in buffer.lines.iter().enumerate() {
            if i > 0 {
                plain_text.push('\n');
            }
            line_base_offsets.push(plain_text.len());
            plain_text.push_str(line.text());
        }

        let mut sel_lines = Vec::new();
        for run in buffer.layout_runs() {
            let base = line_base_offsets.get(run.line_i).copied().unwrap_or(0);
            let mut glyphs = Vec::with_capacity(run.glyphs.len());
            for g in run.glyphs {
                let b0 = (base + g.start).min(plain_text.len());
                let b1 = (base + g.end).min(plain_text.len());
                glyphs.push(SelectableGlyph {
                    x0: g.x,
                    x1: g.x + g.w,
                    byte_start: b0,
                    byte_end: b1,
                });
            }
            let line_start = glyphs.iter().map(|g| g.byte_start).min().unwrap_or(base);
            let line_end = glyphs
                .iter()
                .map(|g| g.byte_end)
                .max()
                .unwrap_or(line_start);
            sel_lines.push(SelectableLine {
                y_top: run.line_top,
                y_bottom: run.line_top + run.line_height,
                byte_start: line_start,
                byte_end: line_end,
                glyphs,
            });
        }
        Self {
            plain_text,
            lines: sel_lines,
        }
    }

    pub fn clamp_boundary(&self, idx: usize) -> usize {
        let mut i = idx.min(self.plain_text.len());
        while i > 0 && !self.plain_text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    /// Map a local logical coordinate `(x, y)` inside this text block to a UTF-8 byte index.
    pub fn hit_test(&self, x: f32, y: f32) -> usize {
        if self.lines.is_empty() || self.plain_text.is_empty() {
            return 0;
        }
        if y < self.lines[0].y_top {
            return 0;
        }
        let last = self.lines.last().unwrap();
        if y >= last.y_bottom {
            return self.plain_text.len();
        }
        let line = self
            .lines
            .iter()
            .find(|l| y >= l.y_top && y < l.y_bottom)
            .unwrap_or_else(|| {
                self.lines
                    .iter()
                    .min_by(|a, b| {
                        let da = ((a.y_top + a.y_bottom) * 0.5 - y).abs();
                        let db = ((b.y_top + b.y_bottom) * 0.5 - y).abs();
                        da.total_cmp(&db)
                    })
                    .unwrap()
            });

        if line.glyphs.is_empty() {
            return self.clamp_boundary(line.byte_start);
        }
        if x <= line.glyphs[0].x0 {
            return self.clamp_boundary(line.byte_start);
        }
        for g in &line.glyphs {
            let mid = (g.x0 + g.x1) * 0.5;
            if x < mid {
                return self.clamp_boundary(g.byte_start);
            }
            if x <= g.x1 {
                return self.clamp_boundary(g.byte_end);
            }
        }
        self.clamp_boundary(line.byte_end)
    }

    /// Compute `(x, y, w, h)` highlight rectangles in logical pixels for byte range `a..b`.
    pub fn selection_rects(&self, a: usize, b: usize) -> Vec<(f32, f32, f32, f32)> {
        let lo = self.clamp_boundary(a.min(b));
        let hi = self.clamp_boundary(a.max(b));
        if lo >= hi || self.lines.is_empty() {
            return Vec::new();
        }
        let mut rects = Vec::new();
        for line in &self.lines {
            if line.glyphs.is_empty() {
                if lo <= line.byte_start && hi > line.byte_start {
                    rects.push((0.0, line.y_top, 6.0, (line.y_bottom - line.y_top).max(1.0)));
                }
                continue;
            }
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            for g in &line.glyphs {
                if g.byte_end > lo && g.byte_start < hi {
                    min_x = min_x.min(g.x0);
                    max_x = max_x.max(g.x1);
                }
            }
            if min_x.is_finite() && max_x.is_finite() {
                let x0 = min_x.max(0.0);
                let w = (max_x - x0).max(2.0);
                rects.push((x0, line.y_top, w, (line.y_bottom - line.y_top).max(1.0)));
            }
        }
        rects
    }

    /// Expand a byte offset to a double-click word/token boundary (handles Latin identifiers & CJK).
    pub fn word_bounds_at(&self, idx: usize) -> (usize, usize) {
        let s = &self.plain_text;
        if s.is_empty() {
            return (0, 0);
        }
        let mut pos = self.clamp_boundary(idx);
        if pos >= s.len() {
            if let Some((last_i, _)) = s.char_indices().last() {
                pos = last_i;
            } else {
                return (0, 0);
            }
        }
        let ch = match s[pos..].chars().next() {
            Some(c) => c,
            None => return (0, s.len()),
        };
        #[derive(PartialEq, Eq, Clone, Copy)]
        enum Kind {
            Ident,
            Cjk,
            Space,
            Punct,
        }
        let classify = |c: char| -> Kind {
            if c.is_whitespace() {
                Kind::Space
            } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/') {
                Kind::Ident
            } else if is_east_asian_char(c) {
                Kind::Cjk
            } else {
                Kind::Punct
            }
        };
        let target = classify(ch);
        let mut start = pos;
        for (i, c) in s[..pos].char_indices().rev() {
            if classify(c) == target {
                start = i;
            } else {
                break;
            }
        }
        let mut end = pos + ch.len_utf8();
        for (off, c) in s[end..].char_indices() {
            if classify(c) == target {
                end = pos + ch.len_utf8() + off + c.len_utf8();
            } else {
                break;
            }
        }
        (start, end)
    }

    pub fn slice(&self, a: usize, b: usize) -> &str {
        let lo = self.clamp_boundary(a.min(b));
        let hi = self.clamp_boundary(a.max(b));
        if lo >= hi {
            ""
        } else {
            &self.plain_text[lo..hi]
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
    pub layout: Arc<SelectableTextLayout>,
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
            // `default_weight` already carries the exact requested weight (Normal/Medium/Semibold/Bold).
            bold: false,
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
        buffer.set_hinting(if config.disable_hinting {
            Hinting::Disabled
        } else {
            Hinting::Enabled
        });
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
            let weight = resolve_span_weight(default_weight, span.bold);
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

        // Compute tight logical bounding box AND capture exact glyph geometry for mouse selection.
        let mut measured_w: f32 = 1.0;
        let mut measured_h: f32 = 0.0;
        for run in buffer.layout_runs() {
            measured_w = measured_w.max(run.line_w);
            measured_h = measured_h.max(run.line_top + run.line_height);
        }
        let selectable_layout = Arc::new(SelectableTextLayout::from_buffer(&buffer));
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

        // Fill transparent edge neighbors with adjacent glyph RGB (keeping alpha == 0)
        // so GPU `FilterMethod::Linear` compositing never introduces dark/light halos on
        // fractional DPI displays (125% / 150% / 175% Windows scaling).
        bleed_transparent_rgb(&mut final_pixels, pixel_width, pixel_height);

        RasterizedText {
            pixels: final_pixels,
            pixel_width,
            pixel_height,
            logical_width: out_w as f32 / device_scale,
            logical_height: out_h as f32 / device_scale,
            layout: selectable_layout,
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

/// Resolve the effective font weight for a span without erasing Medium/Semibold weights.
pub fn resolve_span_weight(default_weight: Weight, span_bold: bool) -> Weight {
    if span_bold {
        if default_weight.0 >= Weight::BOLD.0 {
            default_weight
        } else {
            Weight::BOLD
        }
    } else {
        default_weight
    }
}

/// Dilate RGB from opaque/semi-transparent glyph pixels into immediately adjacent `alpha == 0`
/// texels (leaving their alpha at `0`). Prevents dark/gray bilinear fringes when the GPU samples
/// straight-alpha RGBA glyph bitmaps with `FilterMethod::Linear` on fractional DPI displays.
pub fn bleed_transparent_rgb(pixels: &mut [u8], width: u32, height: u32) {
    let w = width as usize;
    let h = height as usize;
    if w == 0 || h == 0 || pixels.len() < w * h * 4 {
        return;
    }
    let src = pixels.to_vec();
    for y in 0..h {
        let y0 = y.saturating_sub(1);
        let y1 = (y + 1).min(h - 1);
        for x in 0..w {
            let idx = (y * w + x) * 4;
            if src[idx + 3] != 0 {
                continue;
            }
            let x0 = x.saturating_sub(1);
            let x1 = (x + 1).min(w - 1);
            let mut sum_r = 0u32;
            let mut sum_g = 0u32;
            let mut sum_b = 0u32;
            let mut sum_a = 0u32;
            for ny in y0..=y1 {
                let row = ny * w;
                for nx in x0..=x1 {
                    let nidx = (row + nx) * 4;
                    let a = src[nidx + 3] as u32;
                    if a > 0 {
                        sum_r += src[nidx] as u32 * a;
                        sum_g += src[nidx + 1] as u32 * a;
                        sum_b += src[nidx + 2] as u32 * a;
                        sum_a += a;
                    }
                }
            }
            if sum_a > 0 {
                pixels[idx] = ((sum_r + sum_a / 2) / sum_a).min(255) as u8;
                pixels[idx + 1] = ((sum_g + sum_a / 2) / sum_a).min(255) as u8;
                pixels[idx + 2] = ((sum_b + sum_a / 2) / sum_a).min(255) as u8;
            }
        }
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
    load_extra_font_dirs_into_db(font_system.db_mut());
}

fn load_extra_font_dirs_into_db(db: &mut cosmic_text::fontdb::Database) {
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
            db.load_fonts_dir(&dir);
        }
    }
}

fn pick_first_matching_family(
    candidates: &[&'static str],
    mut has_family: impl FnMut(&str) -> bool,
    fallback: &'static str,
) -> &'static str {
    candidates
        .iter()
        .find(|f| has_family(f))
        .copied()
        .unwrap_or(fallback)
}

/// Resolve static platform UI and monospace family names once for native `iced::widget::text`,
/// aligned with `PptFontEngine` and `pptx-editor-engine` so Windows avoids legacy ClearType-hinted
/// `Microsoft YaHei UI` / `Consolas` distortion whenever modern sans/mono fonts are available.
pub fn resolve_ui_family_names_static() -> (&'static str, &'static str) {
    let mut db = cosmic_text::fontdb::Database::new();
    db.load_system_fonts();
    load_extra_font_dirs_into_db(&mut db);
    let has_family = |name: &str| {
        db.faces().any(|face| {
            face.families
                .iter()
                .any(|(f, _)| f.eq_ignore_ascii_case(name))
        })
    };

    #[cfg(target_os = "macos")]
    let ui_candidates = ["PingFang SC", "Hiragino Sans GB", "Noto Sans CJK SC", "Noto Sans SC"];
    #[cfg(target_os = "windows")]
    let ui_candidates = [
        "Noto Sans SC",
        "Noto Sans CJK SC",
        "Source Han Sans CN",
        "HarmonyOS Sans SC",
        "MiSans",
        "Segoe UI",
        "Microsoft YaHei UI",
    ];
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let ui_candidates = [
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "Source Han Sans CN",
        "WenQuanYi Micro Hei",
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
        "IBM Plex Mono",
        "JetBrains Mono",
        "Fira Code",
        "DejaVu Sans Mono",
    ];

    #[cfg(target_os = "macos")]
    let (ui_fallback, mono_fallback) = ("PingFang SC", "SF Mono");
    #[cfg(target_os = "windows")]
    let (ui_fallback, mono_fallback) = ("Segoe UI", "Consolas");
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let (ui_fallback, mono_fallback) = ("Noto Sans CJK SC", "IBM Plex Mono");

    let ui = pick_first_matching_family(&ui_candidates, has_family, ui_fallback);
    let mono = pick_first_matching_family(&mono_candidates, has_family, mono_fallback);
    (ui, mono)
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
        "HarmonyOS Sans SC",
        "MiSans",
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

    let cjk_ui = pick_first_matching_family(&cjk_candidates, has_family, "sans-serif").to_string();

    #[cfg(target_os = "macos")]
    let latin_candidates: &[&str] = &["SF Pro Text", "Inter", "IBM Plex Sans", "Helvetica Neue"];
    #[cfg(target_os = "windows")]
    let latin_candidates: &[&str] = if cjk_ui.starts_with("Noto Sans")
        || cjk_ui.starts_with("Source Han")
    {
        // Pair Noto Sans with Noto Sans SC so mixed CJK/Latin lines share x-height and stroke weight.
        &["Noto Sans", "Inter", "Segoe UI", "IBM Plex Sans", "Arial"]
    } else {
        &["Inter", "Segoe UI", "Noto Sans", "IBM Plex Sans", "Arial"]
    };
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let latin_candidates: &[&str] = &[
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

    let latin_ui = latin_candidates
        .iter()
        .find(|f| has_family(f))
        .copied()
        .unwrap_or(&cjk_ui)
        .to_string();
    let mono = pick_first_matching_family(&mono_candidates, has_family, "monospace").to_string();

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
    fn resolve_span_weight_preserves_semibold_and_promotes_bold_spans() {
        assert_eq!(
            resolve_span_weight(Weight::SEMIBOLD, false),
            Weight::SEMIBOLD
        );
        assert_eq!(resolve_span_weight(Weight::MEDIUM, false), Weight::MEDIUM);
        assert_eq!(resolve_span_weight(Weight::NORMAL, true), Weight::BOLD);
        assert_eq!(resolve_span_weight(Weight::BLACK, true), Weight::BLACK);
    }

    #[test]
    fn bleed_transparent_rgb_removes_black_fringe_on_dark_mode_edges() {
        // 2x1: left pixel is white opaque text, right pixel is transparent black
        let mut px = vec![240, 244, 242, 255, 0, 0, 0, 0];
        bleed_transparent_rgb(&mut px, 2, 1);
        // Right pixel must stay alpha == 0 while inheriting adjacent glyph RGB
        assert_eq!(&px[4..8], &[240, 244, 242, 0]);
        assert_eq!(&px[0..4], &[240, 244, 242, 255]);
    }

    #[test]
    fn pick_first_matching_family_respects_priority_and_fallback() {
        let candidates = ["Noto Sans SC", "Segoe UI", "Microsoft YaHei UI"];
        assert_eq!(
            pick_first_matching_family(&candidates, |f| f == "Noto Sans SC" || f == "Segoe UI", "Segoe UI"),
            "Noto Sans SC"
        );
        assert_eq!(
            pick_first_matching_family(&candidates, |f| f == "Segoe UI", "Microsoft YaHei UI"),
            "Segoe UI"
        );
        assert_eq!(
            pick_first_matching_family(&candidates, |_| false, "Segoe UI"),
            "Segoe UI"
        );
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
        assert_eq!(out.layout.plain_text, "你好 QuickAgent 2026");
        assert!(!out.layout.lines.is_empty());

        // Hit-testing left-to-right must span start -> middle -> end and yield valid UTF-8 slices
        let i0 = out.layout.hit_test(0.0, 10.0);
        let im = out.layout.hit_test(out.logical_width * 0.5, 10.0);
        let i1 = out.layout.hit_test(out.logical_width + 10.0, 10.0);
        assert_eq!(i0, 0);
        assert!(im > i0 && im < i1);
        assert_eq!(i1, out.layout.plain_text.len());
        assert_eq!(out.layout.slice(i0, i1), "你好 QuickAgent 2026");
        assert!(!out.layout.selection_rects(i0, im).is_empty());

        let (ws, we) = out.layout.word_bounds_at("你好 ".len() + 2);
        assert_eq!(out.layout.slice(ws, we), "QuickAgent");
    }
}
