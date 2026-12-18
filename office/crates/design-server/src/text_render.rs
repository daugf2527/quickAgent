//! Cross-platform pure-Rust vector glyph rasterization (`ttf-parser` -> `tiny-skia`)
//! for `NodeKind::Text` during PNG export and raster previews.
//!
//! Works without shelling out to OS tools on Linux, macOS, and Windows:
//! loads system CJK + Latin TrueType/OpenType/TTC fonts once via `OnceLock`,
//! outlines each glyph directly into `tiny_skia::PathBuilder` cubic/quadratic curves,
//! and fills with full anti-aliasing, opacity, blend mode, and clip-mask support.

use crate::model::{BlendMode, PosterFontStyle, PosterTextStyle, Rgba8, TextAlign};
use crate::raster::to_skia_blend;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Mask, Paint as SkiaPaint, PathBuilder, Pixmap, Stroke,
    Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder, name_id};

#[derive(Clone)]
struct LoadedFont {
    data: Arc<Vec<u8>>,
    face_index: u32,
}

struct FontCatalog {
    regular: Vec<LoadedFont>,
    bold: Vec<LoadedFont>,
    serif: Vec<LoadedFont>,
    mono: Vec<LoadedFont>,
}

static SYSTEM_FONTS: OnceLock<FontCatalog> = OnceLock::new();

fn system_fonts() -> &'static FontCatalog {
    SYSTEM_FONTS.get_or_init(FontCatalog::discover)
}

impl FontCatalog {
    fn discover() -> Self {
        let mut regular = Vec::new();
        let mut bold = Vec::new();
        let mut loaded_regular_paths = HashSet::new();
        let mut loaded_bold_paths = HashSet::new();

        if let Some(custom) = std::env::var_os("QUICKAGENT_DESIGN_FONT") {
            let p = PathBuf::from(custom);
            if let Some(f) = load_font_file(&p, false) {
                loaded_regular_paths.insert(p.clone());
                regular.push(f);
            }
            if let Some(f) = load_font_file(&p, true) {
                loaded_bold_paths.insert(p);
                bold.push(f);
            }
        }

        let (reg_candidates, bold_candidates) = platform_font_candidates();
        load_candidate_chain(&reg_candidates, false, &mut loaded_regular_paths, &mut regular);
        load_candidate_chain(&bold_candidates, true, &mut loaded_bold_paths, &mut bold);

        // If known paths missed (e.g., custom distro font layout), do a shallow fallback scan.
        if regular.is_empty() {
            let scanned = fallback_scan_font_dirs();
            load_candidate_chain(&scanned, false, &mut loaded_regular_paths, &mut regular);
        }

        let mut serif = Vec::new();
        let mut mono = Vec::new();
        let mut seen_serif = HashSet::new();
        let mut seen_mono = HashSet::new();
        let (serif_candidates, mono_candidates) = platform_extra_font_candidates();
        load_candidate_chain(&serif_candidates, false, &mut seen_serif, &mut serif);
        load_candidate_chain(&mono_candidates, false, &mut seen_mono, &mut mono);

        Self {
            regular,
            bold,
            serif,
            mono,
        }
    }

    /// Resolve a character to `(font_ref, glyph_id, needs_faux_bold)` honoring `PosterFontStyle`.
    fn resolve_glyph_styled(
        &self,
        ch: char,
        prefer_bold: bool,
        style: PosterFontStyle,
    ) -> Option<(&LoadedFont, GlyphId, bool)> {
        let want_bold = prefer_bold || style == PosterFontStyle::Display;
        let primary_chain: &[LoadedFont] = match style {
            PosterFontStyle::Serif => &self.serif,
            PosterFontStyle::Mono => &self.mono,
            PosterFontStyle::Sans | PosterFontStyle::Display => &[],
        };
        for f in primary_chain {
            if let Ok(face) = Face::parse(&f.data, f.face_index)
                && let Some(gid) = face.glyph_index(ch)
                && gid.0 != 0
            {
                return Some((f, gid, want_bold));
            }
        }
        self.resolve_glyph(ch, want_bold)
    }

    /// Resolve a character to `(font_ref, glyph_id, needs_faux_bold)`.
    fn resolve_glyph(&self, ch: char, prefer_bold: bool) -> Option<(&LoadedFont, GlyphId, bool)> {
        if prefer_bold {
            for f in &self.bold {
                if let Ok(face) = Face::parse(&f.data, f.face_index)
                    && let Some(gid) = face.glyph_index(ch)
                    && gid.0 != 0
                {
                    return Some((f, gid, false));
                }
            }
        }
        for f in &self.regular {
            if let Ok(face) = Face::parse(&f.data, f.face_index)
                && let Some(gid) = face.glyph_index(ch)
                && gid.0 != 0
            {
                return Some((f, gid, prefer_bold));
            }
        }
        if !prefer_bold {
            for f in &self.bold {
                if let Ok(face) = Face::parse(&f.data, f.face_index)
                    && let Some(gid) = face.glyph_index(ch)
                    && gid.0 != 0
                {
                    return Some((f, gid, false));
                }
            }
        }
        None
    }

    fn primary_metrics(&self, prefer_bold: bool) -> (f32, f32) {
        let primary = if prefer_bold {
            self.bold.first().or_else(|| self.regular.first())
        } else {
            self.regular.first().or_else(|| self.bold.first())
        };
        if let Some(f) = primary
            && let Ok(face) = Face::parse(&f.data, f.face_index)
        {
            let upem = (face.units_per_em() as f32).max(1.0);
            let ascender = (face.ascender() as f32 / upem).clamp(0.65, 1.05);
            let line_h = ((face.height() as f32) / upem).clamp(1.15, 1.45);
            return (ascender, line_h);
        }
        (0.88, 1.3)
    }
}

fn load_candidate_chain(
    candidates: &[PathBuf],
    prefer_bold: bool,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<LoadedFont>,
) {
    let mut has_cjk = false;
    let mut has_latin = false;
    let mut extra_symbol_loaded = false;

    for path in candidates {
        if !seen.insert(path.clone()) {
            continue;
        }
        if !path.is_file() {
            continue;
        }
        let Some(loaded) = load_font_file(path, prefer_bold) else {
            continue;
        };
        let (covers_latin, covers_cjk) = Face::parse(&loaded.data, loaded.face_index)
            .map(|face| {
                (
                    face.glyph_index('A').is_some_and(|g| g.0 != 0),
                    face.glyph_index('中').is_some_and(|g| g.0 != 0),
                )
            })
            .unwrap_or((false, false));

        if has_cjk && has_latin {
            // Keep at most one extra lightweight Latin/symbol fallback (e.g. DejaVuSans/Arial)
            // for symbols like arrows/checkmarks missing from CJK-only faces.
            if extra_symbol_loaded || covers_cjk {
                continue;
            }
            extra_symbol_loaded = true;
        }

        has_latin |= covers_latin;
        has_cjk |= covers_cjk;
        out.push(loaded);

        if out.len() >= 3 && has_cjk && has_latin {
            break;
        }
    }
}

fn load_font_file(path: &Path, prefer_bold: bool) -> Option<LoadedFont> {
    let bytes = std::fs::read(path).ok()?;
    let data = Arc::new(bytes);
    let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1).max(1);
    let face_index = select_best_face_index(&data, count, prefer_bold)?;
    Some(LoadedFont { data, face_index })
}

fn select_best_face_index(data: &[u8], count: u32, prefer_bold: bool) -> Option<u32> {
    let mut best: Option<(i32, u32)> = None;
    for idx in 0..count {
        let Ok(face) = Face::parse(data, idx) else {
            continue;
        };
        let mut score = 0i32;
        if face.glyph_index('中').is_some_and(|g| g.0 != 0) {
            score += 40;
        }
        if face.glyph_index('A').is_some_and(|g| g.0 != 0) {
            score += 20;
        }

        let mut family_lower = String::new();
        let mut sub_lower = String::new();
        for name in face.names() {
            if let Some(s) = name.to_string() {
                match name.name_id {
                    name_id::FAMILY | name_id::FULL_NAME => {
                        if !family_lower.is_empty() {
                            family_lower.push(' ');
                        }
                        family_lower.push_str(&s.to_ascii_lowercase());
                    }
                    name_id::SUBFAMILY => {
                        if !sub_lower.is_empty() {
                            sub_lower.push(' ');
                        }
                        sub_lower.push_str(&s.to_ascii_lowercase());
                    }
                    _ => {}
                }
            }
        }

        // Prefer Simplified Chinese face inside multi-region CJK collections (NotoSansCJK / PingFang).
        if family_lower.contains(" sc")
            || family_lower.ends_with("sc")
            || family_lower.contains("hans")
            || family_lower.contains("yahei")
            || family_lower.contains("simhei")
            || family_lower.contains("pingfang sc")
        {
            score += 30;
        }
        if family_lower.contains("mono") {
            score -= 10;
        }

        let is_bold_face = face.is_bold()
            || sub_lower.contains("bold")
            || sub_lower.contains("semibold")
            || sub_lower.contains("demibold")
            || family_lower.contains("semibold");
        let is_italic_face = face.is_italic() || sub_lower.contains("italic") || sub_lower.contains("oblique");
        if is_italic_face {
            score -= 25;
        }
        if prefer_bold {
            if is_bold_face {
                score += 25;
            } else if sub_lower.contains("medium") {
                score += 10;
            }
        } else if !is_bold_face && !sub_lower.contains("light") && !sub_lower.contains("thin") {
            score += 15;
        }

        if best.is_none_or(|(best_score, _)| score > best_score) {
            best = Some((score, idx));
        }
    }
    best.map(|(_, idx)| idx)
}

#[cfg(target_os = "windows")]
fn platform_font_candidates() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let win_dir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let sys_fonts = win_dir.join("Fonts");
    let mut dirs = vec![sys_fonts];
    if let Some(local_app) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(local_app).join("Microsoft").join("Windows").join("Fonts"));
    }

    let reg_names = [
        "msyh.ttc",
        "msyh.ttf",
        "simhei.ttf",
        "Deng.ttf",
        "simsun.ttc",
        "segoeui.ttf",
        "arial.ttf",
    ];
    let bold_names = [
        "msyhbd.ttc",
        "msyhbd.ttf",
        "Dengb.ttf",
        "segoeuib.ttf",
        "arialbd.ttf",
    ];

    let mut reg = Vec::new();
    let mut bold = Vec::new();
    for dir in &dirs {
        for name in reg_names {
            reg.push(dir.join(name));
        }
        for name in bold_names {
            bold.push(dir.join(name));
        }
    }
    (reg, bold)
}

#[cfg(target_os = "macos")]
fn platform_font_candidates() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut reg = vec![
        PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
        PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc"),
        PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
        PathBuf::from("/System/Library/Fonts/STHeiti Light.ttc"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Songti.ttc"),
        PathBuf::from("/System/Library/Fonts/SFNS.ttf"),
        PathBuf::from("/System/Library/Fonts/Helvetica.ttc"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial.ttf"),
    ];
    let mut bold = vec![
        PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
        PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc"),
        PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
        PathBuf::from("/System/Library/Fonts/Supplemental/Arial Bold.ttf"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let user_fonts = PathBuf::from(home).join("Library").join("Fonts");
        reg.push(user_fonts.join("NotoSansCJK-Regular.ttc"));
        bold.push(user_fonts.join("NotoSansCJK-Bold.ttc"));
    }
    (reg, bold)
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn platform_font_candidates() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut reg = vec![
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansSC-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
        PathBuf::from("/usr/share/fonts/TTF/DejaVuSans.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf"),
    ];
    let mut bold = vec![
        PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"),
        PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc"),
        PathBuf::from("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Bold.ttc"),
        PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansSC-Bold.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
        PathBuf::from("/usr/share/fonts/TTF/DejaVuSans-Bold.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"),
        PathBuf::from("/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let user_fonts = PathBuf::from(home).join(".local").join("share").join("fonts");
        reg.insert(0, user_fonts.join("NotoSansCJK-Regular.ttc"));
        bold.insert(0, user_fonts.join("NotoSansCJK-Bold.ttc"));
    }
    (reg, bold)
}

fn platform_extra_font_candidates() -> (Vec<PathBuf>, Vec<PathBuf>) {
    #[cfg(target_os = "windows")]
    {
        let win_dir = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let sys_fonts = win_dir.join("Fonts");
        let serif = vec![
            sys_fonts.join("simsun.ttc"),
            sys_fonts.join("STSONG.TTF"),
            sys_fonts.join("georgia.ttf"),
            sys_fonts.join("times.ttf"),
        ];
        let mono = vec![
            sys_fonts.join("consola.ttf"),
            sys_fonts.join("cour.ttf"),
        ];
        (serif, mono)
    }
    #[cfg(target_os = "macos")]
    {
        let serif = vec![
            PathBuf::from("/System/Library/Fonts/Supplemental/Songti.ttc"),
            PathBuf::from("/System/Library/Fonts/Supplemental/STSong.ttf"),
            PathBuf::from("/System/Library/Fonts/Supplemental/Georgia.ttf"),
            PathBuf::from("/System/Library/Fonts/Times.ttc"),
        ];
        let mono = vec![
            PathBuf::from("/System/Library/Fonts/Menlo.ttc"),
            PathBuf::from("/System/Library/Fonts/SFNSMono.ttf"),
            PathBuf::from("/System/Library/Fonts/Courier.ttc"),
        ];
        (serif, mono)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let serif = vec![
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/noto-cjk/NotoSerifCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSerifSC-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation2/LiberationSerif-Regular.ttf"),
        ];
        let mono = vec![
            PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
            PathBuf::from("/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf"),
        ];
        (serif, mono)
    }
}

fn fallback_scan_font_dirs() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(target_os = "windows")]
    {
        if let Some(win_dir) = std::env::var_os("WINDIR") {
            roots.push(PathBuf::from(win_dir).join("Fonts"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        roots.push(PathBuf::from("/System/Library/Fonts"));
        roots.push(PathBuf::from("/Library/Fonts"));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        roots.push(PathBuf::from("/usr/share/fonts"));
        roots.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            roots.push(PathBuf::from(home).join(".local").join("share").join("fonts"));
        }
    }

    let mut found = Vec::new();
    for root in roots {
        collect_font_files_shallow(&root, 3, &mut found);
        if found.len() >= 16 {
            break;
        }
    }
    found
}

fn collect_font_files_shallow(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth == 0 || out.len() >= 16 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_font_files_shallow(&path, depth - 1, out);
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let ext_lower = ext.to_ascii_lowercase();
            if matches!(ext_lower.as_str(), "ttf" | "otf" | "ttc" | "otc") {
                out.push(path);
                if out.len() >= 16 {
                    break;
                }
            }
        }
    }
}

struct SkiaOutlineBuilder<'a> {
    pb: &'a mut PathBuilder,
    pen_x: f32,
    baseline_y: f32,
    px_scale: f32,
}

impl<'a> SkiaOutlineBuilder<'a> {
    #[inline]
    fn tx(&self, x: f32) -> f32 {
        self.pen_x + x * self.px_scale
    }

    #[inline]
    fn ty(&self, y: f32) -> f32 {
        self.baseline_y - y * self.px_scale
    }
}

impl OutlineBuilder for SkiaOutlineBuilder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(self.tx(x), self.ty(y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(self.tx(x), self.ty(y));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb
            .quad_to(self.tx(x1), self.ty(y1), self.tx(x), self.ty(y));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.pb.cubic_to(
            self.tx(x1),
            self.ty(y1),
            self.tx(x2),
            self.ty(y2),
            self.tx(x),
            self.ty(y),
        );
    }

    fn close(&mut self) {
        self.pb.close();
    }
}

struct ShapedGlyph<'a> {
    font: &'a LoadedFont,
    gid: GlyphId,
    x: f32,
    px_scale: f32,
    faux_bold: bool,
}

fn kerning_between(face: &Face<'_>, left: GlyphId, right: GlyphId) -> f32 {
    let Some(kern) = face.tables().kern else {
        return 0.0;
    };
    for sub in kern.subtables {
        if sub.horizontal && !sub.variable
            && let Some(k) = sub.glyphs_kerning(left, right)
        {
            return k as f32;
        }
    }
    0.0
}

fn shape_line<'a>(
    catalog: &'a FontCatalog,
    line: &str,
    font_size: f32,
    bold: bool,
    style: PosterFontStyle,
    letter_spacing: f32,
) -> (Vec<ShapedGlyph<'a>>, f32) {
    let mut glyphs = Vec::with_capacity(line.len());
    let mut pen_x = 0.0f32;
    let mut prev: Option<(*const LoadedFont, GlyphId)> = None;
    let char_count = line.chars().filter(|&c| c != '\r').count();
    let mut emitted = 0usize;

    for ch in line.chars() {
        if ch == '\r' {
            continue;
        }
        emitted += 1;
        let extra_gap = if emitted < char_count { letter_spacing } else { 0.0 };
        if ch == '\t' {
            pen_x += font_size * 1.2 + extra_gap;
            prev = None;
            continue;
        }
        if let Some((font, gid, faux_bold)) = catalog.resolve_glyph_styled(ch, bold, style)
            && let Ok(face) = Face::parse(&font.data, font.face_index)
        {
            let px_scale = font_size / (face.units_per_em() as f32).max(1.0);
            let font_ptr = font as *const LoadedFont;
            if let Some((prev_ptr, prev_gid)) = prev
                && prev_ptr == font_ptr
            {
                pen_x += kerning_between(&face, prev_gid, gid) * px_scale;
            }
            glyphs.push(ShapedGlyph { font, gid, x: pen_x, px_scale, faux_bold });
            let adv = face
                .glyph_hor_advance(gid)
                .map(|a| a as f32 * px_scale)
                .unwrap_or_else(|| if ch.is_ascii() { font_size * 0.55 } else { font_size });
            pen_x += (adv + extra_gap).max(0.0);
            prev = Some((font_ptr, gid));
        } else {
            pen_x += if ch == ' ' {
                font_size * 0.33
            } else if ch.is_ascii() {
                font_size * 0.55
            } else {
                font_size
            } + extra_gap;
            prev = None;
        }
    }

    (glyphs, pen_x)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_node_styled(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    width: f32,
    content: &str,
    font_size: f32,
    bold: bool,
    color: Rgba8,
    align: TextAlign,
    text_style: PosterTextStyle,
    opacity: f32,
    blend_mode: BlendMode,
    scale: f32,
    clip_mask: Option<&Mask>,
) {
    if content.is_empty() || font_size <= 0.5 {
        return;
    }
    let catalog = system_fonts();
    if catalog.regular.is_empty() && catalog.bold.is_empty() {
        return;
    }

    let eff_bold = bold || text_style.font_style == PosterFontStyle::Display;
    let (ascender_ratio, auto_line_ratio) = catalog.primary_metrics(eff_bold);
    let line_height_ratio = if text_style.line_height > 0.05 {
        text_style.line_height.clamp(0.8, 3.0)
    } else {
        auto_line_ratio
    };
    let letter_spacing = text_style.letter_spacing.clamp(-6.0, 48.0);
    let line_step = font_size * line_height_ratio;
    let first_baseline = y + font_size * ascender_ratio;

    let mut normal_pb = PathBuilder::new();
    let mut faux_bold_pb = PathBuilder::new();

    if text_style.vertical {
        // Classic East Asian commercial poster vertical columns (right-to-left)
        let lines: Vec<&str> = content.split('\n').collect();
        let col_step = font_size * line_height_ratio.max(1.15);
        let total_cols_w = (lines.len().max(1) as f32) * col_step;
        let right_col_x = match align {
            TextAlign::Left => x + total_cols_w - col_step,
            TextAlign::Center => x + width * 0.5 + total_cols_w * 0.5 - col_step,
            TextAlign::Right => x + width - col_step,
        };
        let char_step = (font_size * 1.06 + letter_spacing).max(font_size * 0.65);
        for (col_idx, line) in lines.iter().enumerate() {
            let col_x = right_col_x - col_idx as f32 * col_step;
            let mut pen_y = first_baseline;
            for ch in line.chars() {
                if ch == '\r' {
                    continue;
                }
                if ch == ' ' {
                    pen_y += char_step * 0.6;
                    continue;
                }
                if let Some((font, gid, faux_bold)) =
                    catalog.resolve_glyph_styled(ch, eff_bold, text_style.font_style)
                    && let Ok(face) = Face::parse(&font.data, font.face_index)
                {
                    let px_scale = font_size / (face.units_per_em() as f32).max(1.0);
                    let adv = face
                        .glyph_hor_advance(gid)
                        .map(|a| a as f32 * px_scale)
                        .unwrap_or(font_size);
                    let glyph_x = col_x + (font_size - adv) * 0.5;
                    let target_pb = if faux_bold {
                        &mut faux_bold_pb
                    } else {
                        &mut normal_pb
                    };
                    let mut builder = SkiaOutlineBuilder {
                        pb: target_pb,
                        pen_x: glyph_x,
                        baseline_y: pen_y,
                        px_scale,
                    };
                    let _ = face.outline_glyph(gid, &mut builder);
                }
                pen_y += char_step;
            }
        }
    } else {
        for (line_idx, line) in content.split('\n').enumerate() {
            if line.is_empty() {
                continue;
            }
            let (glyphs, line_width) = shape_line(
                catalog,
                line,
                font_size,
                eff_bold,
                text_style.font_style,
                letter_spacing,
            );
            let start_x = match align {
                TextAlign::Left => x,
                TextAlign::Center => x + width * 0.5 - line_width * 0.5,
                TextAlign::Right => x + width - line_width,
            };
            let baseline_y = first_baseline + line_idx as f32 * line_step;

            for g in glyphs {
                let Ok(face) = Face::parse(&g.font.data, g.font.face_index) else {
                    continue;
                };
                let target_pb = if g.faux_bold {
                    &mut faux_bold_pb
                } else {
                    &mut normal_pb
                };
                let mut builder = SkiaOutlineBuilder {
                    pb: target_pb,
                    pen_x: start_x + g.x,
                    baseline_y,
                    px_scale: g.px_scale,
                };
                let _ = face.outline_glyph(g.gid, &mut builder);
            }
        }
    }

    let normal_path = normal_pb.finish();
    let faux_path = faux_bold_pb.finish();
    let transform = Transform::from_scale(scale, scale);

    // 1. Optional Poster Outer Glow / Neon Halo behind text
    if let Some(gc) = text_style.glow_color
        && text_style.glow_radius > 0.5
        && let Some(mut glow_pm) = Pixmap::new(pixmap.width(), pixmap.height())
    {
        let mut g_paint = SkiaPaint {
            anti_alias: true,
            ..SkiaPaint::default()
        };
        g_paint.set_color(
            Color::from_rgba(
                gc.r as f32 / 255.0,
                gc.g as f32 / 255.0,
                gc.b as f32 / 255.0,
                (gc.alpha_f32() * opacity).clamp(0.0, 1.0),
            )
            .unwrap_or(Color::TRANSPARENT),
        );
        let glow_spread = Stroke {
            width: (text_style.glow_radius * 0.35).clamp(1.0, 10.0),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if let Some(ref path) = normal_path {
            glow_pm.fill_path(path, &g_paint, FillRule::Winding, transform, None);
            glow_pm.stroke_path(path, &g_paint, &glow_spread, transform, None);
        }
        if let Some(ref path) = faux_path {
            glow_pm.fill_path(path, &g_paint, FillRule::Winding, transform, None);
            glow_pm.stroke_path(path, &g_paint, &glow_spread, transform, None);
        }
        crate::filters::gaussian_blur_premul(
            &mut glow_pm,
            (text_style.glow_radius * scale).clamp(1.0, 64.0),
        );
        let pm_paint = tiny_skia::PixmapPaint {
            opacity: 1.0,
            blend_mode: to_skia_blend(blend_mode),
            quality: tiny_skia::FilterQuality::Nearest,
        };
        pixmap.draw_pixmap(0, 0, glow_pm.as_ref(), &pm_paint, Transform::identity(), clip_mask);
    }

    // 2. Optional Poster Outline Stroke behind fill (preserves crisp inner glyph silhouette!)
    if let Some(sc) = text_style.stroke_color
        && text_style.stroke_width > 0.1
    {
        let mut st_paint = SkiaPaint {
            anti_alias: true,
            blend_mode: to_skia_blend(blend_mode),
            ..SkiaPaint::default()
        };
        st_paint.set_color(
            Color::from_rgba(
                sc.r as f32 / 255.0,
                sc.g as f32 / 255.0,
                sc.b as f32 / 255.0,
                (sc.alpha_f32() * opacity).clamp(0.0, 1.0),
            )
            .unwrap_or(Color::TRANSPARENT),
        );
        let outline = Stroke {
            width: (text_style.stroke_width * 2.0).clamp(0.5, 48.0),
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if let Some(ref path) = normal_path {
            pixmap.stroke_path(path, &st_paint, &outline, transform, clip_mask);
        }
        if let Some(ref path) = faux_path {
            pixmap.stroke_path(path, &st_paint, &outline, transform, clip_mask);
        }
    }

    // 3. Crisp Vector Glyph Fill
    let mut paint = SkiaPaint {
        anti_alias: true,
        blend_mode: to_skia_blend(blend_mode),
        ..SkiaPaint::default()
    };
    paint.set_color(
        Color::from_rgba(
            color.r as f32 / 255.0,
            color.g as f32 / 255.0,
            color.b as f32 / 255.0,
            (color.alpha_f32() * opacity).clamp(0.0, 1.0),
        )
        .unwrap_or(Color::TRANSPARENT),
    );

    if let Some(ref path) = normal_path {
        pixmap.fill_path(path, &paint, FillRule::Winding, transform, clip_mask);
        if text_style.font_style == PosterFontStyle::Display {
            let disp_stroke = Stroke {
                width: (font_size * 0.028).clamp(0.4, 3.0),
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pixmap.stroke_path(path, &paint, &disp_stroke, transform, clip_mask);
        }
    }
    if let Some(ref path) = faux_path {
        pixmap.fill_path(path, &paint, FillRule::Winding, transform, clip_mask);
        let faux_w = if text_style.font_style == PosterFontStyle::Display {
            (font_size * 0.052).clamp(0.6, 3.8)
        } else {
            (font_size * 0.032).clamp(0.4, 2.4)
        };
        let faux_stroke = Stroke {
            width: faux_w,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(path, &paint, &faux_stroke, transform, clip_mask);
    }
}
