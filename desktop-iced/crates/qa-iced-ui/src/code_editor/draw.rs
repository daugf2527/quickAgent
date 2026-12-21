//! Virtualized GPU drawing for `CodeEditor`:
//! active line, multi-cursor selections, indent guides, find match highlights,
//! bracket matching, syntax-highlighted paragraphs, fold badges, LSP squiggles,
//! multi-cursor carets, pinned left gutter (Git diff bar + diag dot + line number + fold chevron),
//! and right-edge overview scrollbar.

use super::{
    CODE_LEFT_PAD, CodeEditor, FOLD_COL_W, GIT_BAR_W, GitLineKind, LINE_HEIGHT, NativeParagraph,
    SCROLLBAR_W, TOP_INSET, WidgetState, char_col_to_x, expand_tabs_with_spans, gutter_width,
};
use crate::theme::rgba;
use crate::views::mono_font;
use iced::advanced::layout::Layout;
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::text::{self as adv_text, Paragraph as _, Renderer as _};
use iced::advanced::widget::Tree;
use iced::{Border, Color, Pixels, Point, Rectangle, Renderer, Size, alignment, mouse};
use qa_editor_core::{indent_guide_level, matches_on_line};

fn fill_rect(renderer: &mut Renderer, x: f32, y: f32, w: f32, h: f32, color: Color) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    renderer.fill_quad(
        renderer::Quad {
            bounds: Rectangle { x, y, width: w, height: h },
            ..renderer::Quad::default()
        },
        color,
    );
}

fn stroke_box(
    renderer: &mut Renderer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    bg: Color,
    border_color: Color,
    radius: f32,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    renderer.fill_quad(
        renderer::Quad {
            bounds: Rectangle { x, y, width: w, height: h },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: radius.into(),
            },
            ..renderer::Quad::default()
        },
        bg,
    );
}

fn draw_squiggle(renderer: &mut Renderer, x: f32, y: f32, width: f32, color: Color) {
    let w = width.max(6.0);
    let step = 3.0f32;
    let mut cx = x;
    let mut up = false;
    while cx < x + w {
        let seg_w = step.min(x + w - cx);
        let sy = if up { y - 1.2 } else { y + 0.6 };
        fill_rect(renderer, cx, sy, seg_w, 1.5, color);
        cx += step;
        up = !up;
    }
}

pub(super) fn render<M>(
    editor: &CodeEditor<'_, M>,
    tree: &Tree,
    renderer: &mut Renderer,
    layout: Layout<'_>,
    _cursor: mouse::Cursor,
    viewport: &Rectangle,
) {
    let bounds = layout.bounds();
    let Some(clip) = bounds.intersection(viewport) else {
        return;
    };

    let state = tree.state.downcast_ref::<WidgetState>();
    let mut cache = state.cache.borrow_mut();
    let (char_w, cjk_w) = cache.ensure_metrics(editor.font_size);

    let p = editor.palette;
    let doc = editor.doc;
    let total_doc_lines = doc.line_count();
    let total_vis_lines = doc.visual_line_count();
    let tab_size = doc.indent().size.max(1);
    let gutter = gutter_width(total_doc_lines);
    let text_origin_x = bounds.x + gutter + CODE_LEFT_PAD - doc.scroll_x;
    let content_clip = Rectangle {
        x: bounds.x + gutter,
        y: bounds.y,
        width: (bounds.width - gutter - SCROLLBAR_W).max(0.0),
        height: bounds.height,
    };

    let start_vis = (((doc.scroll_y - TOP_INSET) / LINE_HEIGHT).floor().max(0.0)) as usize;
    let visible_slots = ((bounds.height / LINE_HEIGHT).ceil() as usize) + 2;
    let end_vis = (start_vis + visible_slots).min(total_vis_lines);

    let max_doc_needed = if end_vis > 0 {
        doc.folds().visual_to_doc(end_vis - 1, total_doc_lines) + 1
    } else {
        1
    };
    cache
        .syntax
        .ensure_up_to(doc, editor.path, editor.is_dark, max_doc_needed);

    let primary_cursor = doc.cursor_pos();
    let matching_brackets = doc.matching_brackets();
    let default_fg = rgba(p.ink_1);
    let font = mono_font();
    let font_key = (editor.font_size * 100.0).round() as u32;
    let doc_ver = doc.version();

    // Keep paragraph cache bounded to ~300 entries for low memory footprint.
    if cache.line_paragraphs.len() > 320 {
        cache.line_paragraphs.clear();
    }

    let line_y = |vis_idx: usize| -> f32 {
        bounds.y + TOP_INSET + vis_idx as f32 * LINE_HEIGHT - doc.scroll_y
    };

    // -----------------------------------------------------------------
    // Layer 1..5: Code Viewport (clipped cleanly to right of gutter)
    // -----------------------------------------------------------------
    renderer.with_layer(content_clip.intersection(&clip).unwrap_or(clip), |renderer| {
        for vis_idx in start_vis..end_vis {
            let doc_line = doc.folds().visual_to_doc(vis_idx, total_doc_lines);
            let y = line_y(vis_idx);
            let line_str = doc.line(doc_line).unwrap_or("");
            let line_1 = doc_line + 1;

            // 1) Active line or AI-marked line background wash
            let is_marked = editor
                .marked_lines
                .is_some_and(|(a, b)| (a..=b).contains(&line_1));
            let is_active_line = doc
                .selections()
                .all()
                .iter()
                .any(|s| s.head.line == doc_line);
            if is_marked {
                fill_rect(renderer, content_clip.x, y, content_clip.width, LINE_HEIGHT, p.brand_soft);
            } else if is_active_line {
                fill_rect(
                    renderer,
                    content_clip.x,
                    y,
                    content_clip.width,
                    LINE_HEIGHT,
                    p.bg_tint_solid.scale_alpha(0.65),
                );
            }

            // 2) Indent guides
            let guide_levels = indent_guide_level(doc.buffer(), doc_line, tab_size);
            for lvl in 1..=guide_levels {
                let gx = text_origin_x + (lvl * tab_size) as f32 * char_w;
                if gx >= content_clip.x && gx <= content_clip.x + content_clip.width {
                    fill_rect(
                        renderer,
                        gx,
                        y,
                        1.0,
                        LINE_HEIGHT,
                        rgba(p.ink_4).scale_alpha(0.20),
                    );
                }
            }

            // 3) Multi-cursor selection highlights on this line
            for sel in doc.selections().all() {
                if sel.is_empty() {
                    continue;
                }
                let s = sel.start();
                let e = sel.end();
                if doc_line < s.line || doc_line > e.line {
                    continue;
                }
                let start_col = if doc_line == s.line { s.col } else { 0 };
                let end_col = if doc_line == e.line {
                    e.col
                } else {
                    line_str.chars().count()
                };
                let sx = text_origin_x + char_col_to_x(line_str, start_col, tab_size, char_w, cjk_w);
                let mut ex = text_origin_x + char_col_to_x(line_str, end_col, tab_size, char_w, cjk_w);
                if doc_line < e.line {
                    ex += char_w * 0.8;
                }
                let sel_color = if editor.focused {
                    rgba(p.brand).scale_alpha(0.22)
                } else {
                    rgba(p.ink_3).scale_alpha(0.18)
                };
                fill_rect(renderer, sx, y, (ex - sx).max(2.0), LINE_HEIGHT, sel_color);
            }

            // 4) Find match highlights (all visible matches + strong current match)
            let line_hits = matches_on_line(editor.find_matches, doc_line);
            if !line_hits.is_empty() {
                let cur_match = editor.find_matches.get(editor.find_current).copied();
                for &m in line_hits {
                    let mx = text_origin_x
                        + char_col_to_x(line_str, m.start_col, tab_size, char_w, cjk_w);
                    let me = text_origin_x
                        + char_col_to_x(line_str, m.end_col, tab_size, char_w, cjk_w);
                    let is_cur = cur_match == Some(m);
                    if is_cur {
                        stroke_box(
                            renderer,
                            mx,
                            y + 1.0,
                            (me - mx).max(char_w),
                            LINE_HEIGHT - 2.0,
                            rgba(p.ochre).scale_alpha(0.36),
                            rgba(p.ochre),
                            2.5,
                        );
                    } else {
                        fill_rect(
                            renderer,
                            mx,
                            y + 1.0,
                            (me - mx).max(char_w),
                            LINE_HEIGHT - 2.0,
                            rgba(p.ochre).scale_alpha(0.18),
                        );
                    }
                }
            }

            // 5) Bracket pair matching highlight box
            if let Some((b1, b2)) = matching_brackets {
                for b in [b1, b2] {
                    if b.line == doc_line {
                        let bx = text_origin_x
                            + char_col_to_x(line_str, b.col, tab_size, char_w, cjk_w);
                        stroke_box(
                            renderer,
                            bx,
                            y + 1.0,
                            char_w,
                            LINE_HEIGHT - 2.0,
                            rgba(p.brand).scale_alpha(0.12),
                            rgba(p.brand).scale_alpha(0.55),
                            2.0,
                        );
                    }
                }
            }

            // 6) Syntax-highlighted text paragraph (cached per line)
            let cache_key = (doc_line, doc_ver, font_key, editor.is_dark, tab_size);
            if !cache.line_paragraphs.contains_key(&cache_key) {
                let raw_spans = cache
                    .syntax
                    .highlighted_lines
                    .get(doc_line)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let (expanded, mapped_spans) =
                    expand_tabs_with_spans(line_str, raw_spans, tab_size, default_fg, font);
                let mut adv_spans: Vec<adv_text::Span<'_, (), iced::Font>> = Vec::new();
                let mut pos = 0usize;
                for (r, color) in &mapped_spans {
                    if r.start > pos && r.start <= expanded.len() {
                        adv_spans.push(
                            adv_text::Span::new(&expanded[pos..r.start])
                                .color(default_fg)
                                .font(font),
                        );
                    }
                    if r.start >= pos && r.end <= expanded.len() {
                        adv_spans.push(
                            adv_text::Span::new(&expanded[r.start..r.end])
                                .color(*color)
                                .font(font),
                        );
                        pos = r.end;
                    }
                }
                if pos < expanded.len() {
                    adv_spans.push(
                        adv_text::Span::new(&expanded[pos..])
                            .color(default_fg)
                            .font(font),
                    );
                }
                let para = if adv_spans.is_empty() {
                    NativeParagraph::with_text(adv_text::Text {
                        content: expanded.as_str(),
                        bounds: Size::new(f32::INFINITY, LINE_HEIGHT),
                        size: Pixels(editor.font_size),
                        line_height: adv_text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                        font,
                        align_x: adv_text::Alignment::Left,
                        align_y: alignment::Vertical::Top,
                        shaping: adv_text::Shaping::Advanced,
                        wrapping: adv_text::Wrapping::None,
                    })
                } else {
                    NativeParagraph::with_spans(adv_text::Text {
                        content: adv_spans.as_slice(),
                        bounds: Size::new(f32::INFINITY, LINE_HEIGHT),
                        size: Pixels(editor.font_size),
                        line_height: adv_text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                        font,
                        align_x: adv_text::Alignment::Left,
                        align_y: alignment::Vertical::Top,
                        shaping: adv_text::Shaping::Advanced,
                        wrapping: adv_text::Wrapping::None,
                    })
                };
                cache.line_paragraphs.insert(cache_key, para);
            }
            if let Some(para) = cache.line_paragraphs.get(&cache_key) {
                renderer.fill_paragraph(
                    para,
                    Point::new(text_origin_x, y),
                    default_fg,
                    content_clip,
                );
            }

            // 7) Folded inline pill badge (`··· +N`)
            let hidden = doc.folds().hidden_count_at(doc_line);
            if hidden > 0 {
                let end_x = text_origin_x
                    + char_col_to_x(line_str, line_str.chars().count(), tab_size, char_w, cjk_w)
                    + 8.0;
                let badge = format!("··· +{hidden}");
                let badge_w = badge.chars().count() as f32 * 6.8 + 10.0;
                stroke_box(
                    renderer,
                    end_x,
                    y + 2.0,
                    badge_w,
                    LINE_HEIGHT - 4.0,
                    p.brand_soft,
                    rgba(p.brand).scale_alpha(0.40),
                    4.0,
                );
                renderer.fill_text(
                    adv_text::Text {
                        content: badge,
                        bounds: Size::new(badge_w, LINE_HEIGHT - 4.0),
                        size: Pixels(10.0),
                        line_height: adv_text::LineHeight::Absolute(Pixels(LINE_HEIGHT - 4.0)),
                        font,
                        align_x: adv_text::Alignment::Center,
                        align_y: alignment::Vertical::Center,
                        shaping: adv_text::Shaping::Basic,
                        wrapping: adv_text::Wrapping::None,
                    },
                    Point::new(end_x + badge_w * 0.5, y + LINE_HEIGHT * 0.5),
                    rgba(p.brand_deep),
                    content_clip,
                );
            }

            // 8) Exact-column LSP diagnostic squiggles
            for d in editor.diagnostics.iter().filter(|d| d.line == line_1) {
                let sx = text_origin_x
                    + char_col_to_x(line_str, d.start_col, tab_size, char_w, cjk_w);
                let end_c = d.end_col.max(d.start_col + 1);
                let ex = text_origin_x + char_col_to_x(line_str, end_c, tab_size, char_w, cjk_w);
                let col = match d.severity {
                    1 => rgba(p.coral),
                    2 => rgba(p.ochre),
                    _ => rgba(p.brand),
                };
                draw_squiggle(renderer, sx, y + LINE_HEIGHT - 3.0, (ex - sx).max(char_w), col);
            }

            // 9) Multi-cursor carets
            if editor.focused {
                for (s_idx, sel) in doc.selections().all().iter().enumerate() {
                    if sel.head.line != doc_line {
                        continue;
                    }
                    let cx = text_origin_x
                        + char_col_to_x(line_str, sel.head.col, tab_size, char_w, cjk_w);
                    let is_primary = s_idx == doc.selections().primary_index();
                    let caret_c = if is_primary {
                        rgba(p.brand)
                    } else {
                        rgba(p.brand_deep).scale_alpha(0.85)
                    };
                    fill_rect(renderer, cx, y + 1.5, 2.0, LINE_HEIGHT - 3.0, caret_c);
                }
            }
        }
    });

    // -----------------------------------------------------------------
    // Layer 6: Pinned Left Gutter (Git diff bar · Diag dot · Line # · Fold chevron)
    // -----------------------------------------------------------------
    let gutter_clip = Rectangle {
        x: bounds.x,
        y: bounds.y,
        width: gutter,
        height: bounds.height,
    };
    renderer.with_layer(gutter_clip.intersection(&clip).unwrap_or(clip), |renderer| {
        fill_rect(renderer, bounds.x, bounds.y, gutter, bounds.height, p.bg_tint_solid);
        fill_rect(
            renderer,
            bounds.x + gutter - 1.0,
            bounds.y,
            1.0,
            bounds.height,
            p.bg_tint_hover,
        );

        for vis_idx in start_vis..end_vis {
            let doc_line = doc.folds().visual_to_doc(vis_idx, total_doc_lines);
            let line_1 = doc_line + 1;
            let y = line_y(vis_idx);

            let is_marked = editor
                .marked_lines
                .is_some_and(|(a, b)| (a..=b).contains(&line_1));
            let is_active = primary_cursor.line == doc_line;
            let sev = editor
                .diagnostics
                .iter()
                .filter(|d| d.line == line_1)
                .map(|d| d.severity)
                .min();

            if is_marked {
                fill_rect(renderer, bounds.x, y, gutter - 1.0, LINE_HEIGHT, p.brand_soft);
            }

            // Git gutter diff indicator (leftmost 3px edge)
            if let Some(&(_, gkind)) = editor.git_marks.iter().find(|&&(ln, _)| ln == line_1) {
                let gc = match gkind {
                    GitLineKind::Added => rgba(p.brand),
                    GitLineKind::Modified => Color::from_rgb8(37, 99, 235),
                    GitLineKind::Deleted => rgba(p.coral),
                };
                if gkind == GitLineKind::Deleted {
                    fill_rect(renderer, bounds.x, y + LINE_HEIGHT - 3.0, 7.0, 2.5, gc);
                } else {
                    fill_rect(renderer, bounds.x, y + 1.0, GIT_BAR_W, LINE_HEIGHT - 2.0, gc);
                }
            } else if is_active || is_marked {
                fill_rect(
                    renderer,
                    bounds.x,
                    y,
                    2.0,
                    LINE_HEIGHT,
                    rgba(p.brand).scale_alpha(0.70),
                );
            }

            // Diagnostic dot
            if let Some(s) = sev {
                let dot_c = if s == 1 { rgba(p.coral) } else { rgba(p.ochre) };
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x + GIT_BAR_W + 3.0,
                            y: y + (LINE_HEIGHT - 6.0) * 0.5,
                            width: 6.0,
                            height: 6.0,
                        },
                        border: Border {
                            radius: 3.0.into(),
                            ..Border::default()
                        },
                        ..renderer::Quad::default()
                    },
                    dot_c,
                );
            }

            // Right-aligned line number
            let num_right_x = bounds.x + gutter - FOLD_COL_W - 4.0;
            let num_color = if sev == Some(1) {
                rgba(p.coral)
            } else if sev == Some(2) {
                rgba(p.ochre)
            } else if is_active || is_marked {
                rgba(p.brand_deep)
            } else {
                rgba(p.ink_3)
            };
            renderer.fill_text(
                adv_text::Text {
                    content: line_1.to_string(),
                    bounds: Size::new((num_right_x - bounds.x).max(20.0), LINE_HEIGHT),
                    size: Pixels(11.0),
                    line_height: adv_text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                    font,
                    align_x: adv_text::Alignment::Right,
                    align_y: alignment::Vertical::Center,
                    shaping: adv_text::Shaping::Basic,
                    wrapping: adv_text::Wrapping::None,
                },
                Point::new(num_right_x, y + LINE_HEIGHT * 0.5),
                num_color,
                gutter_clip,
            );

            // Code folding chevron (`▸` when collapsed, `▾` when foldable)
            let foldable = doc.folds().is_foldable(doc_line);
            let folded = doc.folds().is_folded(doc_line);
            if folded || foldable {
                let chev_x = bounds.x + gutter - FOLD_COL_W * 0.5 - 1.0;
                let chev_c = if folded {
                    rgba(p.brand_deep)
                } else if state.hovered_gutter_line == Some(doc_line) {
                    rgba(p.ink_1)
                } else {
                    rgba(p.ink_3).scale_alpha(0.55)
                };
                renderer.fill_text(
                    adv_text::Text {
                        content: if folded { "▸".into() } else { "▾".into() },
                        bounds: Size::new(FOLD_COL_W, LINE_HEIGHT),
                        size: Pixels(10.5),
                        line_height: adv_text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                        font,
                        align_x: adv_text::Alignment::Center,
                        align_y: alignment::Vertical::Center,
                        shaping: adv_text::Shaping::Basic,
                        wrapping: adv_text::Wrapping::None,
                    },
                    Point::new(chev_x, y + LINE_HEIGHT * 0.5),
                    chev_c,
                    gutter_clip,
                );
            }
        }
    });

    // -----------------------------------------------------------------
    // Layer 7: Right-edge Vertical Scrollbar + Overview Ruler (diags / search / cursor)
    // -----------------------------------------------------------------
    let track_x = bounds.x + bounds.width - SCROLLBAR_W;
    let total_h = (total_vis_lines as f32 * LINE_HEIGHT + 2.0 * TOP_INSET).max(bounds.height);
    fill_rect(
        renderer,
        track_x,
        bounds.y,
        SCROLLBAR_W,
        bounds.height,
        p.bg_tint_solid.scale_alpha(0.45),
    );
    // Overview ruler markers
    if total_vis_lines > 0 {
        let ratio_y = |doc_line: usize| -> f32 {
            let vis = doc.folds().doc_to_visual(doc_line);
            bounds.y + (vis as f32 / total_vis_lines.max(1) as f32) * bounds.height
        };
        for m in editor.find_matches.iter().take(300) {
            fill_rect(renderer, track_x + 2.0, ratio_y(m.line), 6.0, 2.0, rgba(p.ochre));
        }
        for d in editor.diagnostics.iter().take(200) {
            let c = if d.severity == 1 { rgba(p.coral) } else { rgba(p.ochre) };
            fill_rect(renderer, track_x + 1.0, ratio_y(d.line.saturating_sub(1)), 8.0, 2.5, c);
        }
    }
    // Thumb
    if total_h > bounds.height + 1.0 {
        let thumb_h = ((bounds.height / total_h) * bounds.height).clamp(28.0, bounds.height);
        let max_scroll = (total_h - bounds.height).max(1.0);
        let thumb_y = bounds.y + (doc.scroll_y / max_scroll).clamp(0.0, 1.0) * (bounds.height - thumb_h);
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: track_x + 2.0,
                    y: thumb_y,
                    width: SCROLLBAR_W - 4.0,
                    height: thumb_h,
                },
                border: Border {
                    radius: 3.0.into(),
                    ..Border::default()
                },
                ..renderer::Quad::default()
            },
            rgba(p.ink_3).scale_alpha(if state.dragging_vscroll { 0.62 } else { 0.35 }),
        );
    }
}
