use crate::font_engine::{DownsampleMode, PptFontEngine, TextRenderConfig, TextSpan};
use crate::theme::PaperTone;
use crate::widgets::CachedMacText;
use cosmic_text::Weight as CosmicWeight;
use iced::Element;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

const MAX_CACHE_ENTRIES: usize = 1024;

/// Bounded O(1) cache of Mac-2x oversampled text bitmaps usable directly from `view(&self)`.
pub struct MacTextCache {
    inner: RefCell<CacheInner>,
}

struct CacheInner {
    engine: PptFontEngine,
    entries: HashMap<u64, CachedMacText>,
    order: Vec<u64>,
    tone: PaperTone,
    scale_factor: f32,
}

impl MacTextCache {
    pub fn new(tone: PaperTone, scale_factor: f32) -> Self {
        Self {
            inner: RefCell::new(CacheInner {
                engine: PptFontEngine::new(),
                entries: HashMap::with_capacity(128),
                order: Vec::with_capacity(128),
                tone,
                scale_factor,
            }),
        }
    }

    pub fn sync_display(&self, tone: PaperTone, scale_factor: f32) {
        let mut inner = self.inner.borrow_mut();
        if inner.tone != tone || (inner.scale_factor - scale_factor).abs() > 0.02 {
            inner.tone = tone;
            inner.scale_factor = scale_factor.clamp(1.0, 3.0);
            inner.entries.clear();
            inner.order.clear();
        }
    }

    fn config_of(inner: &CacheInner) -> TextRenderConfig {
        let p = inner.tone.palette();
        TextRenderConfig {
            device_scale: inner.scale_factor.clamp(1.0, 3.0),
            oversample: 2.0,
            disable_hinting: true,
            alpha_gamma: p.default_gamma,
            downsample: DownsampleMode::CpuSupersample,
            split_cjk_latin: true,
        }
    }

    fn selection_color(tone: PaperTone) -> iced::Color {
        if tone.is_dark() {
            iced::Color::from_rgba8(0x29, 0xBE, 0x8F, 0.34)
        } else {
            iced::Color::from_rgba8(0x1D, 0x9E, 0x75, 0.24)
        }
    }

    pub fn render_text<'a, M: 'a>(
        &self,
        text: &str,
        font_size: f32,
        line_height: f32,
        max_width: f32,
        color: [u8; 4],
        weight: CosmicWeight,
        mono: bool,
    ) -> Element<'a, M> {
        self.render_text_inner(text, font_size, line_height, max_width, color, weight, mono, false)
    }

    /// Render crisp Mac-2x text with native mouse drag-to-select & `Ctrl+C` / `Cmd+C` copy.
    /// Automatically splits very long text (>1400 chars) on line boundaries so huge messages
    /// and code blocks stay 100% mouse-selectable without exceeding GPU texture limits.
    pub fn render_selectable_text<'a, M: 'a>(
        &self,
        text: &str,
        font_size: f32,
        line_height: f32,
        max_width: f32,
        color: [u8; 4],
        weight: CosmicWeight,
        mono: bool,
    ) -> Element<'a, M> {
        if text.chars().count() > 1400 {
            let mut col = iced::widget::column![].spacing(0);
            let mut chunk = String::new();
            let mut chunk_chars = 0usize;
            for line in text.split('\n') {
                let line_chars = line.chars().count();
                if chunk_chars > 0 && chunk_chars + line_chars + 1 > 900 {
                    col = col.push(self.render_text_inner(
                        &chunk,
                        font_size,
                        line_height,
                        max_width,
                        color,
                        weight,
                        mono,
                        true,
                    ));
                    chunk.clear();
                    chunk_chars = 0;
                }
                if chunk_chars > 0 {
                    chunk.push('\n');
                    chunk_chars += 1;
                }
                // Handle single ultra-long line without newlines
                if line_chars > 900 {
                    for part in split_char_chunks(line, 900) {
                        if !chunk.is_empty() {
                            col = col.push(self.render_text_inner(
                                &chunk,
                                font_size,
                                line_height,
                                max_width,
                                color,
                                weight,
                                mono,
                                true,
                            ));
                            chunk.clear();
                            chunk_chars = 0;
                        }
                        col = col.push(self.render_text_inner(
                            part,
                            font_size,
                            line_height,
                            max_width,
                            color,
                            weight,
                            mono,
                            true,
                        ));
                    }
                } else {
                    chunk.push_str(line);
                    chunk_chars += line_chars;
                }
            }
            if !chunk.is_empty() {
                col = col.push(self.render_text_inner(
                    &chunk,
                    font_size,
                    line_height,
                    max_width,
                    color,
                    weight,
                    mono,
                    true,
                ));
            }
            return col.into();
        }
        self.render_text_inner(text, font_size, line_height, max_width, color, weight, mono, true)
    }

    fn render_text_inner<'a, M: 'a>(
        &self,
        text: &str,
        font_size: f32,
        line_height: f32,
        max_width: f32,
        color: [u8; 4],
        weight: CosmicWeight,
        mono: bool,
        selectable: bool,
    ) -> Element<'a, M> {
        // Guard against massive single-block text exceeding safe GPU texture heights.
        if text.chars().count() > 1400 {
            let mut t = iced::widget::text(text.to_string())
                .size(font_size)
                .shaping(iced::widget::text::Shaping::Advanced)
                .color(crate::theme::rgba(color))
                .width(iced::Length::Fixed(max_width));
            if mono {
                t = t.font(crate::views::mono_font());
            } else if weight.0 >= 700 {
                t = t.font(crate::views::bold_font());
            } else if weight.0 >= 600 {
                t = t.font(crate::views::semibold_font());
            } else {
                t = t.font(crate::views::ui_font());
            }
            return t.into();
        }
        let mut inner = self.inner.borrow_mut();
        let sel_color = Self::selection_color(inner.tone);
        let key = hash_plain(
            text,
            font_size,
            line_height,
            max_width,
            color,
            weight.0,
            mono,
            inner.tone,
            inner.scale_factor,
        );
        if let Some(hit) = inner.entries.get(&key) {
            return if selectable {
                hit.view_selectable(sel_color)
            } else {
                hit.view()
            };
        }
        let cfg = Self::config_of(&inner);
        let cached: CachedMacText = inner
            .engine
            .rasterize_text(text, font_size, line_height, max_width, color, weight, mono, cfg)
            .into();
        let view = if selectable {
            cached.view_selectable(sel_color)
        } else {
            cached.view()
        };
        insert_bounded(&mut inner, key, cached);
        view
    }

    #[allow(dead_code)]
    pub fn render_spans<'a, M: 'a>(
        &self,
        spans: &[TextSpan<'_>],
        font_size: f32,
        line_height: f32,
        max_width: f32,
    ) -> Element<'a, M> {
        self.render_spans_inner(spans, font_size, line_height, max_width, false)
    }

    /// Render crisp rich-styled spans with native mouse drag-to-select & `Ctrl+C` / `Cmd+C` copy.
    pub fn render_selectable_spans<'a, M: 'a>(
        &self,
        spans: &[TextSpan<'_>],
        font_size: f32,
        line_height: f32,
        max_width: f32,
    ) -> Element<'a, M> {
        let total_chars: usize = spans.iter().map(|s| s.text.chars().count()).sum();
        if total_chars > 1400 {
            let joined: String = spans.iter().map(|s| s.text).collect();
            let c = spans
                .first()
                .map(|s| s.color)
                .unwrap_or([0x13, 0x19, 0x18, 0xFF]);
            return self.render_selectable_text(
                &joined,
                font_size,
                line_height,
                max_width,
                c,
                CosmicWeight::NORMAL,
                false,
            );
        }
        self.render_spans_inner(spans, font_size, line_height, max_width, true)
    }

    fn render_spans_inner<'a, M: 'a>(
        &self,
        spans: &[TextSpan<'_>],
        font_size: f32,
        line_height: f32,
        max_width: f32,
        selectable: bool,
    ) -> Element<'a, M> {
        let total_chars: usize = spans.iter().map(|s| s.text.chars().count()).sum();
        if total_chars > 1400 {
            let joined: String = spans.iter().map(|s| s.text).collect();
            let c = spans
                .first()
                .map(|s| s.color)
                .unwrap_or([0x13, 0x19, 0x18, 0xFF]);
            return iced::widget::text(joined)
                .size(font_size)
                .font(crate::views::ui_font())
                .shaping(iced::widget::text::Shaping::Advanced)
                .color(crate::theme::rgba(c))
                .width(iced::Length::Fixed(max_width))
                .into();
        }
        let mut inner = self.inner.borrow_mut();
        let sel_color = Self::selection_color(inner.tone);
        let key = hash_spans(spans, font_size, line_height, max_width, inner.tone, inner.scale_factor);
        if let Some(hit) = inner.entries.get(&key) {
            return if selectable {
                hit.view_selectable(sel_color)
            } else {
                hit.view()
            };
        }
        let cfg = Self::config_of(&inner);
        let cached: CachedMacText = inner
            .engine
            .rasterize_spans(spans, font_size, line_height, max_width, cfg)
            .into();
        let view = if selectable {
            cached.view_selectable(sel_color)
        } else {
            cached.view()
        };
        insert_bounded(&mut inner, key, cached);
        view
    }
}

fn split_char_chunks(s: &str, max_chars: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut count = 0usize;
    for (i, _) in s.char_indices() {
        if count >= max_chars {
            out.push(&s[start..i]);
            start = i;
            count = 0;
        }
        count += 1;
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

fn insert_bounded(inner: &mut CacheInner, key: u64, value: CachedMacText) {
    if inner.entries.len() >= MAX_CACHE_ENTRIES {
        let evict_count = MAX_CACHE_ENTRIES / 4;
        for old_key in inner.order.drain(..evict_count.min(inner.order.len())) {
            inner.entries.remove(&old_key);
        }
    }
    inner.entries.insert(key, value);
    inner.order.push(key);
}

#[allow(clippy::too_many_arguments)]
fn hash_plain(
    text: &str,
    font_size: f32,
    line_height: f32,
    max_width: f32,
    color: [u8; 4],
    weight: u16,
    mono: bool,
    tone: PaperTone,
    scale: f32,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    0u8.hash(&mut h);
    text.hash(&mut h);
    (font_size * 10.0).round().to_bits().hash(&mut h);
    (line_height * 10.0).round().to_bits().hash(&mut h);
    (max_width.round() as i32).hash(&mut h);
    color.hash(&mut h);
    weight.hash(&mut h);
    mono.hash(&mut h);
    tone.hash(&mut h);
    (scale * 100.0).round().to_bits().hash(&mut h);
    h.finish()
}

fn hash_spans(
    spans: &[TextSpan<'_>],
    font_size: f32,
    line_height: f32,
    max_width: f32,
    tone: PaperTone,
    scale: f32,
) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    1u8.hash(&mut h);
    for s in spans {
        s.text.hash(&mut h);
        s.color.hash(&mut h);
        s.bold.hash(&mut h);
        s.italic.hash(&mut h);
        s.mono.hash(&mut h);
    }
    (font_size * 10.0).round().to_bits().hash(&mut h);
    (line_height * 10.0).round().to_bits().hash(&mut h);
    (max_width.round() as i32).hash(&mut h);
    tone.hash(&mut h);
    (scale * 100.0).round().to_bits().hash(&mut h);
    h.finish()
}
