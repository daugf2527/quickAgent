//! Handlers for Commercial Poster & Commercial Illustration workflows in Design Studio:
//! - Non-destructive grayscale Layer Masks (`图层黑白蒙版`) with live black/white brush painting
//! - Magic Wand (`魔棒`) & Selection Mask operations (feather, invert, fill, clear, selection -> mask)
//! - Constrained raster brush painting inside active selections
//! - Layer & Document-wide Cinematic Gradient Map (`渐变映射`) & Brightness/Contrast
//! - Commercial Poster Typography (font family, tracking, line-height, vertical text, outline & outer glow)

use crate::QuickAgentApp;
use crate::state::{DesignPosterMsg, DesignTool, Message, rgb_to_hsv};
use iced::Task;
use rust_design::{
    GradientMapPreset, LayerFilters, LayerMask, NodeKind, Rgba8, SelectionMask, TILE_SIZE,
    TiledBitmap, render_document_pixmap,
};

const TILE_BYTES: usize = (TILE_SIZE as usize) * (TILE_SIZE as usize) * 4;

impl QuickAgentApp {
    /// Extended raster stroke commit supporting:
    /// 1) Non-destructive `LayerMask` black/white brush painting (`editing_layer_mask == true`)
    /// 2) Selection-constrained raster painting when `active_selection` is active
    /// 3) Standard raster brush/eraser painting
    pub(super) fn handle_commit_raster_stroke_poster(
        &mut self,
        points: Vec<[f32; 2]>,
        erase: bool,
    ) -> Task<Message> {
        if points.is_empty() {
            return Task::none();
        }
        self.state.design_studio.last_brush_doc_pt = points.last().copied();
        let mut brush = self.state.design_studio.brush;
        brush.radius = self.state.design_studio.brush_radius;
        brush.hardness = self.state.design_studio.brush_hardness;
        let color = self.state.design_studio.brush_color;
        let active_imported = self.state.design_studio.active_imported_brush().cloned();

        // 1. Layer Mask editing mode: paint directly into the selected layer's grayscale mask!
        if self.state.design_studio.editing_layer_mask
            && self
                .state
                .design_studio
                .selected_node()
                .is_some_and(|n| n.layer_mask.is_some())
        {
            self.state.design_studio.push_undo();
            let brush_is_dark =
                (0.299 * color.r as f32 + 0.587 * color.g as f32 + 0.114 * color.b as f32) < 128.0;
            if let Some(node) = self.state.design_studio.selected_node_mut()
                && let Some(lm) = node.layer_mask.as_mut()
            {
                let want_hide = erase || brush_is_dark;
                let paint_erase = if lm.inverted { !want_hide } else { want_hide };
                let mut mask_brush = brush;
                mask_brush.wet_mix = 0.0;
                mask_brush.hue_jitter = 0.0;
                mask_brush.value_jitter = 0.0;
                lm.bitmap.stroke_path_with_brush(
                    &points,
                    &mask_brush,
                    Rgba8::WHITE,
                    paint_erase,
                );
                lm.bitmap.prune_empty_tiles();
            }
            self.state.design_studio.dirty = true;
            self.state.design_studio.mark_changed(false);
            return Task::none();
        }

        // 2. Standard (or selection-constrained) raster brush painting
        self.state.design_studio.push_undo();
        let layer_id = self.state.design_studio.ensure_active_raster_layer();
        let selection = self
            .state
            .design_studio
            .active_selection
            .as_ref()
            .filter(|s| !s.is_empty())
            .cloned();

        if let Some(node) = self.state.design_studio.doc.find_node_mut(&layer_id)
            && let NodeKind::Raster { bitmap } = &mut node.kind
        {
            if let Some(sel) = selection {
                let before = bitmap.clone();
                let mut after = before.clone();
                if let Some(imp) = active_imported.as_ref() {
                    after.stroke_path_with_imported(&points, imp, &brush, color, erase);
                } else {
                    after.stroke_path_with_brush(&points, &brush, color, erase);
                }
                blend_bitmaps_with_selection(bitmap, &before, &after, &sel);
            } else if let Some(imp) = active_imported.as_ref() {
                bitmap.stroke_path_with_imported(&points, imp, &brush, color, erase);
            } else {
                bitmap.stroke_path_with_brush(&points, &brush, color, erase);
            }
        }
        self.state.design_studio.dirty = true;
        self.state.design_studio.rebuild_single_raster_texture(&layer_id);
        self.state.design_studio.mark_changed(false);
        Task::none()
    }

    pub(super) fn handle_design_poster(&mut self, msg: DesignPosterMsg) -> Task<Message> {
        use DesignPosterMsg::*;
        match msg {
            AddLayerMask => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    if node.layer_mask.is_none() {
                        self.state.design_studio.push_undo();
                        if let Some(n) = self.state.design_studio.selected_node_mut() {
                            n.layer_mask = Some(LayerMask::reveal_all());
                        }
                    }
                    self.state.design_studio.editing_layer_mask = true;
                    self.state.design_studio.tool = DesignTool::Brush;
                    self.state.design_studio.brush_color = Rgba8::rgb(0, 0, 0);
                    self.state.design_studio.active_fill = Rgba8::rgb(0, 0, 0);
                    self.state.design_studio.hsv = rgb_to_hsv(Rgba8::rgb(0, 0, 0));
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.notice =
                        Some("已添加图层黑白蒙版：黑笔擦隐、白笔恢复（点击「切换黑白」或按 X 切换）".into());
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            ToggleEditLayerMask => {
                let has_mask = self
                    .state
                    .design_studio
                    .selected_node()
                    .is_some_and(|n| n.layer_mask.is_some());
                if has_mask {
                    self.state.design_studio.editing_layer_mask =
                        !self.state.design_studio.editing_layer_mask;
                    if self.state.design_studio.editing_layer_mask {
                        self.state.design_studio.tool = DesignTool::Brush;
                        self.state.design_studio.brush_color = Rgba8::rgb(0, 0, 0);
                        self.state.design_studio.active_fill = Rgba8::rgb(0, 0, 0);
                        self.state.design_studio.hsv = rgb_to_hsv(Rgba8::rgb(0, 0, 0));
                        self.state.design_studio.notice =
                            Some("蒙版编辑中：黑笔擦隐 · 白笔无损恢复".into());
                    } else {
                        self.state.design_studio.notice = Some("已退出蒙版编辑，回到普通绘制".into());
                    }
                }
                Task::none()
            }
            InvertLayerMask => {
                if self
                    .state
                    .design_studio
                    .selected_node()
                    .is_some_and(|n| n.layer_mask.is_some())
                {
                    self.state.design_studio.push_undo();
                    if let Some(node) = self.state.design_studio.selected_node_mut()
                        && let Some(lm) = node.layer_mask.as_mut()
                    {
                        lm.inverted = !lm.inverted;
                    }
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            RemoveLayerMask => {
                if self
                    .state
                    .design_studio
                    .selected_node()
                    .is_some_and(|n| n.layer_mask.is_some())
                {
                    self.state.design_studio.push_undo();
                    if let Some(node) = self.state.design_studio.selected_node_mut() {
                        node.layer_mask = None;
                    }
                    self.state.design_studio.editing_layer_mask = false;
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            SwapMaskBlackWhite => {
                let c = self.state.design_studio.brush_color;
                let is_dark = (0.299 * c.r as f32 + 0.587 * c.g as f32 + 0.114 * c.b as f32) < 128.0;
                let next = if is_dark { Rgba8::WHITE } else { Rgba8::rgb(0, 0, 0) };
                self.state.design_studio.brush_color = next;
                self.state.design_studio.active_fill = next;
                self.state.design_studio.hsv = rgb_to_hsv(next);
                self.state.design_studio.notice = Some(if is_dark {
                    "蒙版画笔已切换为【白笔 · 恢复显示】".into()
                } else {
                    "蒙版画笔已切换为【黑笔 · 无损擦隐】".into()
                });
                Task::none()
            }
            MagicWandAt(pt) => {
                let tol = self.state.design_studio.wand_tolerance;
                let contig = self.state.design_studio.wand_contiguous;
                if let Ok(pm) = render_document_pixmap(&self.state.design_studio.doc, 1.0) {
                    let sel = SelectionMask::magic_wand_from_pixmap(
                        &pm,
                        pt[0].round() as i32,
                        pt[1].round() as i32,
                        tol,
                        contig,
                    );
                    let count = sel.selected_pixel_count();
                    self.state.design_studio.active_selection = Some(sel);
                    self.state.design_studio.rebuild_selection_overlay();
                    self.state.design_studio.notice = Some(format!(
                        "魔棒已选中 {count} 像素（容差 {tol}）· 可直接画笔限定涂色、羽化、反选或转图层蒙版"
                    ));
                }
                Task::none()
            }
            SetWandTolerance(tol) => {
                self.state.design_studio.wand_tolerance = tol.clamp(0, 128);
                Task::none()
            }
            ToggleWandContiguous => {
                self.state.design_studio.wand_contiguous =
                    !self.state.design_studio.wand_contiguous;
                Task::none()
            }
            FeatherSelection(px) => {
                if let Some(sel) = self.state.design_studio.active_selection.as_mut() {
                    sel.feather(px);
                    self.state.design_studio.rebuild_selection_overlay();
                    self.state.design_studio.notice = Some(format!("已对选区羽化 {px:.0} px"));
                }
                Task::none()
            }
            InvertSelection => {
                if let Some(sel) = self.state.design_studio.active_selection.as_mut() {
                    sel.invert();
                    self.state.design_studio.rebuild_selection_overlay();
                    self.state.design_studio.notice = Some("已反选当前选区".into());
                }
                Task::none()
            }
            FillSelection => {
                if let Some(sel) = self.state.design_studio.active_selection.clone()
                    && !sel.is_empty()
                {
                    self.state.design_studio.push_undo();
                    let layer_id = self.state.design_studio.ensure_active_raster_layer();
                    let color = self.state.design_studio.brush_color;
                    let op = self.state.design_studio.brush.opacity;
                    if let Some(node) = self.state.design_studio.doc.find_node_mut(&layer_id)
                        && let NodeKind::Raster { bitmap } = &mut node.kind
                    {
                        sel.fill_on_bitmap(bitmap, color, op);
                    }
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.rebuild_single_raster_texture(&layer_id);
                    self.state.design_studio.mark_changed(false);
                    self.state.design_studio.notice = Some("已按当前颜色填充选区".into());
                }
                Task::none()
            }
            ClearSelectionPixels => {
                if let Some(sel) = self.state.design_studio.active_selection.clone()
                    && !sel.is_empty()
                    && let Some(id) = self.state.design_studio.selected_id.clone()
                {
                    self.state.design_studio.push_undo();
                    if let Some(node) = self.state.design_studio.doc.find_node_mut(&id)
                        && let NodeKind::Raster { bitmap } = &mut node.kind
                    {
                        sel.clear_on_bitmap(bitmap);
                    }
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.rebuild_single_raster_texture(&id);
                    self.state.design_studio.mark_changed(false);
                    self.state.design_studio.notice = Some("已清空选中区域位图像素".into());
                }
                Task::none()
            }
            SelectionToLayerMask => {
                if let Some(sel) = self.state.design_studio.active_selection.clone()
                    && !sel.is_empty()
                    && self.state.design_studio.selected_node().is_some()
                {
                    self.state.design_studio.push_undo();
                    let lm = sel.to_layer_mask();
                    if let Some(node) = self.state.design_studio.selected_node_mut() {
                        node.layer_mask = Some(lm);
                    }
                    self.state.design_studio.active_selection = None;
                    self.state.design_studio.active_selection_overlay = None;
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                    self.state.design_studio.notice =
                        Some("已将选区转为当前图层的无损黑白蒙版".into());
                }
                Task::none()
            }
            ClearSelection => {
                self.state.design_studio.active_selection = None;
                self.state.design_studio.active_selection_overlay = None;
                Task::none()
            }
            SetLayerBrightness(v) => {
                self.handle_layer_filter_change(|fl| fl.brightness = v.clamp(-0.5, 0.5))
            }
            SetLayerContrast(v) => {
                self.handle_layer_filter_change(|fl| fl.contrast = v.clamp(-0.5, 0.5))
            }
            SetLayerGradientMap(preset) => self.handle_layer_filter_change(|fl| {
                fl.gradient_map = preset;
                if preset != GradientMapPreset::None && fl.gradient_map_strength <= 0.01 {
                    fl.gradient_map_strength = 0.65;
                }
            }),
            SetLayerGradientMapStrength(v) => {
                self.handle_layer_filter_change(|fl| fl.gradient_map_strength = v.clamp(0.0, 1.0))
            }
            SetDocGradientMap(preset) => {
                self.state.design_studio.doc.post_grade.gradient_map = preset;
                if preset != GradientMapPreset::None
                    && self.state.design_studio.doc.post_grade.gradient_map_strength <= 0.01
                {
                    self.state.design_studio.doc.post_grade.gradient_map_strength = 0.55;
                }
                self.state.design_studio.dirty = true;
                self.state.design_studio.mark_changed(false);
                Task::none()
            }
            SetDocGradientMapStrength(v) => {
                self.state.design_studio.doc.post_grade.gradient_map_strength = v.clamp(0.0, 1.0);
                self.state.design_studio.dirty = true;
                self.state.design_studio.mark_changed(false);
                Task::none()
            }
            SetDocBrightness(v) => {
                self.state.design_studio.doc.post_grade.brightness = v.clamp(-0.5, 0.5);
                self.state.design_studio.dirty = true;
                self.state.design_studio.mark_changed(false);
                Task::none()
            }
            SetDocContrast(v) => {
                self.state.design_studio.doc.post_grade.contrast = v.clamp(-0.5, 0.5);
                self.state.design_studio.dirty = true;
                self.state.design_studio.mark_changed(false);
                Task::none()
            }
            SetDocPaperGrain(v) => {
                self.state.design_studio.doc.paper_grain = v.clamp(0.0, 1.0);
                self.state.design_studio.dirty = true;
                self.state.design_studio.mark_changed(false);
                Task::none()
            }
            ResetDocPostGrade => {
                self.state.design_studio.doc.post_grade = LayerFilters::default();
                self.state.design_studio.doc.paper_grain = 0.0;
                self.state.design_studio.dirty = true;
                self.state.design_studio.mark_changed(false);
                Task::none()
            }
            SetValueCheckMode(mode) => {
                self.state.design_studio.value_check_mode = mode;
                self.state.design_studio.rebuild_composited_canvas();
                self.state.design_studio.canvas_revision =
                    self.state.design_studio.canvas_revision.wrapping_add(1);
                self.state.design_studio.notice = Some(match mode {
                    rust_design::ValueCheckMode::Color => "已切回原彩视图".into(),
                    rust_design::ValueCheckMode::Grayscale => {
                        "明度检查：黑白灰模式（仅视图预览，不改动原画）".into()
                    }
                    rust_design::ValueCheckMode::Value2Band => {
                        "明度检查：黑白二分模式（Notan 亮暗形状观察）".into()
                    }
                    rust_design::ValueCheckMode::Value4Band => {
                        "明度检查：四阶黑白灰模式（高光/亮灰/暗灰/重暗）".into()
                    }
                });
                Task::none()
            }
            CycleValueCheckMode => {
                let next = self.state.design_studio.value_check_mode.next();
                self.handle_design_poster(SetValueCheckMode(next))
            }
            SetLassoSelectionMode(enabled) => {
                self.state.design_studio.lasso_selection_mode = enabled;
                self.state.design_studio.notice = Some(if enabled {
                    "套索模式：圈定选区（松手锁定蚂蚁线，切画笔可在选区内自由上色不越界）".into()
                } else {
                    "套索模式：直接铺调（松手按当前笔刷/渐变直接铺满区域）".into()
                });
                Task::none()
            }
            SetTextFontStyle(fs) => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.font_style = fs;
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            SetTextLetterSpacing(v) => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.letter_spacing = v.clamp(-6.0, 48.0);
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            SetTextLineHeight(v) => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.line_height = v.clamp(0.85, 2.8);
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            ToggleTextVertical => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.vertical = !node.text_style.vertical;
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            SetTextOutlineColor(col) => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.stroke_color = col;
                    if col.is_some() && node.text_style.stroke_width <= 0.1 {
                        node.text_style.stroke_width = 2.5;
                    }
                    if col.is_none() {
                        node.text_style.stroke_width = 0.0;
                    }
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            SetTextOutlineWidth(w) => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.stroke_width = w.clamp(0.0, 20.0);
                    if w > 0.1 && node.text_style.stroke_color.is_none() {
                        node.text_style.stroke_color = Some(Rgba8::rgb(0x0F, 0x17, 0x2A));
                    }
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            SetTextGlowColor(col) => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.glow_color = col;
                    if col.is_some() && node.text_style.glow_radius <= 0.5 {
                        node.text_style.glow_radius = 10.0;
                    }
                    if col.is_none() {
                        node.text_style.glow_radius = 0.0;
                    }
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            SetTextGlowRadius(r) => {
                if let Some(node) = self.state.design_studio.selected_node_mut() {
                    node.text_style.glow_radius = r.clamp(0.0, 40.0);
                    if r > 0.5 && node.text_style.glow_color.is_none() {
                        node.text_style.glow_color = Some(Rgba8::rgb(0x38, 0xBD, 0xF8));
                    }
                    self.state.design_studio.dirty = true;
                    self.state.design_studio.mark_changed(false);
                }
                Task::none()
            }
            ToggleColorPopover(target) => {
                let ds = &mut self.state.design_studio;
                if ds.color_popover == Some(target) {
                    ds.color_popover = None;
                } else {
                    ds.hsv = rgb_to_hsv(ds.active_fill);
                    ds.secondary_hsv = rgb_to_hsv(ds.active_stroke);
                    ds.color_popover = Some(target);
                }
                Task::none()
            }
            CloseColorPopover => {
                self.state.design_studio.color_popover = None;
                Task::none()
            }
            ResetDefaultColors => {
                let ds = &mut self.state.design_studio;
                let fg = Rgba8::rgb(0x1F, 0x1F, 0x1F);
                let bg = Rgba8::WHITE;
                ds.active_fill = fg;
                ds.brush_color = fg;
                ds.active_stroke = bg;
                ds.hsv = rgb_to_hsv(fg);
                ds.secondary_hsv = rgb_to_hsv(bg);
                ds.fill_hex_input = fg.to_hex();
                ds.stroke_hex_input = bg.to_hex();
                Task::none()
            }
            SetPopoverHsv { h, s, v } => {
                let target = self
                    .state
                    .design_studio
                    .color_popover
                    .unwrap_or(crate::state::DesignColorPickerTarget::Foreground);
                let h = h.rem_euclid(360.0);
                let s = s.clamp(0.0, 1.0);
                let v = v.clamp(0.0, 1.0);
                let color = crate::state::hsv_to_rgb(h, s, v);
                match target {
                    crate::state::DesignColorPickerTarget::Foreground => {
                        let ds = &mut self.state.design_studio;
                        ds.hsv = [h, s, v];
                        ds.brush_color = color;
                        ds.active_fill = color;
                        ds.fill_hex_input = color.to_hex();
                    }
                    crate::state::DesignColorPickerTarget::Secondary => {
                        let ds = &mut self.state.design_studio;
                        ds.secondary_hsv = [h, s, v];
                        ds.active_stroke = color;
                        ds.stroke_hex_input = color.to_hex();
                    }
                }
                Task::none()
            }
            SetPopoverColor(color) => {
                let target = self
                    .state
                    .design_studio
                    .color_popover
                    .unwrap_or(crate::state::DesignColorPickerTarget::Foreground);
                match target {
                    crate::state::DesignColorPickerTarget::Foreground => {
                        let ds = &mut self.state.design_studio;
                        ds.brush_color = color;
                        ds.active_fill = color;
                        ds.hsv = rgb_to_hsv(color);
                        ds.fill_hex_input = color.to_hex();
                    }
                    crate::state::DesignColorPickerTarget::Secondary => {
                        let ds = &mut self.state.design_studio;
                        ds.active_stroke = color;
                        ds.secondary_hsv = rgb_to_hsv(color);
                        ds.stroke_hex_input = color.to_hex();
                    }
                }
                Task::none()
            }
        }
    }
}

/// Blend `after` over `before` strictly weighted by `SelectionMask` alpha (`0..=255`).
fn blend_bitmaps_with_selection(
    dst: &mut TiledBitmap,
    before: &TiledBitmap,
    after: &TiledBitmap,
    sel: &SelectionMask,
) {
    let mut keys: std::collections::BTreeSet<(i32, i32)> = before.tiles.keys().copied().collect();
    keys.extend(after.tiles.keys().copied());
    let off_x = after.offset[0].round() as i32;
    let off_y = after.offset[1].round() as i32;
    let sw = sel.width as i32;
    let sh = sel.height as i32;

    dst.offset = after.offset;
    dst.tiles.clear();
    let empty_tile = vec![0u8; TILE_BYTES];
    for key in keys {
        let bt: &[u8] = before.tiles.get(&key).map(|t| t.as_slice()).unwrap_or(&empty_tile);
        let at: &[u8] = after.tiles.get(&key).map(|t| t.as_slice()).unwrap_or(&empty_tile);
        let mut out = vec![0u8; TILE_BYTES];
        let tile_x0 = key.0 * TILE_SIZE;
        let tile_y0 = key.1 * TILE_SIZE;
        let mut any = false;
        for ly in 0..(TILE_SIZE as usize) {
            let doc_y = tile_y0 + ly as i32 + off_y;
            for lx in 0..(TILE_SIZE as usize) {
                let doc_x = tile_x0 + lx as i32 + off_x;
                let ma = if doc_x >= 0 && doc_y >= 0 && doc_x < sw && doc_y < sh {
                    sel.alpha[(doc_y as usize) * (sel.width as usize) + (doc_x as usize)]
                } else {
                    0
                };
                let idx = (ly * (TILE_SIZE as usize) + lx) * 4;
                if ma == 0 {
                    out[idx..idx + 4].copy_from_slice(&bt[idx..idx + 4]);
                } else if ma == 255 {
                    out[idx..idx + 4].copy_from_slice(&at[idx..idx + 4]);
                } else {
                    let t = ma as f32 / 255.0;
                    let ba = bt[idx + 3] as f32 / 255.0;
                    let aa = at[idx + 3] as f32 / 255.0;
                    let oa = ba * (1.0 - t) + aa * t;
                    if oa > 1e-4 {
                        let inv = 1.0 / oa;
                        for ch in 0..3 {
                            let b_pre = (bt[idx + ch] as f32 / 255.0) * ba;
                            let a_pre = (at[idx + ch] as f32 / 255.0) * aa;
                            let v = ((b_pre * (1.0 - t) + a_pre * t) * inv).clamp(0.0, 1.0);
                            out[idx + ch] = (v * 255.0).round() as u8;
                        }
                        out[idx + 3] = (oa.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                }
                if out[idx + 3] > 0 {
                    any = true;
                }
            }
        }
        if any {
            dst.insert_tile(key.0, key.1, out);
        }
    }
}
