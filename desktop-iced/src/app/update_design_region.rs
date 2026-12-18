//! Handlers for the human-usable physical Block-Shading (`铺调`) panel in Design Studio.

use crate::QuickAgentApp;
use crate::state::{
    Message, RegionFillConfig, RegionFillShadingKind, RegionFillStyleKind, RegionFillTarget,
    RegionLightPreset,
};
use iced::Task;
use rust_design::{
    DesignNode, NodeKind, RegionPaintParams, RegionShading, RegionShape, RegionStyle, Rgba8,
    TiledBitmap, paint_region,
};

pub(super) fn build_style(cfg: &RegionFillConfig) -> RegionStyle {
    match cfg.style {
        RegionFillStyleKind::CharcoalHatch => RegionStyle::CharcoalHatch {
            angle_deg: cfg.hatch_angle_deg,
            cross_angle_deg: Some(cfg.hatch_angle_deg + 30.0),
            spacing: cfg.spacing.clamp(2.5, 10.0),
            stroke_width: 1.5,
            cross_threshold: 0.38,
            grain: cfg.grain,
        },
        RegionFillStyleKind::CharcoalTone => RegionStyle::CharcoalTone { grain: cfg.grain },
        RegionFillStyleKind::WatercolorWash => RegionStyle::WatercolorWash {
            grain: cfg.grain,
            wet_edge: 0.55,
        },
        RegionFillStyleKind::ImpastoBlock => RegionStyle::ImpastoBlock {
            angle_deg: cfg.hatch_angle_deg,
            bristle_scale: (cfg.spacing * 2.4).clamp(6.0, 28.0),
            hue_jitter: 4.5,
            dry_edge: 0.45,
            grain: cfg.grain,
        },
        RegionFillStyleKind::GlowBloom => RegionStyle::GlowBloom { core_boost: 0.65 },
        RegionFillStyleKind::SoftErase => RegionStyle::SoftErase { grain: cfg.grain * 0.6 },
    }
}

fn lighten(col: Rgba8, factor: f32) -> Rgba8 {
    let mix = |c: u8| -> u8 {
        ((c as f32) + (248.0 - c as f32) * factor)
            .clamp(0.0, 255.0)
            .round() as u8
    };
    Rgba8::rgb(mix(col.r), mix(col.g), mix(col.b))
}

pub(super) fn build_shading(cfg: &RegionFillConfig, bounds: [f32; 4]) -> RegionShading {
    let [x, y, w, h] = bounds;
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let rx = (w * 0.5).max(4.0);
    let ry = (h * 0.5).max(4.0);
    match cfg.shading {
        RegionFillShadingKind::Flat => RegionShading::Flat {
            color: cfg.color,
            opacity: cfg.opacity,
        },
        RegionFillShadingKind::Linear => {
            let (from, to) = match cfg.light {
                RegionLightPreset::TopLeft => ([x, y + h * 0.5], [x + w, y + h * 0.5]),
                RegionLightPreset::TopRight => ([x + w, y + h * 0.5], [x, y + h * 0.5]),
                RegionLightPreset::TopCenter => ([cx, y], [cx, y + h]),
                RegionLightPreset::LeftSide => ([x, y], [x + w, y + h]),
            };
            RegionShading::Linear {
                from,
                to,
                color_from: cfg.color,
                color_to: lighten(cfg.color, 0.72),
                opacity_from: cfg.opacity,
                opacity_to: 0.04,
            }
        }
        RegionFillShadingKind::Radial => RegionShading::Radial {
            center: [cx, cy],
            radius: rx.max(ry),
            color_inner: cfg.color,
            color_outer: lighten(cfg.color, 0.6),
            opacity_inner: cfg.opacity,
            opacity_outer: 0.0,
            falloff: 1.35,
        },
        RegionFillShadingKind::SphereForm => RegionShading::SphereForm {
            center: [cx, cy],
            rx,
            ry,
            light_dir: cfg.light.light_dir(),
            midtone_color: lighten(cfg.color, 0.38),
            core_shadow_color: cfg.color,
            reflected_color: Some(lighten(cfg.color, 0.55)),
            opacity: cfg.opacity,
            terminator_pos: 0.05,
            reflected_strength: cfg.reflected_strength,
        },
    }
}

fn node_to_region_shape(node: &DesignNode) -> (RegionShape, [f32; 4]) {
    let bounds = node.bounds();
    match &node.kind {
        NodeKind::Rect {
            x,
            y,
            width,
            height,
            radius,
            ..
        } => (
            RegionShape::Rect {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                radius: *radius,
            },
            [*x, *y, *width, *height],
        ),
        NodeKind::Ellipse {
            x,
            y,
            width,
            height,
            ..
        } => (
            RegionShape::Ellipse {
                cx: *x + *width * 0.5,
                cy: *y + *height * 0.5,
                rx: (*width * 0.5).max(2.0),
                ry: (*height * 0.5).max(2.0),
                rotation_deg: 0.0,
            },
            [*x, *y, *width, *height],
        ),
        NodeKind::Path { points, closed, .. } if points.len() >= 3 && *closed => {
            let poly: Vec<[f32; 2]> = points.iter().map(|pt| pt.anchor).collect();
            (
                RegionShape::Polygon {
                    points: poly,
                    holes: Vec::new(),
                    smooth: 0.35,
                },
                bounds,
            )
        }
        _ => (
            RegionShape::Rect {
                x: bounds[0],
                y: bounds[1],
                width: bounds[2].max(4.0),
                height: bounds[3].max(4.0),
                radius: 0.0,
            },
            bounds,
        ),
    }
}

impl QuickAgentApp {
    pub(super) fn handle_apply_region_fill(&mut self, target: RegionFillTarget) -> Task<Message> {
        let cfg = self.state.design_studio.region_fill;
        let ab_w = self.state.design_studio.doc.artboard.width.max(64.0);
        let ab_h = self.state.design_studio.doc.artboard.height.max(64.0);

        match target {
            RegionFillTarget::FullCanvas => {
                self.state.design_studio.push_undo();
                let bounds = [0.0, 0.0, ab_w, ab_h];
                let mut bm = TiledBitmap::new();
                let mut bg_cfg = cfg;
                if bg_cfg.shading == RegionFillShadingKind::SphereForm {
                    bg_cfg.shading = RegionFillShadingKind::Linear;
                }
                let params = RegionPaintParams {
                    shape: RegionShape::Rect {
                        x: 0.0,
                        y: 0.0,
                        width: ab_w,
                        height: ab_h,
                        radius: 0.0,
                    },
                    shading: build_shading(&bg_cfg, bounds),
                    style: build_style(&bg_cfg),
                    feather_px: bg_cfg.feather_px,
                    fade: None,
                    alpha_lock: false,
                    seed: 101,
                };
                paint_region(&mut bm, ab_w, ab_h, &params, None);
                let node = DesignNode::new(
                    format!("衬底 · {}", bg_cfg.style.label()),
                    NodeKind::Raster { bitmap: bm },
                );
                let id = node.id.clone();
                self.state.design_studio.doc.layers.insert(0, node);
                self.state.design_studio.set_single_selection(Some(id.clone()));
                self.state.design_studio.rebuild_single_raster_texture(&id);
                self.state.design_studio.mark_changed(false);
                self.state.design_studio.notice =
                    Some(format!("已铺满画布衬底（{}）", bg_cfg.style.label()));
                Task::none()
            }
            RegionFillTarget::DemoSphere => {
                self.state.design_studio.push_undo();
                let r = (ab_w.min(ab_h) * 0.24).clamp(48.0, 180.0);
                let cx = ab_w * 0.48;
                let cy = ab_h * 0.50;
                let bounds = [cx - r, cy - r, r * 2.0, r * 2.0];
                let mut bm = TiledBitmap::new();
                // Clean warm plaster base silhouette
                paint_region(
                    &mut bm,
                    ab_w,
                    ab_h,
                    &RegionPaintParams {
                        shape: RegionShape::Ellipse {
                            cx,
                            cy,
                            rx: r,
                            ry: r,
                            rotation_deg: 0.0,
                        },
                        shading: RegionShading::Flat {
                            color: Rgba8::rgb(0xF8, 0xF5, 0xEE),
                            opacity: 1.0,
                        },
                        style: RegionStyle::CharcoalTone { grain: 0.20 },
                        feather_px: 1.2,
                        fade: None,
                        alpha_lock: false,
                        seed: 1,
                    },
                    None,
                );
                // Smooth 3D sphere form tonal base
                let mut sphere_cfg = cfg;
                sphere_cfg.shading = RegionFillShadingKind::SphereForm;
                paint_region(
                    &mut bm,
                    ab_w,
                    ab_h,
                    &RegionPaintParams {
                        shape: RegionShape::Ellipse {
                            cx,
                            cy,
                            rx: r,
                            ry: r,
                            rotation_deg: 0.0,
                        },
                        shading: build_shading(&sphere_cfg, bounds),
                        style: RegionStyle::CharcoalTone { grain: 0.36 },
                        feather_px: 0.0,
                        fade: None,
                        alpha_lock: true,
                        seed: 2,
                    },
                    None,
                );
                // Overlay selected physical medium (e.g. 30° charcoal hatching)
                if cfg.style != RegionFillStyleKind::CharcoalTone
                    && cfg.style != RegionFillStyleKind::SoftErase
                {
                    let mut overlay_cfg = sphere_cfg;
                    overlay_cfg.opacity = (cfg.opacity * 0.85).clamp(0.15, 0.95);
                    paint_region(
                        &mut bm,
                        ab_w,
                        ab_h,
                        &RegionPaintParams {
                            shape: RegionShape::Ellipse {
                                cx,
                                cy,
                                rx: r,
                                ry: r,
                                rotation_deg: 0.0,
                            },
                            shading: build_shading(&overlay_cfg, bounds),
                            style: build_style(&overlay_cfg),
                            feather_px: 0.0,
                            fade: None,
                            alpha_lock: true,
                            seed: 3,
                        },
                        None,
                    );
                }
                let node = DesignNode::new(
                    format!("石膏球 · {}", cfg.light.label()),
                    NodeKind::Raster { bitmap: bm },
                );
                let id = node.id.clone();
                self.state.design_studio.doc.layers.push(node);
                self.state.design_studio.set_single_selection(Some(id.clone()));
                self.state.design_studio.rebuild_single_raster_texture(&id);
                self.state.design_studio.mark_changed(false);
                self.state.design_studio.notice = Some(format!(
                    "已生成 3D 五大调石膏球（{} · {}），可用选区工具直接拖拽",
                    cfg.light.label(),
                    cfg.style.label()
                ));
                Task::none()
            }
            RegionFillTarget::SelectedShape => {
                let Some(sel) = self.state.design_studio.selected_node().cloned() else {
                    self.state.design_studio.notice = Some(
                        "请先在画布选中一个矩形、椭圆、封闭路径或位图图层，再点「铺到选中形状」"
                            .to_owned(),
                    );
                    return Task::none();
                };
                self.state.design_studio.push_undo();
                let (shape, bounds) = node_to_region_shape(&sel);
                let params = RegionPaintParams {
                    shape: shape.clone(),
                    shading: build_shading(&cfg, bounds),
                    style: build_style(&cfg),
                    feather_px: cfg.feather_px,
                    fade: None,
                    alpha_lock: cfg.alpha_lock && sel.is_raster(),
                    seed: 77,
                };
                if sel.is_raster() {
                    let target_id = sel.id.clone();
                    if let Some(node) = self.state.design_studio.doc.find_node_mut(&target_id)
                        && let NodeKind::Raster { bitmap } = &mut node.kind
                    {
                        paint_region(bitmap, ab_w, ab_h, &params, None);
                    }
                    self.state
                        .design_studio
                        .rebuild_single_raster_texture(&target_id);
                    self.state.design_studio.mark_changed(false);
                    self.state.design_studio.notice = Some(format!(
                        "已将「{} · {}」铺入位图图层「{}」",
                        cfg.style.label(),
                        cfg.shading.label(),
                        sel.name
                    ));
                    return Task::none();
                }

                // Vector shape selected -> render onto a crisp new raster layer right above it!
                let mut bm = TiledBitmap::new();
                if cfg.shading == RegionFillShadingKind::SphereForm
                    && cfg.style != RegionFillStyleKind::SoftErase
                {
                    // Warm plaster base under sphere_form shading so light side isn't transparent
                    paint_region(
                        &mut bm,
                        ab_w,
                        ab_h,
                        &RegionPaintParams {
                            shape: shape.clone(),
                            shading: RegionShading::Flat {
                                color: Rgba8::rgb(0xF8, 0xF5, 0xEE),
                                opacity: 1.0,
                            },
                            style: RegionStyle::CharcoalTone { grain: 0.20 },
                            feather_px: cfg.feather_px.min(2.0),
                            fade: None,
                            alpha_lock: false,
                            seed: 11,
                        },
                        None,
                    );
                    let mut locked_params = params;
                    locked_params.alpha_lock = true;
                    paint_region(&mut bm, ab_w, ab_h, &locked_params, None);
                } else {
                    paint_region(&mut bm, ab_w, ab_h, &params, None);
                }
                let node = DesignNode::new(
                    format!("{} · {}", sel.name, cfg.style.label()),
                    NodeKind::Raster { bitmap: bm },
                );
                let new_id = node.id.clone();
                let insert_at = self
                    .state
                    .design_studio
                    .doc
                    .layers
                    .iter()
                    .position(|n| n.id == sel.id)
                    .map(|idx| idx + 1)
                    .unwrap_or(self.state.design_studio.doc.layers.len());
                self.state
                    .design_studio
                    .doc
                    .layers
                    .insert(insert_at, node);
                self.state
                    .design_studio
                    .set_single_selection(Some(new_id.clone()));
                self.state
                    .design_studio
                    .rebuild_single_raster_texture(&new_id);
                self.state.design_studio.mark_changed(false);
                self.state.design_studio.notice = Some(format!(
                    "已按「{}」形状生成「{} · {}」块面图层",
                    sel.name,
                    cfg.style.label(),
                    cfg.shading.label()
                ));
                Task::none()
            }
        }
    }

    pub(super) fn handle_layer_filter_change(
        &mut self,
        f: impl FnOnce(&mut rust_design::LayerFilters),
    ) -> Task<Message> {
        if let Some(node) = self.state.design_studio.selected_node_mut() {
            f(&mut node.filters);
            self.state.design_studio.dirty = true;
            self.state.design_studio.mark_changed(false);
        }
        Task::none()
    }
}
