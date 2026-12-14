use crate::model::*;
use crate::ops;
use crate::package::strip_verbatim_path;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read, Write},
    path::{Component, Path, PathBuf},
};

pub const OUTPUT_LIMIT: usize = 200 * 1024;
const INPUT_LIMIT: usize = 1024 * 1024;
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;

struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn open(claimed: &str) -> Result<Self> {
        let claimed_path = Path::new(claimed);
        ensure!(
            claimed_path.is_absolute(),
            "workspace_root must be an absolute path"
        );
        let root = strip_verbatim_path(
            &claimed_path
                .canonicalize()
                .context("workspace_root does not exist")?,
        );
        ensure!(root.is_dir(), "workspace_root must be a directory");
        Ok(Self { root })
    }

    fn resolve(&self, raw: &str, allowed_exts: &[&str]) -> Result<(PathBuf, String)> {
        ensure!(
            !raw.is_empty() && !raw.contains('\0') && raw.len() <= 4096,
            "invalid workspace path"
        );
        let cleaned = strip_verbatim_path(Path::new(raw.trim()))
            .to_string_lossy()
            .replace('\\', "/");
        let p = Path::new(&cleaned);
        let rel_buf: PathBuf = if p.is_absolute() {
            let root_norm = self.root.to_string_lossy().replace('\\', "/");
            let stripped = if cfg!(windows) {
                let lc = cleaned.to_ascii_lowercase();
                let lr = root_norm.to_ascii_lowercase();
                let prefix = if lr.ends_with('/') {
                    lr
                } else {
                    format!("{lr}/")
                };
                if lc.starts_with(&prefix) {
                    cleaned[prefix.len()..].to_owned()
                } else {
                    bail!("path escapes workspace_root");
                }
            } else {
                p.strip_prefix(&self.root)
                    .map_err(|_| anyhow::anyhow!("path escapes workspace_root"))?
                    .to_string_lossy()
                    .replace('\\', "/")
            };
            PathBuf::from(stripped)
        } else {
            PathBuf::from(&cleaned)
        };
        let mut clean = PathBuf::new();
        for comp in rel_buf.components() {
            match comp {
                Component::Normal(seg) => clean.push(seg),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    bail!("path escapes workspace_root")
                }
            }
        }
        ensure!(!clean.as_os_str().is_empty(), "empty workspace path");
        if !allowed_exts.is_empty() {
            let ext = clean
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();
            ensure!(
                allowed_exts.iter().any(|&a| a == ext),
                "unsupported file extension: .{ext}"
            );
        }
        let abs = self.root.join(&clean);
        let rel_posix = clean.to_string_lossy().replace('\\', "/");
        Ok((abs, rel_posix))
    }

    fn open_deck(&self, raw: &str) -> Result<(PathBuf, String, PptDeck)> {
        let (abs, rel) = self.resolve(raw, &["pptx"])?;
        ensure!(abs.is_file(), "PPTX file does not exist: {rel}");
        let deck = PptDeck::open(&abs)?;
        Ok((abs, rel, deck))
    }
}

fn parse_hex_color(raw: &str) -> Result<u32> {
    let s = raw.trim().trim_start_matches('#');
    ensure!(s.len() == 6, "color must be 6-digit hex like #087164");
    u32::from_str_radix(s, 16).context("invalid hex color")
}

fn shape_summary(idx: usize, s: &PptShape) -> Value {
    let mut obj = json!({
        "index": idx,
        "name": s.name,
        "kind": s.visual.kind_name(),
        "xywh": s.xywh,
        "text": s.text,
        "font_size": s.size,
        "align": s.align.xml(),
        "valign": s.valign.xml(),
        "fg": format!("#{:06X}", s.fg),
        "fill": s.fill.map(|c| format!("#{:06X}", c)),
        "stroke": s.stroke.map(|c| format!("#{:06X}", c)),
        "stroke_width_pt": s.stroke_width_pt,
        "bold": s.bold,
        "italic": s.italic,
        "underline": s.underline,
        "bullets": s.bullets,
        "title": s.title,
    });
    if let PptVisual::Table { rows, header_fill } = &s.visual {
        obj["rows"] = json!(rows);
        obj["header_fill"] = json!(format!("#{:06X}", header_fill));
    }
    obj
}

#[derive(Deserialize)]
struct Call {
    name: String,
    arguments: Value,
    workspace_root: String,
}

#[derive(Deserialize)]
struct InspectArgs {
    path: String,
}

#[derive(Deserialize)]
struct ReadSlideArgs {
    path: String,
    slide: usize, // 1-based
    #[serde(default)]
    end_slide: Option<usize>,
}

#[derive(Deserialize)]
struct CreatePptxArgs {
    path: String,
    #[serde(default)]
    template: Option<String>,
    #[serde(default)]
    theme: Option<String>,
    #[serde(default)]
    overwrite: bool,
}

#[derive(Deserialize)]
struct AddSlideArgs {
    path: String,
    #[serde(default)]
    layout: Option<String>,
    #[serde(default)]
    at_slide: Option<usize>, // 1-based insertion position
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    background: Option<String>,
}

#[derive(Deserialize)]
struct ManageSlidesArgs {
    path: String,
    action: String, // duplicate | move | delete | set_background | set_notes | set_footer_numbers
    #[serde(default)]
    slide: Option<usize>, // 1-based
    #[serde(default)]
    target_slide: Option<usize>, // 1-based for move
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    footer_text: Option<String>,
    #[serde(default)]
    show_slide_numbers: Option<bool>,
}

#[derive(Deserialize)]
struct AddShapeArgs {
    path: String,
    slide: usize, // 1-based
    #[serde(default)]
    kind: Option<String>, // text_box | card | round_card | oval | arrow | line
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    xywh: Option<[f32; 4]>,
    #[serde(default)]
    font_size: Option<f32>,
    #[serde(default)]
    fg: Option<String>,
    #[serde(default)]
    fill: Option<String>,
    #[serde(default)]
    stroke: Option<String>,
    #[serde(default)]
    stroke_width_pt: Option<f32>,
    #[serde(default)]
    bold: Option<bool>,
    #[serde(default)]
    italic: Option<bool>,
    #[serde(default)]
    underline: Option<bool>,
    #[serde(default)]
    bullets: Option<bool>,
    #[serde(default)]
    align: Option<String>,
    #[serde(default)]
    valign: Option<String>,
}

#[derive(Deserialize)]
struct UpdateShapeArgs {
    path: String,
    slide: usize,       // 1-based
    shape_index: usize, // 0-based
    #[serde(default)]
    delete: bool,
    #[serde(default)]
    duplicate: bool,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    xywh: Option<[f32; 4]>,
    #[serde(default)]
    font_size: Option<f32>,
    #[serde(default)]
    fg: Option<String>,
    #[serde(default)]
    fill: Option<String>, // "" or "none" clears fill
    #[serde(default)]
    stroke: Option<String>, // "" or "none" clears stroke
    #[serde(default)]
    stroke_width_pt: Option<f32>,
    #[serde(default)]
    bold: Option<bool>,
    #[serde(default)]
    italic: Option<bool>,
    #[serde(default)]
    underline: Option<bool>,
    #[serde(default)]
    bullets: Option<bool>,
    #[serde(default)]
    align: Option<String>,
    #[serde(default)]
    valign: Option<String>,
    #[serde(default)]
    z_order: Option<String>,
    #[serde(default)]
    align_on_slide: Option<String>,
}

#[derive(Deserialize)]
struct InsertImageArgs {
    path: String,
    slide: usize, // 1-based
    image_path: String,
    #[serde(default)]
    xywh: Option<[f32; 4]>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Deserialize)]
struct ManageTableArgs {
    path: String,
    slide: usize, // 1-based
    action: String, // insert | set_cell | add_row | add_col | delete_row | set_header_fill
    #[serde(default)]
    shape_index: Option<usize>,
    #[serde(default)]
    rows: Option<Vec<Vec<String>>>,
    #[serde(default)]
    xywh: Option<[f32; 4]>,
    #[serde(default)]
    header_fill: Option<String>,
    #[serde(default)]
    row: Option<usize>,
    #[serde(default)]
    col: Option<usize>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    values: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ApplyThemeArgs {
    path: String,
    theme: String,
    #[serde(default)]
    slides: Option<Vec<usize>>, // 1-based
}

#[derive(Deserialize)]
struct SearchReplaceArgs {
    path: String,
    query: String,
    #[serde(default)]
    replacement: Option<String>,
    #[serde(default)]
    case_sensitive: bool,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Deserialize)]
struct FocusViewArgs {
    path: String,
    #[serde(default)]
    slide: Option<usize>, // 1-based
    #[serde(default)]
    shape_index: Option<usize>,
    #[serde(default)]
    view_mode: Option<String>, // stage | grid
    #[serde(default)]
    show_notes: Option<bool>,
    #[serde(default)]
    presenting: Option<bool>,
    #[serde(default)]
    message: Option<String>,
}

#[derive(Deserialize)]
struct SvgSlideSpec {
    #[serde(default)]
    svg: Option<String>,
    #[serde(default)]
    svg_path: Option<String>,
    #[serde(default)]
    notes: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
struct ComposeSvgArgs {
    path: String,
    /// `"create"` (new/overwrite deck), `"append"` (insert into existing deck), or `"replace"` (overwrite 1-based `slide`).
    /// Defaults to `"create"` when the file does not yet exist, or `"append"` when it does.
    #[serde(default)]
    mode: Option<String>,
    /// 1-based target slide index (required for `"replace"`, optional insertion position for `"append"`).
    #[serde(default)]
    slide: Option<usize>,
    /// Multi-slide SVG definitions.
    #[serde(default)]
    slides: Vec<SvgSlideSpec>,
    /// Shorthand single-slide inline SVG XML.
    #[serde(default)]
    svg: Option<String>,
    /// Shorthand single-slide workspace `.svg` file path.
    #[serde(default)]
    svg_path: Option<String>,
    /// Shorthand single-slide speaker notes.
    #[serde(default)]
    notes: Option<String>,
    #[serde(default = "default_true")]
    overwrite: bool,
}

pub fn call(name: &str, workspace_root: &str, arguments: Value) -> Result<Value> {
    dispatch(Call {
        name: name.to_owned(),
        arguments,
        workspace_root: workspace_root.to_owned(),
    })
}

fn dispatch(req: Call) -> Result<Value> {
    let ws = Workspace::open(&req.workspace_root)?;
    let input = req.arguments;
    Ok(match req.name.as_str() {
        "ppt__inspect" => {
            let a: InspectArgs = serde_json::from_value(input)?;
            let (_, rel, deck) = ws.open_deck(&a.path)?;
            let slides: Vec<Value> = deck
                .slides
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    json!({
                        "slide": i + 1,
                        "title": s.title(),
                        "shape_count": s.shapes.len(),
                        "background": format!("#{:06X}", s.background),
                        "has_notes": !s.notes.trim().is_empty(),
                    })
                })
                .collect();
            json!({
                "path": rel,
                "slide_count": deck.slides.len(),
                "aspect": format!("{:.2}:1", deck.width / deck.height.max(1.0)),
                "footer_text": deck.footer_text,
                "show_slide_numbers": deck.show_slide_numbers,
                "slides": slides,
            })
        }
        "ppt__read_slide" => {
            let a: ReadSlideArgs = serde_json::from_value(input)?;
            let (_, rel, deck) = ws.open_deck(&a.path)?;
            let total = deck.slides.len();
            ensure!(a.slide >= 1 && a.slide <= total, "slide {} out of range (1..={total})", a.slide);
            let end = a.end_slide.unwrap_or(a.slide).clamp(a.slide, total);
            let mut out = Vec::new();
            for s_no in a.slide..=end {
                let s = &deck.slides[s_no - 1];
                let shapes: Vec<Value> = s
                    .shapes
                    .iter()
                    .enumerate()
                    .map(|(i, sh)| shape_summary(i, sh))
                    .collect();
                out.push(json!({
                    "slide": s_no,
                    "title": s.title(),
                    "background": format!("#{:06X}", s.background),
                    "notes": s.notes,
                    "shapes": shapes,
                }));
            }
            json!({
                "path": rel,
                "slide_count": total,
                "slides": out,
            })
        }
        "ppt__create_pptx" => {
            let a: CreatePptxArgs = serde_json::from_value(input)?;
            let (abs, rel) = ws.resolve(&a.path, &["pptx"])?;
            let mut deck = match a.template.as_deref().unwrap_or("blank").trim().to_ascii_lowercase().as_str() {
                "quarterly_review" | "demo" | "review" => PptDeck::demo(),
                "product_launch" | "launch" => PptDeck::product_launch(),
                _ => PptDeck::new(),
            };
            if let Some(t) = a.theme.as_deref().and_then(PptTheme::from_str_loose) {
                ops::apply_theme(&mut deck, t, None);
            }
            deck.export(&abs, a.overwrite)?;
            json!({
                "path": rel,
                "slide_count": deck.slides.len(),
                "created": true,
            })
        }
        "ppt__add_slide" => {
            let a: AddSlideArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            let insert_idx = a
                .at_slide
                .map(|p| p.saturating_sub(1).min(deck.slides.len()))
                .unwrap_or(deck.slides.len());
            let layout = a
                .layout
                .as_deref()
                .map(PptLayout::from_str_loose)
                .unwrap_or(PptLayout::TitleBody);
            let mut slide = PptSlide::from_layout(layout, insert_idx + 1);
            if let Some(bg) = a.background.as_deref() {
                slide.background = parse_hex_color(bg)?;
            }
            if let Some(t) = a.title.as_deref()
                && let Some(ti) = slide.title_index()
            {
                slide.shapes[ti].text = t.to_owned();
            }
            if let Some(sub) = a.subtitle.as_deref()
                && let Some(sh) = slide
                    .shapes
                    .iter_mut()
                    .find(|s| s.name.eq_ignore_ascii_case("Subtitle") || s.name.eq_ignore_ascii_case("Kicker"))
            {
                sh.text = sub.to_owned();
            }
            if let Some(body) = a.body.as_deref()
                && let Some(sh) = slide
                    .shapes
                    .iter_mut()
                    .find(|s| s.name.eq_ignore_ascii_case("Body") || s.name.eq_ignore_ascii_case("LeftCol"))
            {
                sh.text = body.to_owned();
            }
            if let Some(n) = a.notes {
                slide.notes = n;
            }
            deck.slides.insert(insert_idx, slide);
            if deck.show_slide_numbers || !deck.footer_text.is_empty() {
                let ft = deck.footer_text.clone();
                let sn = deck.show_slide_numbers;
                ops::apply_footer_and_numbers(&mut deck, &ft, sn);
            }
            deck.export(&abs, true)?;
            json!({
                "path": rel,
                "slide": insert_idx + 1,
                "slide_count": deck.slides.len(),
                "layout": layout.label(),
            })
        }
        "ppt__manage_slides" => {
            let a: ManageSlidesArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            let total = deck.slides.len();
            let act = a.action.trim().to_ascii_lowercase();
            let focus_slide: usize = match act.as_str() {
                "duplicate" => {
                    let s = a.slide.context("slide is required")?;
                    ensure!(s >= 1 && s <= total, "slide out of range");
                    let mut dup = deck.slides[s - 1].clone();
                    dup.primary = false;
                    deck.slides.insert(s, dup);
                    s + 1
                }
                "move" => {
                    let s = a.slide.context("slide is required")?;
                    let tgt = a.target_slide.context("target_slide is required")?;
                    ensure!(s >= 1 && s <= total && tgt >= 1 && tgt <= total, "slide out of range");
                    let item = deck.slides.remove(s - 1);
                    deck.slides.insert(tgt - 1, item);
                    tgt
                }
                "delete" => {
                    let s = a.slide.context("slide is required")?;
                    ensure!(total > 1, "cannot delete the last remaining slide");
                    ensure!(s >= 1 && s <= total, "slide out of range");
                    deck.slides.remove(s - 1);
                    s.min(deck.slides.len())
                }
                "set_background" => {
                    let s = a.slide.context("slide is required")?;
                    ensure!(s >= 1 && s <= total, "slide out of range");
                    let bg = parse_hex_color(a.background.as_deref().context("background required")?)?;
                    deck.slides[s - 1].background = bg;
                    s
                }
                "set_notes" => {
                    let s = a.slide.context("slide is required")?;
                    ensure!(s >= 1 && s <= total, "slide out of range");
                    deck.slides[s - 1].notes = a.notes.unwrap_or_default();
                    s
                }
                "set_footer_numbers" => {
                    let ft = a.footer_text.unwrap_or_else(|| deck.footer_text.clone());
                    let sn = a.show_slide_numbers.unwrap_or(deck.show_slide_numbers);
                    ops::apply_footer_and_numbers(&mut deck, &ft, sn);
                    a.slide.unwrap_or(1).clamp(1, deck.slides.len())
                }
                _ => bail!("unknown manage_slides action: {act}"),
            };
            deck.export(&abs, true)?;
            json!({
                "path": rel,
                "action": act,
                "slide": focus_slide,
                "slide_count": deck.slides.len(),
            })
        }
        "ppt__add_shape" => {
            let a: AddShapeArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            ensure!(a.slide >= 1 && a.slide <= deck.slides.len(), "slide out of range");
            let mut shape = match a.kind.as_deref().unwrap_or("text_box").trim().to_ascii_lowercase().as_str() {
                "card" => PptShape::card_block(),
                "round_card" | "round_rect" => PptShape::round_card(),
                "oval" | "badge" => PptShape::oval_badge(),
                "arrow" => PptShape::arrow_badge(),
                "line" | "divider" => PptShape::divider_line(),
                _ => PptShape::text_box(),
            };
            if let Some(n) = a.name {
                shape.name = n;
            }
            if let Some(t) = a.text {
                shape.text = t;
                if !matches!(shape.visual, PptVisual::Line) {
                    shape.text_box = true;
                }
            }
            if let Some(xywh) = a.xywh {
                shape.xywh = xywh;
            }
            if let Some(sz) = a.font_size {
                shape.size = sz.clamp(8.0, 120.0);
            }
            if let Some(fg) = a.fg.as_deref() {
                shape.fg = parse_hex_color(fg)?;
            }
            if let Some(fill) = a.fill.as_deref() {
                shape.fill = if fill.trim().is_empty() || fill.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(parse_hex_color(fill)?)
                };
            }
            if let Some(stroke) = a.stroke.as_deref() {
                shape.stroke = if stroke.trim().is_empty() || stroke.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(parse_hex_color(stroke)?)
                };
                if shape.stroke.is_some() && shape.stroke_width_pt <= 0.0 {
                    shape.stroke_width_pt = 1.2;
                }
            }
            if let Some(sw) = a.stroke_width_pt {
                shape.stroke_width_pt = sw.clamp(0.0, 12.0);
            }
            if let Some(b) = a.bold {
                shape.bold = b;
            }
            if let Some(i) = a.italic {
                shape.italic = i;
            }
            if let Some(u) = a.underline {
                shape.underline = u;
            }
            if let Some(bul) = a.bullets {
                shape.bullets = bul;
            }
            if let Some(al) = a.align.as_deref() {
                shape.align = PptAlign::from_str_loose(al);
            }
            if let Some(va) = a.valign.as_deref() {
                shape.valign = PptVAlign::from_str_loose(va);
            }
            let slide = &mut deck.slides[a.slide - 1];
            slide.shapes.push(shape);
            let idx = slide.shapes.len() - 1;
            deck.export(&abs, true)?;
            json!({
                "path": rel,
                "slide": a.slide,
                "shape_index": idx,
            })
        }
        "ppt__update_shape" => {
            let a: UpdateShapeArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            ensure!(a.slide >= 1 && a.slide <= deck.slides.len(), "slide out of range");
            let slide = &mut deck.slides[a.slide - 1];
            ensure!(a.shape_index < slide.shapes.len(), "shape_index out of range");
            let mut final_idx = Some(a.shape_index);
            if a.delete {
                slide.shapes.remove(a.shape_index);
                final_idx = None;
            } else if a.duplicate {
                let mut clone = slide.shapes[a.shape_index].clone();
                clone.index = None;
                clone.xywh[0] = (clone.xywh[0] + 0.03).min(0.92);
                clone.xywh[1] = (clone.xywh[1] + 0.03).min(0.92);
                slide.shapes.push(clone);
                final_idx = Some(slide.shapes.len() - 1);
            } else {
                let s = &mut slide.shapes[a.shape_index];
                if let Some(t) = a.text {
                    s.text = t;
                    s.text_box = true;
                }
                if let Some(xywh) = a.xywh {
                    s.xywh = xywh;
                }
                if let Some(sz) = a.font_size {
                    s.size = sz.clamp(8.0, 120.0);
                }
                if let Some(fg) = a.fg.as_deref() {
                    s.fg = parse_hex_color(fg)?;
                }
                if let Some(fill) = a.fill.as_deref() {
                    s.fill = if fill.trim().is_empty() || fill.eq_ignore_ascii_case("none") {
                        None
                    } else {
                        Some(parse_hex_color(fill)?)
                    };
                }
                if let Some(stroke) = a.stroke.as_deref() {
                    s.stroke = if stroke.trim().is_empty() || stroke.eq_ignore_ascii_case("none") {
                        None
                    } else {
                        Some(parse_hex_color(stroke)?)
                    };
                    if s.stroke.is_some() && s.stroke_width_pt <= 0.0 {
                        s.stroke_width_pt = 1.2;
                    }
                }
                if let Some(sw) = a.stroke_width_pt {
                    s.stroke_width_pt = sw.clamp(0.0, 12.0);
                }
                if let Some(b) = a.bold {
                    s.bold = b;
                }
                if let Some(i) = a.italic {
                    s.italic = i;
                }
                if let Some(u) = a.underline {
                    s.underline = u;
                }
                if let Some(bul) = a.bullets {
                    s.bullets = bul;
                }
                if let Some(al) = a.align.as_deref() {
                    s.align = PptAlign::from_str_loose(al);
                }
                if let Some(va) = a.valign.as_deref() {
                    s.valign = PptVAlign::from_str_loose(va);
                }
                if let Some(mode) = a.align_on_slide.as_deref().and_then(AlignOnSlide::from_str_loose) {
                    ops::align_shape_on_slide(s, mode);
                }
                if let Some(zop) = a.z_order.as_deref().and_then(ZOrderOp::from_str_loose) {
                    final_idx = ops::reorder_shape(slide, a.shape_index, zop);
                }
            }
            deck.export(&abs, true)?;
            json!({
                "path": rel,
                "slide": a.slide,
                "shape_index": final_idx,
            })
        }
        "ppt__insert_image" => {
            let a: InsertImageArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            ensure!(a.slide >= 1 && a.slide <= deck.slides.len(), "slide out of range");
            let (img_abs, img_rel) = ws.resolve(&a.image_path, &["png", "jpg", "jpeg", "webp", "gif", "bmp"])?;
            ensure!(img_abs.is_file(), "image file does not exist: {img_rel}");
            ensure!(img_abs.metadata()?.len() <= MAX_IMAGE_BYTES, "image exceeds 16 MiB limit");
            let bytes = std::fs::read(&img_abs)?;
            let ext = img_abs
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("png")
                .to_ascii_lowercase();
            let name = a.name.unwrap_or_else(|| {
                img_abs
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Image")
                    .to_owned()
            });
            let xywh = a.xywh.unwrap_or([0.08, 0.30, 0.44, 0.52]);
            let slide = &mut deck.slides[a.slide - 1];
            slide.shapes.push(PptShape::image_block(&name, bytes, &ext, xywh));
            let idx = slide.shapes.len() - 1;
            deck.export(&abs, true)?;
            json!({
                "path": rel,
                "slide": a.slide,
                "shape_index": idx,
                "image": img_rel,
            })
        }
        "ppt__manage_table" => {
            let a: ManageTableArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            ensure!(a.slide >= 1 && a.slide <= deck.slides.len(), "slide out of range");
            let slide = &mut deck.slides[a.slide - 1];
            let act = a.action.trim().to_ascii_lowercase();
            let shape_idx = match act.as_str() {
                "insert" => {
                    let rows = a.rows.unwrap_or_else(|| {
                        vec![
                            vec!["指标".into(), "当前".into(), "目标".into()],
                            vec!["可用性".into(), "99.9%".into(), "99.95%".into()],
                        ]
                    });
                    ensure!(!rows.is_empty(), "table rows cannot be empty");
                    let hf = match a.header_fill.as_deref() {
                        Some(c) => parse_hex_color(c)?,
                        None => 0x087164,
                    };
                    let xywh = a.xywh.unwrap_or([0.08, 0.36, 0.84, 0.42]);
                    slide.shapes.push(PptShape::table_with_data("数据表格", rows, xywh, hf));
                    slide.shapes.len() - 1
                }
                _ => {
                    let idx = a.shape_index.context("shape_index is required")?;
                    ensure!(idx < slide.shapes.len(), "shape_index out of range");
                    let PptVisual::Table { rows, header_fill } = &mut slide.shapes[idx].visual else {
                        bail!("target shape is not a table");
                    };
                    match act.as_str() {
                        "set_cell" => {
                            let r = a.row.context("row is required")?;
                            let c = a.col.context("col is required")?;
                            let cell = rows
                                .get_mut(r)
                                .and_then(|row| row.get_mut(c))
                                .context("cell coordinates out of range")?;
                            *cell = a.value.unwrap_or_default();
                        }
                        "add_row" => {
                            let cols = rows.first().map(Vec::len).unwrap_or(2);
                            let mut nr = a.values.unwrap_or_default();
                            nr.resize(cols, String::new());
                            rows.push(nr);
                        }
                        "add_col" => {
                            let vals = a.values.unwrap_or_default();
                            for (ri, r) in rows.iter_mut().enumerate() {
                                r.push(vals.get(ri).cloned().unwrap_or_default());
                            }
                        }
                        "delete_row" => {
                            ensure!(rows.len() > 1, "table must keep at least 1 row");
                            let r = a.row.unwrap_or(rows.len() - 1);
                            ensure!(r < rows.len(), "row out of range");
                            rows.remove(r);
                        }
                        "set_header_fill" => {
                            *header_fill = parse_hex_color(
                                a.header_fill.as_deref().context("header_fill required")?,
                            )?;
                        }
                        _ => bail!("unknown manage_table action: {act}"),
                    }
                    idx
                }
            };
            deck.export(&abs, true)?;
            json!({
                "path": rel,
                "slide": a.slide,
                "shape_index": shape_idx,
                "action": act,
            })
        }
        "ppt__apply_theme" => {
            let a: ApplyThemeArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            let theme = PptTheme::from_str_loose(&a.theme)
                .context("unknown theme (use pure_paper / business_blue / warm_sand / midnight_tech)")?;
            let filter: Option<Vec<usize>> = a.slides.map(|v| {
                v.into_iter()
                    .filter(|&s| s >= 1 && s <= deck.slides.len())
                    .map(|s| s - 1)
                    .collect()
            });
            let updated = ops::apply_theme(&mut deck, theme, filter.as_deref());
            deck.export(&abs, true)?;
            json!({
                "path": rel,
                "theme": theme.label(),
                "slides_updated": updated,
            })
        }
        "ppt__search_replace" => {
            let a: SearchReplaceArgs = serde_json::from_value(input)?;
            let (abs, rel, mut deck) = ws.open_deck(&a.path)?;
            let (hits, count) = ops::search_replace(
                &mut deck,
                &a.query,
                a.replacement.as_deref(),
                a.case_sensitive,
                a.dry_run,
            );
            let modified = !a.dry_run && a.replacement.is_some() && count > 0;
            if modified {
                deck.export(&abs, true)?;
            }
            let hit_json: Vec<Value> = hits
                .into_iter()
                .take(40)
                .map(|h| {
                    json!({
                        "slide": h.slide_index + 1,
                        "shape_index": h.shape_index,
                        "excerpt": h.excerpt,
                    })
                })
                .collect();
            json!({
                "path": rel,
                "matches": count,
                "modified": modified,
                "dry_run": a.dry_run,
                "hits": hit_json,
            })
        }
        "ppt__compose_svg" => {
            let mut a: ComposeSvgArgs = serde_json::from_value(input)?;
            if a.slides.is_empty() && (a.svg.is_some() || a.svg_path.is_some()) {
                a.slides.push(SvgSlideSpec {
                    svg: a.svg.take(),
                    svg_path: a.svg_path.take(),
                    notes: a.notes.take(),
                });
            }
            ensure!(
                !a.slides.is_empty(),
                "provide `slides` (array of {{svg|svg_path, notes?}}) or top-level `svg`/`svg_path`"
            );
            let (abs, rel) = ws.resolve(&a.path, &["pptx"])?;
            let mode = a
                .mode
                .as_deref()
                .map(|m| m.trim().to_ascii_lowercase())
                .unwrap_or_else(|| {
                    if abs.is_file() {
                        "append".to_owned()
                    } else {
                        "create".to_owned()
                    }
                });

            let mut compiled_slides = Vec::with_capacity(a.slides.len());
            let mut total_shapes = 0usize;
            let mut editable_text_shapes = 0usize;
            let mut native_shapes = 0usize;
            let mut rasterized_vectors = 0usize;
            let mut embedded_images = 0usize;

            for (idx, spec) in a.slides.iter().enumerate() {
                let raw_svg = if let Some(inline) = spec
                    .svg
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    inline.to_owned()
                } else if let Some(svg_path) = spec
                    .svg_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let (svg_abs, svg_rel) = ws.resolve(svg_path, &["svg"])?;
                    ensure!(svg_abs.is_file(), "SVG file does not exist: {svg_rel}");
                    std::fs::read_to_string(&svg_abs)
                        .with_context(|| format!("read SVG file {svg_rel}"))?
                } else {
                    bail!("slide {} requires `svg` or `svg_path`", idx + 1);
                };

                let (mut slide, stats) = crate::svg_import::parse_svg_slide(&raw_svg, |href| {
                    let (img_abs, img_rel) =
                        ws.resolve(href, &["png", "jpg", "jpeg", "webp", "gif", "bmp"])?;
                    ensure!(img_abs.is_file(), "image file does not exist: {img_rel}");
                    let meta = std::fs::metadata(&img_abs)?;
                    ensure!(
                        meta.len() <= MAX_IMAGE_BYTES,
                        "image exceeds 16 MiB limit: {img_rel}"
                    );
                    let bytes = std::fs::read(&img_abs)?;
                    let ext = img_abs
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("png")
                        .to_ascii_lowercase();
                    Ok((bytes, ext))
                })
                .with_context(|| format!("compile SVG for slide {}", idx + 1))?;

                if let Some(notes) = &spec.notes {
                    slide.notes = notes.clone();
                }
                total_shapes += stats.total_shapes;
                editable_text_shapes += stats.editable_text_shapes;
                native_shapes += stats.native_shapes;
                rasterized_vectors += stats.rasterized_vectors;
                embedded_images += stats.embedded_images;
                compiled_slides.push(slide);
            }

            let slides_composed = compiled_slides.len();
            let focus_slide: usize;
            let deck = match mode.as_str() {
                "create" => {
                    let mut d = PptDeck::new();
                    d.slides = compiled_slides;
                    focus_slide = 1;
                    d
                }
                "append" => {
                    let mut d = if abs.is_file() {
                        PptDeck::open(&abs)?
                    } else {
                        let mut empty = PptDeck::new();
                        empty.slides.clear();
                        empty
                    };
                    let insert_at = a
                        .slide
                        .map(|p| p.saturating_sub(1).min(d.slides.len()))
                        .unwrap_or(d.slides.len());
                    focus_slide = insert_at + 1;
                    for (offset, s) in compiled_slides.into_iter().enumerate() {
                        d.slides.insert(insert_at + offset, s);
                    }
                    d
                }
                "replace" => {
                    ensure!(abs.is_file(), "PPTX file does not exist: {rel}");
                    let mut d = PptDeck::open(&abs)?;
                    let start = a.slide.context("`slide` (1-based) is required when mode is 'replace'")?;
                    ensure!(
                        start >= 1 && start <= d.slides.len(),
                        "slide {start} out of range (1..={})",
                        d.slides.len()
                    );
                    focus_slide = start;
                    let idx0 = start - 1;
                    let mut iter = compiled_slides.into_iter();
                    if let Some(first) = iter.next() {
                        d.slides[idx0] = first;
                    }
                    for (offset, extra) in iter.enumerate() {
                        d.slides.insert(idx0 + 1 + offset, extra);
                    }
                    d
                }
                other => bail!("unsupported mode '{other}' (expected create | append | replace)"),
            };

            let overwrite_flag = if mode == "create" { a.overwrite } else { true };
            deck.export(&abs, overwrite_flag)?;
            json!({
                "path": rel,
                "mode": mode,
                "slide": focus_slide,
                "slide_count": deck.slides.len(),
                "slides_composed": slides_composed,
                "created": mode == "create",
                "total_shapes": total_shapes,
                "editable_text_shapes": editable_text_shapes,
                "native_shapes": native_shapes,
                "rasterized_vectors": rasterized_vectors,
                "embedded_images": embedded_images,
            })
        }
        "ppt__focus_view" => {
            let a: FocusViewArgs = serde_json::from_value(input)?;
            let (_, rel, deck) = ws.open_deck(&a.path)?;
            let total = deck.slides.len();
            if let Some(s) = a.slide {
                ensure!(s >= 1 && s <= total, "slide {s} out of range (1..={total})");
            }
            json!({
                "ok": true,
                "path": rel,
                "slide": a.slide,
                "slide_count": total,
                "shape_index": a.shape_index,
                "view_mode": a.view_mode,
                "show_notes": a.show_notes,
                "presenting": a.presenting,
                "message": a.message,
            })
        }
        _ => bail!("unknown PPT tool: {}", req.name),
    })
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message.chars().take(512).collect::<String>()}})
}

pub fn serve() -> Result<()> {
    let mut input = io::stdin().lock().take(INPUT_LIMIT as u64 + 2);
    let mut bytes = Vec::new();
    input.read_until(b'\n', &mut bytes)?;
    if bytes.len() > INPUT_LIMIT + 1 || (bytes.len() == INPUT_LIMIT + 1 && !bytes.ends_with(b"\n"))
    {
        println!("{}", error(&Value::Null, -32600, "request exceeds 1 MiB"));
        return Ok(());
    }
    let request: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => {
            println!("{}", error(&Value::Null, -32700, "invalid JSON"));
            return Ok(());
        }
    };
    let raw_id = &request["id"];
    let id = if raw_id.is_number() || raw_id.as_str().is_some_and(|v| v.len() <= 128) {
        raw_id
    } else {
        &Value::Null
    };
    let response = if request["jsonrpc"] != "2.0"
        || request.get("id").is_none()
        || (!raw_id.is_null() && id.is_null())
        || !request["method"].is_string()
    {
        error(id, -32600, "invalid JSON-RPC request")
    } else if request["method"] != "tools/call" {
        error(id, -32601, "unknown method")
    } else {
        match serde_json::from_value::<Call>(request["params"].clone())
            .map_err(anyhow::Error::from)
            .and_then(dispatch)
        {
            Ok(result) => json!({"jsonrpc":"2.0","id":id,"result":result}),
            Err(err) => error(id, -32602, &format!("{err:#}")),
        }
    };
    let mut encoded = serde_json::to_vec(&response)?;
    if encoded.len() >= OUTPUT_LIMIT {
        encoded = serde_json::to_vec(&error(
            id,
            -32000,
            "response exceeds 200 KiB; request fewer slides",
        ))?;
    }
    let mut stdout = io::stdout().lock();
    stdout.write_all(&encoded)?;
    stdout.write_all(b"\n")?;
    Ok(())
}
