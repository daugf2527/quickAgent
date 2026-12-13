use crate::model::*;

#[derive(Debug, Clone)]
pub struct PptSearchHit {
    pub slide_index: usize,
    pub shape_index: usize,
    pub excerpt: String,
}

/// Apply a cohesive visual theme across all slides (or selected 0-based indices).
pub fn apply_theme(deck: &mut PptDeck, theme: PptTheme, slide_indices: Option<&[usize]>) -> usize {
    let (bg, title_fg, body_fg, accent_fg, card_fills, dark) = theme.colors();
    let mut updated = 0usize;
    for (idx, slide) in deck.slides.iter_mut().enumerate() {
        if let Some(filter) = slide_indices
            && !filter.contains(&idx)
        {
            continue;
        }
        updated += 1;
        slide.background = bg;
        let mut card_i = 0usize;
        for shape in &mut slide.shapes {
            let lower = shape.name.to_ascii_lowercase();
            if let PptVisual::Table { header_fill, .. } = &mut shape.visual {
                *header_fill = accent_fg;
                shape.fg = if dark { 0x0f172a } else { title_fg };
                continue;
            }
            if matches!(shape.visual, PptVisual::Line) {
                shape.stroke = Some(accent_fg);
                continue;
            }
            if matches!(shape.visual, PptVisual::Oval | PptVisual::Arrow) {
                shape.fill = Some(accent_fg);
                shape.fg = 0xffffff;
                continue;
            }
            if shape.title || lower.contains("title") || lower.contains("heading") {
                shape.fg = title_fg;
            } else if lower.contains("kicker")
                || lower.contains("badge")
                || lower.contains("page")
                || lower.contains("index")
            {
                shape.fg = accent_fg;
            } else {
                shape.fg = body_fg;
            }
            if shape.fill.is_some() {
                if lower.contains("accent") {
                    shape.fill = Some(accent_fg);
                } else {
                    let fill = card_fills[card_i % card_fills.len()];
                    card_i += 1;
                    shape.fill = Some(fill);
                    if dark {
                        shape.fg = 0xf8fafc;
                    }
                }
            }
        }
    }
    updated
}

/// Synchronize uniform footer text and slide numbers across all slides.
pub fn apply_footer_and_numbers(deck: &mut PptDeck, footer_text: &str, show_numbers: bool) {
    deck.footer_text = footer_text.trim().to_owned();
    deck.show_slide_numbers = show_numbers;
    let total = deck.slides.len();
    for (idx, slide) in deck.slides.iter_mut().enumerate() {
        let dark = slide.background < 0x555555;
        let footer_fg = if dark { 0x94a3b8 } else { 0x4a646a };
        let num_fg = if dark { 0x5eead4 } else { 0x087164 };

        // Footer
        if deck.footer_text.is_empty() {
            slide.shapes.retain(|s| s.name != "QA_Footer" && s.name != "Footer");
        } else if let Some(existing) = slide
            .shapes
            .iter_mut()
            .find(|s| s.name == "QA_Footer" || s.name == "Footer")
        {
            existing.text = deck.footer_text.clone();
            existing.fg = footer_fg;
        } else {
            slide.shapes.push(make_shape(
                "QA_Footer",
                &deck.footer_text,
                [0.073, 0.905, 0.65, 0.042],
                11.0,
                footer_fg,
                None,
                false,
                false,
            ));
        }

        // Slide number
        if !show_numbers {
            slide.shapes.retain(|s| s.name != "QA_PageNum" && s.name != "Page");
        } else {
            let label = format!("{:02} / {:02}", idx + 1, total);
            if let Some(existing) = slide
                .shapes
                .iter_mut()
                .find(|s| s.name == "QA_PageNum" || s.name == "Page")
            {
                existing.text = label;
                existing.fg = num_fg;
                existing.align = PptAlign::Right;
            } else {
                let mut num_shape = make_shape(
                    "QA_PageNum",
                    &label,
                    [0.84, 0.905, 0.10, 0.045],
                    12.0,
                    num_fg,
                    None,
                    true,
                    false,
                );
                num_shape.align = PptAlign::Right;
                slide.shapes.push(num_shape);
            }
        }
    }
}

/// Align a shape cleanly against the 16:9 canvas bounds.
pub fn align_shape_on_slide(shape: &mut PptShape, mode: AlignOnSlide) {
    match mode {
        AlignOnSlide::Left => shape.xywh[0] = 0.06,
        AlignOnSlide::CenterH => shape.xywh[0] = ((1.0 - shape.xywh[2]) * 0.5).clamp(0.0, 0.96),
        AlignOnSlide::Right => shape.xywh[0] = (0.94 - shape.xywh[2]).clamp(0.0, 0.96),
        AlignOnSlide::Top => shape.xywh[1] = 0.08,
        AlignOnSlide::CenterV => shape.xywh[1] = ((1.0 - shape.xywh[3]) * 0.5).clamp(0.0, 0.96),
        AlignOnSlide::Bottom => shape.xywh[1] = (0.92 - shape.xywh[3]).clamp(0.0, 0.96),
    }
}

/// Reorder shape Z-index inside a slide, returning the new shape index.
pub fn reorder_shape(slide: &mut PptSlide, index: usize, op: ZOrderOp) -> Option<usize> {
    let len = slide.shapes.len();
    if index >= len || len <= 1 {
        return None;
    }
    let target = match op {
        ZOrderOp::BringToFront => len - 1,
        ZOrderOp::BringForward => (index + 1).min(len - 1),
        ZOrderOp::SendBackward => index.saturating_sub(1),
        ZOrderOp::SendToBack => 0,
    };
    if target == index {
        return Some(index);
    }
    let item = slide.shapes.remove(index);
    slide.shapes.insert(target, item);
    Some(target)
}

fn replace_substring(src: &str, query: &str, replacement: &str, case_sensitive: bool) -> (String, usize) {
    if query.is_empty() {
        return (src.to_owned(), 0);
    }
    if case_sensitive {
        let count = src.matches(query).count();
        if count == 0 {
            return (src.to_owned(), 0);
        }
        return (src.replace(query, replacement), count);
    }
    // UTF-8 safe ASCII/Unicode case-insensitive replacement by char slices
    let q_lower: Vec<char> = query.to_lowercase().chars().collect();
    if q_lower.is_empty() {
        return (src.to_owned(), 0);
    }
    let chars: Vec<char> = src.chars().collect();
    let lower_chars: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let qlen = q_lower.len();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut count = 0usize;
    while i < chars.len() {
        if i + qlen <= lower_chars.len() && lower_chars[i..i + qlen] == q_lower[..] {
            out.push_str(replacement);
            i += qlen;
            count += 1;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    (out, count)
}

/// Search (or replace) text across all slide shapes and table cells.
pub fn search_replace(
    deck: &mut PptDeck,
    query: &str,
    replacement: Option<&str>,
    case_sensitive: bool,
    dry_run: bool,
) -> (Vec<PptSearchHit>, usize) {
    let q = query.trim();
    if q.is_empty() {
        return (Vec::new(), 0);
    }
    let mut hits = Vec::new();
    let mut total_count = 0usize;
    let do_replace = !dry_run && replacement.is_some();
    let rep = replacement.unwrap_or("");

    for (si, slide) in deck.slides.iter_mut().enumerate() {
        for (shi, shape) in slide.shapes.iter_mut().enumerate() {
            if !shape.text.is_empty() {
                let (next, c) = replace_substring(&shape.text, q, rep, case_sensitive);
                if c > 0 {
                    total_count += c;
                    let excerpt: String = shape.text.replace('\n', " ").chars().take(72).collect();
                    hits.push(PptSearchHit {
                        slide_index: si,
                        shape_index: shi,
                        excerpt,
                    });
                    if do_replace {
                        shape.text = next;
                    }
                }
            }
            if let PptVisual::Table { rows, .. } = &mut shape.visual {
                let mut table_hit = false;
                let mut sample = String::new();
                for row in rows.iter_mut() {
                    for cell in row.iter_mut() {
                        let (next, c) = replace_substring(cell, q, rep, case_sensitive);
                        if c > 0 {
                            total_count += c;
                            if !table_hit {
                                table_hit = true;
                                sample = cell.chars().take(60).collect();
                            }
                            if do_replace {
                                *cell = next;
                            }
                        }
                    }
                }
                if table_hit {
                    hits.push(PptSearchHit {
                        slide_index: si,
                        shape_index: shi,
                        excerpt: format!("[表格] {sample}"),
                    });
                }
            }
        }
    }
    (hits, total_count)
}

/// Export presentation slides, tables, and speaker notes as clean Markdown.
pub fn export_markdown(deck: &PptDeck, title: &str) -> String {
    let mut out = format!("# {}\n\n", title.trim_end_matches(".pptx"));
    for (idx, slide) in deck.slides.iter().enumerate() {
        out.push_str(&format!("## 第 {} 页 · {}\n\n", idx + 1, slide.title()));
        let title_idx = slide.title_index();
        for (si, shape) in slide.shapes.iter().enumerate() {
            if Some(si) == title_idx {
                continue;
            }
            if matches!(shape.name.as_str(), "QA_Footer" | "Footer" | "QA_PageNum" | "Page") {
                continue;
            }
            match &shape.visual {
                PptVisual::Table { rows, .. } => {
                    if let Some(hdr) = rows.first() {
                        out.push_str("| ");
                        out.push_str(&hdr.join(" | "));
                        out.push_str(" |\n| ");
                        out.push_str(&hdr.iter().map(|_| "---").collect::<Vec<_>>().join(" | "));
                        out.push_str(" |\n");
                        for row in rows.iter().skip(1) {
                            out.push_str("| ");
                            out.push_str(&row.join(" | "));
                            out.push_str(" |\n");
                        }
                        out.push('\n');
                    }
                }
                PptVisual::Image { ext, .. } => {
                    out.push_str(&format!("_[图片：{} ({ext})]_\n\n", shape.name));
                }
                _ => {
                    let t = shape.text.trim();
                    if t.is_empty() {
                        continue;
                    }
                    if shape.bullets {
                        for line in t.lines() {
                            if !line.trim().is_empty() {
                                out.push_str(&format!("- {}\n", line.trim()));
                            }
                        }
                        out.push('\n');
                    } else {
                        out.push_str(t);
                        out.push_str("\n\n");
                    }
                }
            }
        }
        if !slide.notes.trim().is_empty() {
            out.push_str("> **演讲者备注**：");
            out.push_str(&slide.notes.trim().replace('\n', "\n> "));
            out.push_str("\n\n");
        }
        out.push_str("---\n\n");
    }
    out
}

fn html_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Export presentation as a standalone, interactive 16:9 HTML slideshow.
pub fn export_html(deck: &PptDeck, title: &str) -> String {
    let mut slides_html = String::new();
    for (idx, slide) in deck.slides.iter().enumerate() {
        let mut shapes_html = String::new();
        for shape in &slide.shapes {
            let [x, y, w, h] = shape.xywh;
            let left = x * 100.0;
            let top = y * 100.0;
            let width = w * 100.0;
            let height = h * 100.0;
            let bg_css = shape
                .fill
                .map(|c| format!("background:#{c:06x};"))
                .unwrap_or_default();
            let border_css = shape
                .stroke
                .map(|c| format!("border:{:.1}px solid #{c:06x};", shape.stroke_width_pt.max(1.0)))
                .unwrap_or_default();
            let radius = match shape.visual {
                PptVisual::Oval => "border-radius:50%;",
                PptVisual::RoundRect => "border-radius:14px;",
                PptVisual::Arrow => "clip-path:polygon(0 22%,68% 22%,68% 0,100% 50%,68% 100%,68% 78%,0 78%);",
                _ => "",
            };
            let align_css = match shape.align {
                PptAlign::Left => "left",
                PptAlign::Center => "center",
                PptAlign::Right => "right",
            };
            let jc_css = match shape.valign {
                PptVAlign::Top => "flex-start",
                PptVAlign::Middle => "center",
                PptVAlign::Bottom => "flex-end",
            };
            match &shape.visual {
                PptVisual::Table { rows, header_fill } => {
                    let mut tbl = String::from("<table class=\"qa-tbl\">");
                    for (ri, r) in rows.iter().enumerate() {
                        tbl.push_str("<tr>");
                        for c in r {
                            if ri == 0 {
                                tbl.push_str(&format!(
                                    "<th style=\"background:#{header_fill:06x};color:#fff;\">{}</th>",
                                    html_esc(c)
                                ));
                            } else {
                                tbl.push_str(&format!("<td>{}</td>", html_esc(c)));
                            }
                        }
                        tbl.push_str("</tr>");
                    }
                    tbl.push_str("</table>");
                    shapes_html.push_str(&format!(
                        "<div class=\"qa-sh\" style=\"left:{left:.2}%;top:{top:.2}%;width:{width:.2}%;height:{height:.2}%;\">{tbl}</div>"
                    ));
                }
                PptVisual::Line => {
                    let stroke_c = shape.stroke.unwrap_or(0x087164);
                    shapes_html.push_str(&format!(
                        "<div class=\"qa-sh\" style=\"left:{left:.2}%;top:{top:.2}%;width:{width:.2}%;height:{:.1}px;background:#{stroke_c:06x};\"></div>",
                        shape.stroke_width_pt.max(2.0)
                    ));
                }
                _ => {
                    let weight = if shape.bold { "700" } else { "400" };
                    let fstyle = if shape.italic { "italic" } else { "normal" };
                    let deco = if shape.underline { "underline" } else { "none" };
                    let body = if shape.bullets {
                        shape
                            .text
                            .lines()
                            .map(|l| format!("• {}", html_esc(l)))
                            .collect::<Vec<_>>()
                            .join("<br/>")
                    } else {
                        html_esc(&shape.text).replace('\n', "<br/>")
                    };
                    let font_px = (shape.size * 1.15).clamp(11.0, 64.0);
                    shapes_html.push_str(&format!(
                        "<div class=\"qa-sh\" style=\"left:{left:.2}%;top:{top:.2}%;width:{width:.2}%;height:{height:.2}%;{bg_css}{border_css}{radius}color:#{:06x};font-size:{font_px:.1}px;font-weight:{weight};font-style:{fstyle};text-decoration:{deco};text-align:{align_css};display:flex;flex-direction:column;justify-content:{jc_css};padding:8px 12px;box-sizing:border-box;\"><div>{body}</div></div>",
                        shape.fg
                    ));
                }
            }
        }
        let notes = html_esc(&slide.notes);
        let active = if idx == 0 { " active" } else { "" };
        slides_html.push_str(&format!(
            "<section class=\"slide{active}\" data-notes=\"{notes}\" style=\"background:#{:06x};\">{shapes_html}</section>\n",
            slide.background
        ));
    }
    format!(
        "<!doctype html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\"/><title>{}</title><style>body{{margin:0;background:#0b110f;color:#ecf4f1;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','PingFang SC','Microsoft YaHei',sans-serif;display:flex;flex-direction:column;align-items:center;justify-content:center;min-height:100vh;}}.deck{{position:relative;width:min(92vw,1160px);aspect-ratio:16/9;border-radius:12px;overflow:hidden;box-shadow:0 24px 64px rgba(0,0,0,.45);}}.slide{{display:none;position:absolute;inset:0;}}.slide.active{{display:block;}}.qa-sh{{position:absolute;overflow:hidden;line-height:1.35;}}.qa-tbl{{width:100%;height:100%;border-collapse:collapse;font-size:14px;background:#fff;color:#172f47;}}.qa-tbl th,.qa-tbl td{{border:1px solid #cbd5e1;padding:6px 10px;text-align:left;}}.bar{{margin-top:14px;display:flex;gap:12px;align-items:center;background:#121c19;padding:8px 16px;border-radius:10px;font-size:13px;}}button{{background:#0d7a66;color:#fff;border:0;border-radius:7px;padding:6px 12px;cursor:pointer;}}.notes{{margin-top:10px;max-width:960px;background:#16231f;padding:10px 14px;border-radius:8px;font-size:13px;color:#cbd5e1;display:none;}}</style></head><body><div class=\"deck\">{slides_html}</div><div class=\"bar\"><button onclick=\"go(-1)\">← 上一页</button><span id=\"cnt\"></span><button onclick=\"go(1)\">下一页 →</button><button onclick=\"toggleNotes()\">演讲者备注</button></div><div id=\"notes\" class=\"notes\"></div><script>const slides=[...document.querySelectorAll('.slide')];let i=0;function show(){{slides.forEach((s,idx)=>s.classList.toggle('active',idx===i));document.getElementById('cnt').textContent=`第 ${{i+1}} / ${{slides.length}} 页`;const n=slides[i].dataset.notes||'（本页无演讲者备注）';document.getElementById('notes').textContent=n;}}function go(d){{i=(i+d+slides.length)%slides.length;show();}}function toggleNotes(){{const el=document.getElementById('notes');el.style.display=el.style.display==='block'?'none':'block';}}window.addEventListener('keydown',e=>{{if(e.key==='ArrowRight'||e.key===' ')go(1);if(e.key==='ArrowLeft')go(-1);if(e.key==='n'||e.key==='N')toggleNotes();}});show();</script></body></html>",
        html_esc(title)
    )
}
