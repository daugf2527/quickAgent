//! `rust_design`: Pure-Rust Vector (Illustrator/SVG) + UI Artboard + Krita-inspired
//! sparse-tiled raster painting engine for QuickAgent Office Hub.

pub mod analyze;
pub mod bezier;
pub mod brush;
pub mod brush_pack;
pub mod flow;
pub mod filters;
pub mod handoff;
pub mod model;
pub mod photo;
pub mod prototype;
pub mod raster;
pub mod region;
pub mod render;
pub mod scene3d;
pub mod selection;
pub mod sketch;
pub mod svg_io;
pub mod text_render;

pub use analyze::{
    AnalysisDetail, ExtractedPlane, PrincipalAxisInfo, ReferenceAnalysis, ReferenceAnalysisParams,
    ReferenceAnchor, analyze_reference_file, analyze_reference_rgba,
};
pub use bezier::{
    bend_path_segment, closest_point_on_path, ellipse_to_bezier, eval_cubic, format_svg_path_d,
    insert_point_on_path, parse_svg_path_d, parse_svg_subpaths, path_bounds,
    remove_point_from_path, rounded_rect_to_bezier, smooth_freehand_to_bezier,
};
pub use brush::{BrushPresetId, BrushSettings, WatercolorStyle, WatercolorTexture};
pub use flow::{FlowProfile, FlowShape};
pub use brush_pack::{
    BrushTipMask, ImportedBrush, load_brush_file, load_brushes_from_dir, parse_gbr, parse_gih,
    parse_krita_bundle, parse_photoshop_abr,
};
pub use filters::{ValueCheckMode, apply_value_check_rgba};
pub use sketch::{
    BlendToneParams, HatchBlockParams, HatchBlockReport, HatchGradient, LiftToneParams,
    LiftToneReport, ShadowBandParams, ShadowSharpSide, SketchGuideParams, blend_tone, lift_tone,
    paint_hatch_block, paint_shadow_band, paint_sketch_guide,
};
pub use handoff::{
    ColorToken, DesignTokensSummary, HandoffUnit, SemanticCodeTarget, TypographyToken,
    apply_theme_variant, extract_design_tokens, generate_css_tokens, generate_design_md,
    generate_semantic_screen_code,
};
pub use model::{
    Artboard, ArtboardPreset, BezierPoint, BlendMode, DesignDocument, DesignNode,
    DesignStepBookmark, DesignTemplate, DropShadow, GradientMapPreset, GradientStop, LayerFilters,
    LayerMask, NodeKind, Paint, PosterFontStyle, PosterTextStyle, Rgba8, SourceScript, StrokeStyle,
    TextAlign, default_swatches,
};
pub use photo::{
    PhotoAdjustments, RgbaImageBuf,
    bokeh::{LensBlurParams, apply_lens_blur},
    color_pro::{HslBandAdjust, HslMixer, ProColorGrade, ToneCurves, apply_pro_color_grade, build_curve_lut},
    crop_document,
    genfill::{
        GenFillPrepared, composite_generative_fill, extract_subject_cutout,
        prepare_generative_fill, split_subject_layer_in_doc,
    },
    grade::apply_photo_adjustments,
    inpaint::{clone_stamp, inpaint_exemplar, poisson_seamless_blend},
    liquify::{LiquifyOp, apply_liquify},
    matte::{SubjectMaskParams, build_subject_mask, render_mask_overlay},
    perspective::{PerspectiveParams, apply_perspective_warp},
    rasterize_regions_mask,
    retouch::{FrequencySeparationParams, apply_frequency_separation},
};
pub use prototype::{
    PrdAnnotation, PrototypeLink, RedlineSegment, UiScreen, build_mobile_prototype_flow_template,
    compute_redlines, export_interactive_html_prototype, export_layer_slice_png,
    export_layer_slice_svg, export_screen_svg, generate_css_snippet,
    generate_css_snippet_with_unit, generate_iced_snippet, generate_tailwind_snippet,
    generate_tailwind_snippet_with_unit,
};
pub use raster::{TILE_SIZE, TiledBitmap};
pub use region::{
    DirectionalFade, RegionPaintParams, RegionPaintReport, RegionShading, RegionShape, RegionStyle,
    paint_region,
};
pub use render::{export_png, render_document_pixmap};
pub use selection::SelectionMask;
pub use scene3d::{
    Callout3D, Camera3D, Face3D, LeafDab3D, Light3D, Mat4, Material3D, Mesh3D, Render3DReport,
    Render3DStyle, Scene3D, Scene3DProject, SceneObject3D, SculptOp, Tree3DParams, Vec3,
    asaro_planar_head_mesh, bevel_mesh, box_mesh, cone_mesh, cylinder_mesh, export_project_obj,
    extrude_polygon_mesh, lathe_mesh, load_obj_str, mirror_mesh_x, procedural_tree_3d,
    render_scene3d_to_doc, sculpt_mesh, set_mesh_shading, slice_plane_mesh, sphere_mesh,
    subdivide_catmull_clark, torus_mesh,
};
pub use svg_io::{export_svg, import_svg, load_qdesign, save_qdesign};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn svg_roundtrip_preserves_artboard_gradients_and_bezier_paths() {
        let doc = DesignDocument::from_template(DesignTemplate::VectorLeafIcon);
        let svg = export_svg(&doc);
        assert!(svg.contains("<linearGradient"));
        assert!(svg.contains("<path d="));
        assert!(svg.contains(r#"viewBox="0 0 512 512""#));

        let imported = import_svg(&svg).expect("re-import exported SVG");
        assert_eq!(imported.artboard.width, 512.0);
        assert_eq!(imported.artboard.height, 512.0);
        assert!(
            imported.layers.len() >= 4,
            "expected vector layers to survive round-trip, got {}",
            imported.layers.len()
        );
        assert!(imported
            .layers
            .iter()
            .any(|n| matches!(n.kind, NodeKind::Path { closed: true, .. })));
    }

    #[test]
    fn pencil_smoothing_reduces_dense_freehand_points_to_cubic_bezier() {
        let raw: Vec<[f32; 2]> = (0..40)
            .map(|i| {
                let x = i as f32 * 5.0;
                let y = 100.0 + (i as f32 * 0.25).sin() * 32.0;
                [x, y]
            })
            .collect();
        let smoothed = smooth_freehand_to_bezier(&raw, 2.5);
        assert!(smoothed.len() < raw.len());
        assert!(smoothed.len() >= 3);
        let d = format_svg_path_d(&smoothed, false);
        assert!(d.starts_with("M 0 100"));
        assert!(d.contains(" C "));
        let (parsed, closed) = parse_svg_path_d(&d);
        assert!(!closed);
        assert_eq!(parsed.len(), smoothed.len());
    }

    #[test]
    fn sparse_tiled_raster_allocates_only_touched_tiles_and_erases_cleanly() {
        let mut bm = TiledBitmap::new();
        assert!(bm.is_empty());

        bm.stroke_segment([20.0, 20.0], [30.0, 24.0], 8.0, 0.7, Rgba8::rgb(29, 158, 117), false);
        assert_eq!(bm.tiles.len(), 1, "single small stroke stays inside 1 64x64 tile");
        assert!(bm.bounds().is_some());

        // Erase over the same area with hardness 1.0 and alpha 255 -> tile pruned to 0!
        bm.stroke_segment([20.0, 20.0], [30.0, 24.0], 24.0, 1.0, Rgba8::WHITE, true);
        assert!(bm.is_empty(), "fully erased tiles must be pruned to reclaim memory");
    }

    #[test]
    fn png_export_produces_valid_png_signature() {
        let mut doc = DesignDocument::from_template(DesignTemplate::VectorLeafIcon);
        if let Some(DesignNode {
            kind: NodeKind::Raster { bitmap },
            ..
        }) = doc.layers.last_mut()
        {
            bitmap.stroke_segment(
                [140.0, 240.0],
                [360.0, 260.0],
                10.0,
                0.5,
                Rgba8::rgb(236, 72, 153),
                false,
            );
        }
        let png_bytes = export_png(&doc, 1.0).expect("export PNG");
        assert!(png_bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        assert!(png_bytes.len() > 2000);
    }

    #[test]
    fn qdesign_json_roundtrip_preserves_tiled_raster_and_vectors() {
        let mut doc = DesignDocument::from_template(DesignTemplate::UiDashboardCard);
        let mut bm = TiledBitmap::new();
        bm.stroke_segment([10.0, 10.0], [40.0, 20.0], 6.0, 0.8, Rgba8::rgb(59, 130, 246), false);
        doc.layers.push(DesignNode::new("手绘标注", NodeKind::Raster { bitmap: bm }));
        let json = save_qdesign(&doc).unwrap();
        let loaded = load_qdesign(&json).unwrap();
        assert_eq!(doc, loaded);
    }

    #[test]
    fn krita_brush_presets_render_distinct_strokes() {
        for preset in [
            BrushPresetId::InkPen,
            BrushPresetId::SoftAirbrush,
            BrushPresetId::CharcoalPencil,
            BrushPresetId::PencilHatch,
            BrushPresetId::CrossHatch,
            BrushPresetId::Calligraphy,
            BrushPresetId::SparkleScatter,
        ] {
            let mut bm = TiledBitmap::new();
            let brush = preset.default_settings();
            bm.stroke_path_with_brush(
                &[[20.0, 30.0], [60.0, 45.0], [110.0, 32.0]],
                &brush,
                Rgba8::rgb(29, 158, 117),
                false,
            );
            assert!(
                !bm.is_empty(),
                "brush preset {:?} should paint non-empty tiles",
                preset
            );
        }
    }

    #[test]
    fn pencil_hatch_and_cross_hatch_brushes_render_world_space_lines() {
        let mut single = TiledBitmap::new();
        let mut hatch = BrushPresetId::PencilHatch.default_settings();
        hatch.radius = 28.0;
        hatch.angle_deg = -45.0;
        single.stroke_path_with_brush(
            &[[40.0, 60.0], [140.0, 60.0]],
            &hatch,
            Rgba8::rgb(42, 40, 38),
            false,
        );

        let mut cross = TiledBitmap::new();
        let mut ch = BrushPresetId::CrossHatch.default_settings();
        ch.radius = 28.0;
        ch.angle_deg = -45.0;
        cross.stroke_path_with_brush(
            &[[40.0, 60.0], [140.0, 60.0]],
            &ch,
            Rgba8::rgb(42, 40, 38),
            false,
        );

        // Measure pixel alpha contrast along the horizontal midline (must have distinct
        // dark pencil peaks and light paper valleys, not flat grey mud!).
        let sample_stats = |bm: &TiledBitmap| -> (u8, u8, u64) {
            let mut min_a = 255u8;
            let mut max_a = 0u8;
            let mut sum_a = 0u64;
            for x in 55i32..125 {
                let tx = x.div_euclid(64);
                let ty = 60i32.div_euclid(64);
                let lx = x.rem_euclid(64) as usize;
                let ly = 60i32.rem_euclid(64) as usize;
                let a = bm
                    .tiles
                    .get(&(tx, ty))
                    .map(|t| t[(ly * 64 + lx) * 4 + 3])
                    .unwrap_or(0);
                min_a = min_a.min(a);
                max_a = max_a.max(a);
                sum_a += a as u64;
            }
            (min_a, max_a, sum_a)
        };
        let (s_min, s_max, s_sum) = sample_stats(&single);
        let (_, c_max, c_sum) = sample_stats(&cross);
        assert!(
            s_max >= 70 && (s_max - s_min) >= 45,
            "PencilHatch must show distinct line-to-paper tonal contrast, got min={s_min}, max={s_max}"
        );
        assert!(
            c_max >= 80 && c_sum > s_sum,
            "CrossHatch should layer denser ink than single PencilHatch ({c_sum} vs {s_sum})"
        );

        // Respect alpha_lock: hatching onto an empty region must paint 0 pixels.
        let mut locked = TiledBitmap::new();
        locked.stroke_path_with_brush_opts(
            &[[40.0, 60.0], [120.0, 60.0]],
            &hatch,
            Rgba8::rgb(42, 40, 38),
            false,
            true,
        );
        assert!(locked.is_empty(), "alpha_lock must not paint on empty canvas");
    }

    #[test]
    fn raster_pixel_hit_test_selects_painted_pixels_and_falls_through_transparent_space() {
        let mut doc = DesignDocument::from_template(DesignTemplate::BlankSvg512);
        let mut bg_bm = TiledBitmap::new();
        paint_region(
            &mut bg_bm,
            512.0,
            512.0,
            &RegionPaintParams {
                shape: RegionShape::Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 400.0,
                    height: 400.0,
                    radius: 0.0,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::rgb(180, 175, 168),
                    opacity: 1.0,
                },
                style: RegionStyle::CharcoalTone { grain: 0.2 },
                feather_px: 0.0,
                fade: None,
                alpha_lock: false,
                seed: 1,
            },
            None,
        );
        let bg_node = DesignNode::new("背景", NodeKind::Raster { bitmap: bg_bm });
        let bg_id = bg_node.id.clone();

        let mut sphere_bm = TiledBitmap::new();
        paint_region(
            &mut sphere_bm,
            512.0,
            512.0,
            &RegionPaintParams {
                shape: RegionShape::Ellipse {
                    cx: 220.0,
                    cy: 220.0,
                    rx: 60.0,
                    ry: 60.0,
                    rotation_deg: 0.0,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::rgb(40, 38, 36),
                    opacity: 1.0,
                },
                style: RegionStyle::CharcoalTone { grain: 0.2 },
                feather_px: 0.0,
                fade: None,
                alpha_lock: false,
                seed: 2,
            },
            None,
        );
        let sphere_node = DesignNode::new("石膏球", NodeKind::Raster { bitmap: sphere_bm });
        let sphere_id = sphere_node.id.clone();

        doc.layers.push(bg_node);
        doc.layers.push(sphere_node);

        // Clicking on the sphere hits the top sphere raster layer
        assert_eq!(doc.hit_test_top(220.0, 220.0).as_deref(), Some(sphere_id.as_str()));
        // Clicking outside the sphere's painted pixels falls through to the background raster layer!
        assert_eq!(doc.hit_test_top(60.0, 60.0).as_deref(), Some(bg_id.as_str()));
        // Clicking outside both returns None
        assert_eq!(doc.hit_test_top(480.0, 480.0), None);
        // Marquee over the sphere includes both sphere and background
        let hits = doc.hit_test_rect(180.0, 180.0, 80.0, 80.0);
        assert!(hits.contains(&sphere_id));
        assert!(hits.contains(&bg_id));

        // Translating the sphere shifts its hit region cleanly
        doc.find_node_mut(&sphere_id).unwrap().translate(150.0, 0.0);
        assert_eq!(doc.hit_test_top(220.0, 220.0).as_deref(), Some(bg_id.as_str()));
        assert_eq!(doc.hit_test_top(370.0, 220.0).as_deref(), Some(sphere_id.as_str()));
    }

    #[test]
    fn pure_rust_ps_photo_pipeline_crop_matte_bokeh_inpaint_and_grade() {
        // Synthesize a 160x160 photo: warm wall background, distinct dark brown center subject,
        // plus a bright red clutter stripe on the left to remove.
        let mut buf = RgbaImageBuf::new(160, 160);
        for y in 0..160u32 {
            for x in 0..160u32 {
                let bg = [225u8, 215, 200, 255];
                let in_subject = x >= 55 && x <= 105 && y >= 45 && y <= 130;
                let in_clutter = x >= 12 && x <= 26 && y >= 20 && y <= 100;
                let px = if in_subject {
                    [110, 75, 45, 255]
                } else if in_clutter {
                    [220, 30, 30, 255]
                } else {
                    bg
                };
                buf.set_pixel(x, y, px);
            }
        }

        // 1. Exemplar inpainting removes the red clutter stripe cleanly back to warm wall color
        let hole = rasterize_regions_mask(160, 160, &[], &[], &[[10.0, 18.0, 18.0, 84.0]]);
        let cleaned = inpaint_exemplar(&buf, &hole, 4, None);
        let removed_px = cleaned.pixel(18, 60);
        assert!(
            removed_px[0] > 180 && removed_px[1] > 170 && removed_px[2] > 150,
            "red clutter should be replaced by wall color, got {removed_px:?}"
        );

        // 2. Subject matting separates center dark subject from light wall
        let mask = build_subject_mask(
            &cleaned,
            &SubjectMaskParams {
                fg_rect: Some([48.0, 38.0, 64.0, 98.0]),
                ..Default::default()
            },
        );
        assert!(mask[80 * 160 + 80] > 200, "subject center should be high alpha");
        assert!(mask[10 * 160 + 10] < 40, "far background should be near-zero alpha");

        // 3. Bleed-free lens bokeh & Camera Raw grading run cleanly
        let bokeh = apply_lens_blur(&cleaned, &mask, &LensBlurParams::default());
        let graded = apply_photo_adjustments(
            &bokeh,
            &PhotoAdjustments {
                exposure: 0.15,
                contrast: 0.2,
                temperature: 0.25,
                sharpen: 0.4,
                vignette: 0.25,
                ..Default::default()
            },
            None,
        );
        assert_eq!(graded.width, 160);
        assert_eq!(graded.height, 160);
    }

    #[test]
    fn subject_extraction_and_generative_fill_strictly_preserve_outside_and_subject_pixels() {
        let mut base = RgbaImageBuf::new(120, 120);
        for y in 0..120u32 {
            for x in 0..120u32 {
                // Warm beige wall background + distinct orange subject block in center
                let px = if (40..80).contains(&x) && (40..80).contains(&y) {
                    [210, 120, 45, 255]
                } else {
                    [225, 215, 195, 255]
                };
                base.set_pixel(x, y, px);
            }
        }
        let mut subject_mask = vec![0u8; 120 * 120];
        for y in 40..80 {
            for x in 40..80 {
                subject_mask[y * 120 + x] = 255;
            }
        }

        // 1. Split photo layer into independent transparent foreground layer + background layer
        let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
        doc.artboard.width = 120.0;
        doc.artboard.height = 120.0;
        let photo_node = DesignNode::new(
            "猫照片",
            NodeKind::Image {
                x: 0.0,
                y: 0.0,
                width: 120.0,
                height: 120.0,
                png_base64: base.to_png_base64().unwrap(),
                img_width: 120,
                img_height: 120,
                mask_png_base64: Some(
                    RgbaImageBuf::mask_to_png_base64(120, 120, &subject_mask).unwrap(),
                ),
                adjustments: PhotoAdjustments::default(),
            },
        );
        let bg_id = photo_node.id.clone();
        doc.layers.push(photo_node);
        let (fg_id, kept_bg_id) =
            split_subject_layer_in_doc(&mut doc, &bg_id, Some("猫咪主体"), true).unwrap();
        assert_eq!(kept_bg_id, bg_id);
        assert_ne!(fg_id, bg_id);
        assert_eq!(doc.layers.len(), 2);
        if let NodeKind::Image { png_base64, .. } = &doc.layers[1].kind {
            let fg_img = RgbaImageBuf::from_png_base64(png_base64).unwrap();
            assert_eq!(fg_img.pixel(60, 60), [210, 120, 45, 255]);
            assert_eq!(fg_img.pixel(5, 5)[3], 0, "background must be transparent in cutout");
        } else {
            panic!("expected extracted foreground image node");
        }

        // 2. Generative fill selection overlapping part of subject + wall on left
        let fill_sel = rasterize_regions_mask(120, 120, &[], &[], &[[10.0, 20.0, 50.0, 60.0]]);
        let prepared = prepare_generative_fill(
            &base,
            &fill_sel,
            Some(&subject_mask),
            true,
            true,
            16,
        )
        .unwrap();
        // Verify OpenAI mask PNG has alpha=0 inside editable selection and alpha=255 outside
        let mask_img = RgbaImageBuf::from_encoded_bytes(&prepared.mask_png).unwrap();
        let inner_rx = 20 - prepared.roi_x;
        let inner_ry = 30 - prepared.roi_y;
        assert_eq!(mask_img.pixel(inner_rx, inner_ry)[3], 0);
        assert_eq!(mask_img.pixel(0, 0)[3], 255);

        // Simulate an AI model returning a completely blue image (trying to overwrite everything!)
        let mut fake_ai = RgbaImageBuf::new(prepared.roi_w, prepared.roi_h);
        for y in 0..prepared.roi_h {
            for x in 0..prepared.roi_w {
                fake_ai.set_pixel(x, y, [40, 90, 220, 255]);
            }
        }
        let result = composite_generative_fill(
            &base,
            &fake_ai.to_png_bytes().unwrap(),
            &prepared,
            2,
            false,
            Some(&subject_mask),
        )
        .unwrap();

        // Inside selection (outside subject): updated to AI blue fill
        assert_eq!(result.pixel(22, 40), [40, 90, 220, 255]);
        // Inside overlapping subject region: 100% original orange pixel preserved!
        assert_eq!(result.pixel(45, 50), [210, 120, 45, 255]);
        // Outside selection: 100% original beige wall pixel preserved!
        assert_eq!(result.pixel(105, 105), [225, 215, 195, 255]);
    }

    #[test]
    fn liquify_curves_hsl_frequency_separation_and_perspective_warp_work() {
        // 1. Liquify push with freeze mask protection
        let mut img = RgbaImageBuf::new(100, 100);
        for y in 0..100u32 {
            for x in 0..100u32 {
                let is_dot = ((x as i32 - 40).pow(2) + (y as i32 - 50).pow(2)) <= 36;
                let is_frozen_bar = (75..85).contains(&x);
                let px = if is_dot {
                    [240, 60, 60, 255]
                } else if is_frozen_bar {
                    [30, 180, 90, 255]
                } else {
                    [230, 230, 230, 255]
                };
                img.set_pixel(x, y, px);
            }
        }
        let mut freeze = vec![0u8; 100 * 100];
        for y in 0..100 {
            for x in 72..90 {
                freeze[y * 100 + x] = 255;
            }
        }
        let (warped, _) = apply_liquify(
            &img,
            &[LiquifyOp::Push {
                points: vec![[40.0, 50.0], [54.0, 50.0]],
                radius: 26.0,
                strength: 0.9,
            }],
            Some(&freeze),
            None,
        );
        // Red dot shifted right toward x=50, while frozen green bar at x=80 stayed intact
        assert!(warped.pixel(48, 50)[0] > 180, "pushed red dot should advance rightward");
        assert_eq!(warped.pixel(80, 50), [30, 180, 90, 255], "frozen region must not move");

        // 2. Tone Curves + 8-band HSL selective color grading
        let lut = build_curve_lut(&[[0.0, 16.0], [128.0, 148.0], [255.0, 250.0]]);
        assert_eq!(lut[0], 16);
        assert_eq!(lut[128], 148);
        assert_eq!(lut[255], 250);
        assert!(lut.windows(2).all(|w| w[0] <= w[1]), "curve LUT must stay monotonic");

        let mut color_img = RgbaImageBuf::new(64, 64);
        for y in 0..64u32 {
            for x in 0..64u32 {
                let px = if x < 32 {
                    [235, 130, 45, 255] // Orange
                } else {
                    [45, 110, 230, 255] // Blue
                };
                color_img.set_pixel(x, y, px);
            }
        }
        let hsl_only = ProColorGrade {
            curves: ToneCurves::default(),
            hsl: HslMixer {
                orange: HslBandAdjust {
                    hue: 0.0,
                    saturation: -0.9,
                    luminance: 0.25,
                },
                ..Default::default()
            },
        };
        let graded = apply_pro_color_grade(&color_img, &hsl_only, None);
        let orange_px = graded.pixel(16, 32);
        let blue_px = graded.pixel(48, 32);
        assert!(
            (orange_px[0] as i32 - orange_px[2] as i32).abs() < 40,
            "orange saturation should drop sharply, got {orange_px:?}"
        );
        assert!(
            blue_px[2] > 210 && blue_px[0] < 65,
            "blue pixels must remain untouched by orange band, got {blue_px:?}"
        );
        assert!(ProColorGrade::preset("teal_orange").is_some());

        // 3. Frequency Separation skin smoothing (evens low-freq blotch while keeping fine detail)
        let mut skin = RgbaImageBuf::new(80, 80);
        for y in 0..80u32 {
            for x in 0..80u32 {
                // Warm skin base with a dark shadow blotch + subtle 1px pore grain
                let blotch = if ((x as i32 - 40).pow(2) + (y as i32 - 40).pow(2)) < 144 {
                    -24i32
                } else {
                    0
                };
                let pore = if (x + y) % 2 == 0 { 3i32 } else { -3 };
                let r = (218 + blotch + pore).clamp(0, 255) as u8;
                let g = (172 + blotch + pore).clamp(0, 255) as u8;
                let b = (146 + blotch + pore).clamp(0, 255) as u8;
                skin.set_pixel(x, y, [r, g, b, 255]);
            }
        }
        let smoothed = apply_frequency_separation(
            &skin,
            &FrequencySeparationParams {
                radius: 10,
                smooth_strength: 0.85,
                texture_preserve: 0.9,
                blemish_soften: 0.3,
                auto_skin_mask: true,
            },
            None,
        );
        // Blotch center becomes noticeably brighter/evener compared to original dark blotch
        assert!(
            smoothed.pixel(40, 40)[0] > skin.pixel(40, 40)[0] + 4,
            "frequency separation should even out dark skin blotch"
        );

        // 4. Perspective Warp: keystone auto-crop produces full opaque frame + quad homography works
        let (upright, _) = apply_perspective_warp(
            &color_img,
            &PerspectiveParams::Keystone {
                vertical: 0.18,
                horizontal: -0.08,
                rotate_deg: 2.5,
                auto_crop: true,
            },
            None,
        )
        .unwrap();
        assert_eq!(upright.pixel(0, 0)[3], 255, "auto_crop must leave zero transparent corner");
        assert_eq!(upright.pixel(63, 63)[3], 255, "auto_crop must leave zero transparent corner");

        let (quad_warped, _) = apply_perspective_warp(
            &color_img,
            &PerspectiveParams::Quad {
                src_quad: None,
                dst_quad: [[6.0, 4.0], [58.0, 8.0], [62.0, 60.0], [2.0, 56.0]],
                output_size: Some([64, 64]),
                transparent_outside: true,
            },
            None,
        )
        .unwrap();
        assert_eq!(quad_warped.pixel(0, 0)[3], 0, "outside quad should be transparent");
        assert_eq!(quad_warped.pixel(32, 32)[3], 255, "inside quad should be opaque");
    }

    #[test]
    fn layer_crop_clipping_mask_flip_group_scale_and_distribute_work() {
        let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
        let r1 = DesignNode::new(
            "底层圆角卡",
            NodeKind::Rect {
                x: 40.0,
                y: 40.0,
                width: 120.0,
                height: 120.0,
                radius: 24.0,
                fill: Paint::solid(Rgba8::rgb(29, 158, 117)),
                stroke: None,
            },
        );
        let mut r2 = DesignNode::new(
            "上层色块",
            NodeKind::Rect {
                x: 20.0,
                y: 20.0,
                width: 200.0,
                height: 200.0,
                radius: 0.0,
                fill: Paint::solid(Rgba8::rgb(239, 68, 68)),
                stroke: None,
            },
        );
        r2.clip_to_below = true;
        assert!(r2.crop_to_rect(50.0, 50.0, 80.0, 80.0));
        assert_eq!(r2.clip_rect, Some([50.0, 50.0, 80.0, 80.0]));

        let r3 = DesignNode::new(
            "第三块",
            NodeKind::Rect {
                x: 340.0,
                y: 40.0,
                width: 80.0,
                height: 80.0,
                radius: 8.0,
                fill: Paint::solid(Rgba8::rgb(59, 130, 246)),
                stroke: None,
            },
        );
        let id1 = r1.id.clone();
        let id2 = r2.id.clone();
        let id3 = r3.id.clone();
        doc.layers.push(r1);
        doc.layers.push(r2);
        doc.layers.push(r3);

        // Clipping mask & clip_rect render + SVG export cleanly
        assert_eq!(doc.clip_base_index(1), Some(0));
        let svg = export_svg(&doc);
        assert!(svg.contains("<clipPath id=\"clip_1\">"));
        assert!(svg.contains("clip-path=\"url(#clip_1)\""));
        let pm = render_document_pixmap(&doc, 1.0).unwrap();
        // Pixel (25, 25) is inside r2's raw rect, but OUTSIDE r1's clipping mask -> stays white artboard!
        let px = pm.pixel(25, 25).unwrap();
        assert_eq!((px.red(), px.green(), px.blue()), (255, 255, 255));

        // Multi-layer group scaling from snapshot
        let ids = vec![id1.clone(), id3.clone()];
        let orig_u = doc.union_bounds(&ids).unwrap();
        let snaps: Vec<(String, [f32; 4])> = ids
            .iter()
            .map(|id| (id.clone(), doc.find_node(id).unwrap().bounds()))
            .collect();
        let new_u = [orig_u[0], orig_u[1], orig_u[2] * 0.5, orig_u[3] * 0.5];
        doc.scale_group_from_snapshot(orig_u, new_u, &snaps);
        assert!((doc.find_node(&id1).unwrap().bounds()[2] - 60.0).abs() < 0.5);
        assert!((doc.find_node(&id3).unwrap().bounds()[2] - 40.0).abs() < 0.5);

        // Flip horizontal around center
        let mut p_node = DesignNode::new(
            "三角",
            NodeKind::Path {
                points: vec![
                    BezierPoint::corner(10.0, 10.0),
                    BezierPoint::corner(50.0, 10.0),
                    BezierPoint::corner(10.0, 50.0),
                ],
                closed: true,
                fill: Paint::solid(Rgba8::BLACK),
                stroke: None,
            },
        );
        p_node.flip_horizontal(30.0);
        if let NodeKind::Path { points, .. } = &p_node.kind {
            assert!((points[0].anchor[0] - 50.0).abs() < 0.1);
            assert!((points[1].anchor[0] - 10.0).abs() < 0.1);
        }

        // Distribute 3 layers evenly
        let all_ids = vec![id1.clone(), id2.clone(), id3.clone()];
        assert!(doc.distribute_layers(&all_ids, true));
    }

    #[test]
    fn svg_text_roundtrip_never_duplicates_content() {
        let raw_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="640" height="420" viewBox="0 0 640 420">
  <rect width="640" height="420" fill="#ECFDF5" data-qa-bg="1"/>
  <text x="320" y="180" font-size="36" font-weight="700" text-anchor="middle" fill="#064E3B">QuickAgent</text>
  <text x="320" y="240" font-size="20" text-anchor="middle" fill="#047857"><tspan>+ </tspan><tspan>新聊天</tspan></text>
  <text x="580" y="380" font-size="14" text-anchor="end" fill="#065F46">QA / 01</text>
</svg>"##;

        let doc1 = import_svg(raw_svg).expect("first import");
        let texts1: Vec<&str> = doc1
            .layers
            .iter()
            .filter_map(|n| match &n.kind {
                NodeKind::Text { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts1, vec!["QuickAgent", "+ 新聊天", "QA / 01"]);

        // Export and re-import twice to guarantee zero exponential duplication.
        let svg2 = export_svg(&doc1);
        let doc2 = import_svg(&svg2).expect("second import");
        let svg3 = export_svg(&doc2);
        let doc3 = import_svg(&svg3).expect("third import");
        let texts3: Vec<&str> = doc3
            .layers
            .iter()
            .filter_map(|n| match &n.kind {
                NodeKind::Text { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts3, vec!["QuickAgent", "+ 新聊天", "QA / 01"]);
    }

    #[test]
    fn export_png_renders_visible_cjk_and_latin_text_pixels() {
        let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
        doc.artboard.width = 480.0;
        doc.artboard.height = 220.0;
        doc.artboard.background = Rgba8::WHITE;
        doc.layers.push(DesignNode::new(
            "英文标题",
            NodeKind::Text {
                x: 40.0,
                y: 28.0,
                width: 400.0,
                height: 54.0,
                content: "QuickAgent".to_owned(),
                font_size: 40.0,
                bold: true,
                color: Rgba8::rgb(6, 78, 59),
                align: TextAlign::Center,
            },
        ));
        doc.layers.push(DesignNode::new(
            "中文标签",
            NodeKind::Text {
                x: 40.0,
                y: 112.0,
                width: 400.0,
                height: 48.0,
                content: "+ 新聊天 · 矢量光栅化".to_owned(),
                font_size: 28.0,
                bold: false,
                color: Rgba8::rgb(17, 24, 39),
                align: TextAlign::Center,
            },
        ));

        let pm = render_document_pixmap(&doc, 1.0).expect("render pixmap");
        let count_ink = |y0: u32, y1: u32| -> usize {
            let mut n = 0usize;
            for y in y0..y1 {
                for x in 20..460 {
                    let px = pm.pixel(x, y).unwrap();
                    if px.red() < 200 || px.green() < 200 || px.blue() < 200 {
                        n += 1;
                    }
                }
            }
            n
        };

        let latin_ink = count_ink(20, 90);
        let cjk_ink = count_ink(105, 175);
        assert!(
            latin_ink > 200,
            "expected visible rasterized Latin glyph pixels, got {latin_ink}"
        );
        assert!(
            cjk_ink > 200,
            "expected visible rasterized CJK glyph pixels, got {cjk_ink}"
        );
    }

    #[test]
    fn de_casteljau_insert_remove_and_direct_segment_bend_are_exact() {
        let orig = vec![
            BezierPoint {
                anchor: [0.0, 100.0],
                handle_in: None,
                handle_out: Some([40.0, 20.0]),
            },
            BezierPoint {
                anchor: [200.0, 100.0],
                handle_in: Some([160.0, 180.0]),
                handle_out: None,
            },
        ];
        // 1. De Casteljau insert at t = 0.4 preserves the curve identically!
        let mut pts = orig.clone();
        let expected_mid = eval_cubic([0.0, 100.0], [40.0, 20.0], [160.0, 180.0], [200.0, 100.0], 0.4);
        let ins = insert_point_on_path(&mut pts, false, 0, 0.4).unwrap();
        assert_eq!(ins, 1);
        assert_eq!(pts.len(), 3);
        assert!((pts[1].anchor[0] - expected_mid[0]).abs() < 0.01);
        assert!((pts[1].anchor[1] - expected_mid[1]).abs() < 0.01);

        // Closest point query finds the newly inserted anchor on the curve.
        let (_, _, cp, dist) = closest_point_on_path(&pts, false, expected_mid).unwrap();
        assert!(dist < 0.05);
        assert!((cp[0] - expected_mid[0]).abs() < 0.05);

        // 2. Remove anchor cleanly back to 2 points, then refuse removing below 2.
        assert!(remove_point_from_path(&mut pts, 1));
        assert_eq!(pts.len(), 2);
        assert!(!remove_point_from_path(&mut pts, 0));

        // 3. Direct curve-segment bend on a straight line moves B(0.5) by exact delta!
        let mut line = vec![BezierPoint::corner(0.0, 100.0), BezierPoint::corner(200.0, 100.0)];
        bend_path_segment(&mut line, false, 0, 0.5, [0.0, -40.0]);
        let bent_mid = eval_cubic(
            line[0].anchor,
            line[0].handle_out.unwrap(),
            line[1].handle_in.unwrap(),
            line[1].anchor,
            0.5,
        );
        assert!((bent_mid[0] - 100.0).abs() < 0.05);
        assert!((bent_mid[1] - 60.0).abs() < 0.05);
    }

    #[test]
    fn smudge_blender_smears_charcoal_into_adjacent_region() {
        let mut bm = TiledBitmap::new();
        let charcoal = BrushPresetId::CharcoalPencil.default_settings();
        bm.stroke_path_with_brush(
            &[[30.0, 40.0], [30.0, 80.0]],
            &charcoal,
            Rgba8::rgb(28, 30, 34),
            false,
        );
        // Before smudging, pixel at (54, 60) is blank.
        let (_, _, _, _, _) = bm.flatten_tight().expect("charcoal painted");
        let smudge = BrushPresetId::SmudgeBlender.default_settings();
        bm.stroke_path_with_brush(
            &[[30.0, 60.0], [44.0, 60.0], [56.0, 60.0]],
            &smudge,
            Rgba8::rgb(255, 0, 0), // smudge ignores brush color and carries existing pigment!
            false,
        );
        let (bx, by, w, h, rgba) = bm.flatten_tight().expect("smudged bitmap");
        let px = (52.0 - bx).round() as usize;
        let py = (60.0 - by).round() as usize;
        assert!(px < w as usize && py < h as usize);
        let i = (py * w as usize + px) * 4;
        assert!(rgba[i + 3] > 20, "smudge should carry pigment to x=52, got alpha={}", rgba[i + 3]);
        assert!(rgba[i] < 100, "smudge should carry dark charcoal pigment, not red: {:?}", &rgba[i..i + 4]);
    }

    #[test]
    fn imported_krita_gbr_and_photoshop_abr_render_real_textured_strokes() {
        // 1. Synthetic GIMP v2 .gbr (16x16 circular stamp)
        let mut gbr = Vec::new();
        let header_size: u32 = 28;
        gbr.extend_from_slice(&header_size.to_be_bytes());
        gbr.extend_from_slice(&2u32.to_be_bytes()); // version 2
        gbr.extend_from_slice(&16u32.to_be_bytes());
        gbr.extend_from_slice(&16u32.to_be_bytes());
        gbr.extend_from_slice(&1u32.to_be_bytes()); // bpp=1
        gbr.extend_from_slice(b"GIMP");
        gbr.extend_from_slice(&15u32.to_be_bytes()); // spacing
        for y in 0..16 {
            for x in 0..16 {
                let d = ((x as f32 - 7.5).hypot(y as f32 - 7.5) / 7.5).min(1.0);
                gbr.push(((1.0 - d) * 255.0).round() as u8);
            }
        }
        let tip = parse_gbr(&gbr).expect("parse synthetic gbr");
        assert_eq!(tip.width, 16);
        assert_eq!(tip.height, 16);
        assert!(tip.sample_uv(0.5, 0.5) > 0.85);

        // 2. Synthetic Photoshop .abr v6.1 with uncompressed 12x12 stamp
        let mut abr = Vec::new();
        abr.extend_from_slice(&6u16.to_be_bytes());
        abr.extend_from_slice(&1u16.to_be_bytes());
        let mut sample = vec![0u8; 47];
        sample.extend_from_slice(&0i32.to_be_bytes()); // top
        sample.extend_from_slice(&0i32.to_be_bytes()); // left
        sample.extend_from_slice(&12i32.to_be_bytes()); // bottom
        sample.extend_from_slice(&12i32.to_be_bytes()); // right
        sample.extend_from_slice(&8u16.to_be_bytes()); // depth
        sample.push(0u8); // raw uncompressed
        sample.extend(vec![200u8; 12 * 12]);
        let mut samp_body = Vec::new();
        samp_body.extend_from_slice(&(sample.len() as u32).to_be_bytes());
        samp_body.extend_from_slice(&sample);
        while samp_body.len() % 4 != 0 {
            samp_body.push(0);
        }
        abr.extend_from_slice(b"8BIMsamp");
        abr.extend_from_slice(&(samp_body.len() as u32).to_be_bytes());
        abr.extend_from_slice(&samp_body);
        let ps_brushes = parse_photoshop_abr(&abr, "TestPS").expect("parse synthetic abr");
        assert_eq!(ps_brushes.len(), 1);
        assert_eq!(ps_brushes[0].source_kind, "photoshop");

        // 3. Paint with imported brush tip into TiledBitmap
        let mut bm = TiledBitmap::new();
        let settings = ps_brushes[0].settings;
        bm.stroke_path_with_imported(
            &[[20.0, 20.0], [90.0, 45.0]],
            &ps_brushes[0],
            &settings,
            Rgba8::rgb(30, 34, 40),
            false,
        );
        assert!(!bm.is_empty(), "imported stamp brush must paint non-empty tiles");

        // 4. If the real Krita Charcoal_KA.bundle is installed locally, verify all 25 presets load cleanly!
        if let Some(home) = std::env::var_os("HOME") {
            let bundle = std::path::PathBuf::from(&home)
                .join(".local/share/com.grow.agent/design-brushes/Charcoal_KA.bundle");
            if bundle.is_file() {
                let loaded = load_brush_file(&bundle).expect("parse real Krita Charcoal_KA.bundle");
                assert!(
                    loaded.len() >= 20,
                    "expected >= 20 Krita charcoal presets, got {}",
                    loaded.len()
                );
                assert!(
                    loaded.iter().any(|b| !b.tips.is_empty()),
                    "real Krita bundle brushes should carry decoded brush tips"
                );
                assert!(
                    loaded.iter().any(|b| b.paper_texture.is_some()),
                    "real Krita bundle brushes should carry decoded paper grain textures"
                );
                assert!(
                    loaded.iter().any(|b| b.is_smudge),
                    "real Krita bundle should include charcoal blend/smudge brushes"
                );
            }
            let waterc = std::path::PathBuf::from(home)
                .join(".local/share/com.grow.agent/design-brushes/WATERC_Watercolor.bundle");
            if waterc.is_file() {
                let loaded = load_brush_file(&waterc).expect("parse real Krita WATERC watercolor bundle");
                assert!(
                    loaded.len() >= 12,
                    "expected >= 12 Krita watercolor presets, got {}",
                    loaded.len()
                );
                assert!(
                    loaded.iter().any(|b| b.is_watercolor),
                    "WATERC presets should be tagged is_watercolor"
                );
                assert!(
                    loaded.iter().any(|b| b.paper_texture.is_some()),
                    "WATERC embedded Torchon paper texture should decode cleanly"
                );
                // Paint overlapping yellow + blue watercolor washes to verify wet-edge & glazing
                let mut wbm = TiledBitmap::new();
                let wc_brush = loaded.iter().find(|b| b.is_watercolor && !b.is_smudge).unwrap();
                let mut st = wc_brush.settings;
                st.radius = 24.0;
                st.opacity = 0.55;
                wbm.stroke_path_with_imported(&[[40.0, 60.0], [140.0, 60.0]], wc_brush, &st, Rgba8::rgb(245, 200, 40), false);
                wbm.stroke_path_with_imported(&[[90.0, 25.0], [90.0, 110.0]], wc_brush, &st, Rgba8::rgb(45, 130, 235), false);
                assert!(!wbm.is_empty());
            }
        }
    }

    #[test]
    fn svg_advanced_gradients_transforms_clip_path_and_paper_grain_render_natively() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="300" viewBox="0 0 200 150">
          <defs>
            <linearGradient id="sky" x1="0" y1="0" x2="1" y2="1">
              <stop offset="0%" stop-color="#123953"/>
              <stop offset="50%" stop-color="#207674"/>
              <stop offset="100%" stop-color="#111d3b"/>
            </linearGradient>
            <radialGradient id="blush">
              <stop offset="0%" stop-color="#ff535d" stop-opacity="0.95"/>
              <stop offset="60%" stop-color="#ff666d" stop-opacity="0.5"/>
              <stop offset="100%" stop-color="#e84672" stop-opacity="0"/>
            </radialGradient>
            <clipPath id="face-clip">
              <path d="M 40 20 C 140 20 160 130 100 135 C 40 130 40 20 40 20 Z"/>
            </clipPath>
          </defs>
          <path d="M0 0H200V150H0Z" fill="url(#sky)"/>
          <g transform="rotate(-6 100 75)">
            <g clip-path="url(#face-clip)">
              <ellipse cx="100" cy="80" rx="45" ry="30" transform="rotate(-15 100 80)" fill="url(#blush)"/>
              <path d="M 60 60 L 85 60 M 115 60 L 140 60" fill="none" stroke="#261934" stroke-width="2"/>
            </g>
          </g>
        </svg>"##;

        let mut doc = import_svg(svg).expect("import advanced SVG");
        assert_eq!(doc.artboard.width, 400.0);
        assert_eq!(doc.artboard.height, 300.0);
        // 1 sky + 1 rotated blush ellipse (as Bezier path) + 2 disconnected subpaths = 4 layers
        assert_eq!(doc.layers.len(), 4);
        assert!(doc.layers.iter().any(|l| matches!(
            &l.kind,
            NodeKind::Path { fill: Paint::MultiLinearGradient { stops, .. }, .. } if stops.len() == 3
        )));
        assert!(doc.layers.iter().any(|l| matches!(
            &l.kind,
            NodeKind::Path { fill: Paint::RadialGradient { stops, .. }, .. } if stops.len() == 3
        ) && l.clip_path.is_some()));

        // Round-trip SVG export preserves radialGradient, multi-stop linearGradient, and clipPath
        let exported = export_svg(&doc);
        assert!(exported.contains("<radialGradient"));
        assert!(exported.contains("<clipPath"));

        // Pure-Rust PNG render with and without 3-scale paper grain
        let clean_png = export_png(&doc, 1.0).expect("render clean PNG");
        doc.paper_grain = 0.75;
        let grain_png = export_png(&doc, 1.0).expect("render grained PNG");
        assert!(clean_png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(grain_png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_ne!(clean_png, grain_png);
    }

    #[test]
    fn painterly_brushes_and_color_dodge_soft_light_blend_modes_work() {
        // 1. Verify all 3 new impasto/rake/foliage brushes parse and render distinct strokes
        for (name, expected) in [
            ("flat_painter", BrushPresetId::FlatPainter),
            ("bristle_rake", BrushPresetId::BristleRake),
            ("foliage_scatter", BrushPresetId::FoliageScatter),
        ] {
            assert_eq!(BrushPresetId::from_name(name), Some(expected));
            let mut bm = TiledBitmap::new();
            let settings = expected.default_settings();
            bm.stroke_path_with_brush(
                &[[30.0, 50.0], [110.0, 62.0], [170.0, 55.0]],
                &settings,
                Rgba8::rgb(0xFF, 0x8A, 0x3D),
                false,
            );
            assert!(!bm.is_empty(), "preset {name} produced empty bitmap");
        }

        // 2. Verify ColorDodge & SoftLight compositing brighten warm sunlight over skin base
        let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
        doc.artboard.width = 200.0;
        doc.artboard.height = 200.0;
        doc.artboard.background = Rgba8::rgb(0xB8, 0x6F, 0x72); // muted cool-shaded skin

        let mut dodge_bm = TiledBitmap::new();
        let foliage = BrushPresetId::FoliageScatter.default_settings();
        dodge_bm.stroke_path_with_brush(
            &[[100.0, 100.0]],
            &foliage,
            Rgba8::rgb(0xE0, 0x68, 0x32),
            false,
        );
        let mut dodge_node = DesignNode::new("斑驳阳光", NodeKind::Raster { bitmap: dodge_bm });
        dodge_node.blend_mode = BlendMode::ColorDodge;
        doc.layers.push(dodge_node);

        let mut soft_node = DesignNode::new(
            "柔光反光",
            NodeKind::Rect {
                x: 20.0,
                y: 20.0,
                width: 40.0,
                height: 40.0,
                radius: 8.0,
                fill: Paint::solid(Rgba8::rgb(0xFF, 0xE6, 0xB8)),
                stroke: None,
            },
        );
        soft_node.blend_mode = BlendMode::SoftLight;
        doc.layers.push(soft_node);

        let pm = render_document_pixmap(&doc, 1.0).expect("render ColorDodge + SoftLight");
        let center_px = pm.pixel(100, 100).unwrap();
        assert!(
            center_px.red() > 0xD0,
            "ColorDodge sunlight over shaded skin should glow brightly, got r={}",
            center_px.red()
        );
        let svg = export_svg(&doc);
        assert!(svg.contains("mix-blend-mode:color-dodge"));
        assert!(svg.contains("mix-blend-mode:soft-light"));
    }

    #[test]
    fn impasto_wet_mix_color_jitter_raster_clip_mask_and_layer_filters_work() {
        // 1. Wet Oklab paint mixing drags underlying indigo into warm peach impasto stroke
        let mut bm = TiledBitmap::new();
        let base_paint = RegionPaintParams {
            shape: RegionShape::Rect {
                x: 10.0,
                y: 10.0,
                width: 90.0,
                height: 120.0,
                radius: 0.0,
            },
            shading: RegionShading::Flat {
                color: Rgba8::rgb(0x28, 0x30, 0x6E),
                opacity: 1.0,
            },
            style: RegionStyle::ImpastoBlock {
                angle_deg: -25.0,
                bristle_scale: 10.0,
                hue_jitter: 6.0,
                dry_edge: 0.45,
                grain: 0.35,
            },
            feather_px: 6.0,
            fade: None,
            alpha_lock: false,
            seed: 42,
        };
        let rep = paint_region(&mut bm, 200.0, 200.0, &base_paint, None);
        assert!(rep.pixels_touched > 4000, "ImpastoBlock should paint block pixels");

        // Paint an ImpastoMix stroke starting inside indigo block and sweeping onto empty right side
        let impasto = BrushPresetId::ImpastoMix.default_settings();
        bm.stroke_path_with_brush(
            &[[40.0, 70.0], [95.0, 70.0], [160.0, 70.0]],
            &impasto,
            Rgba8::rgb(0xF6, 0xC4, 0xA8),
            false,
        );
        // Verify palette knife also renders cleanly with dry edge breakup
        let knife = BrushPresetId::PaletteKnife.default_settings();
        bm.stroke_path_with_brush(
            &[[40.0, 120.0], [150.0, 105.0]],
            &knife,
            Rgba8::rgb(0xFF, 0xD2, 0x5C),
            false,
        );

        let (_, _, _, _, flat) = bm.flatten_tight().expect("flatten impasto");
        let unique_colors: std::collections::HashSet<(u8, u8, u8)> = flat
            .chunks_exact(4)
            .filter(|px| px[3] > 200)
            .map(|px| (px[0], px[1], px[2]))
            .collect();
        assert!(
            unique_colors.len() > 25,
            "ImpastoBlock + Oklab wet mix + Color Dynamics must yield rich chromatic variation, got {} colors",
            unique_colors.len()
        );

        // 2. True Raster Alpha Clipping Mask + LinearDodge + Gaussian Blur + Bloom + Chromatic Aberration
        let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
        doc.artboard.width = 200.0;
        doc.artboard.height = 200.0;
        doc.artboard.background = Rgba8::rgb(0x18, 0x1A, 0x2E);

        // Base raster circle at (100, 100) radius 50 (bounding box covers corners like (55, 55) which are OUTSIDE the circle!)
        let mut base_bm = TiledBitmap::new();
        paint_region(
            &mut base_bm,
            200.0,
            200.0,
            &RegionPaintParams {
                shape: RegionShape::Ellipse {
                    cx: 100.0,
                    cy: 100.0,
                    rx: 50.0,
                    ry: 50.0,
                    rotation_deg: 0.0,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::rgb(0x88, 0x58, 0x60),
                    opacity: 1.0,
                },
                style: RegionStyle::CharcoalTone { grain: 0.0 },
                feather_px: 0.0,
                fade: None,
                alpha_lock: false,
                seed: 1,
            },
            None,
        );
        doc.layers.push(DesignNode::new(
            "基底位图圆",
            NodeKind::Raster { bitmap: base_bm },
        ));

        // Clipped sunlight raster layer covering the ENTIRE 200x200 canvas — must ONLY appear inside the base circle!
        let mut glow_bm = TiledBitmap::new();
        paint_region(
            &mut glow_bm,
            200.0,
            200.0,
            &RegionPaintParams {
                shape: RegionShape::Rect {
                    x: 20.0,
                    y: 20.0,
                    width: 160.0,
                    height: 160.0,
                    radius: 0.0,
                },
                shading: RegionShading::Flat {
                    color: Rgba8::rgb(0xFF, 0xB8, 0x70),
                    opacity: 0.85,
                },
                style: RegionStyle::CharcoalTone { grain: 0.0 },
                feather_px: 0.0,
                fade: None,
                alpha_lock: false,
                seed: 2,
            },
            None,
        );
        let mut glow_node = DesignNode::new("剪切光斑层", NodeKind::Raster { bitmap: glow_bm });
        glow_node.clip_to_below = true;
        glow_node.blend_mode = BlendMode::LinearDodge;
        glow_node.filters = LayerFilters {
            blur_px: 4.0,
            bloom_strength: 0.55,
            bloom_radius: 10.0,
            chromatic_aberration_px: 1.5,
            ..LayerFilters::default()
        };
        doc.layers.push(glow_node);

        let pm = render_document_pixmap(&doc, 1.0).expect("render raster clip mask + filters");
        let inside = pm.pixel(100, 100).unwrap();
        let corner_inside_bbox_outside_circle = pm.pixel(54, 54).unwrap();
        assert!(
            inside.red() > 0xE0,
            "LinearDodge clipped glow inside base raster circle should shine brightly, got r={}",
            inside.red()
        );
        assert!(
            corner_inside_bbox_outside_circle.red() < 0x28
                && corner_inside_bbox_outside_circle.blue() < 0x40,
            "Pixels inside bounding box but OUTSIDE base raster alpha circle must remain clipped (background #181A2E), got rgba=({},{},{},{})",
            corner_inside_bbox_outside_circle.red(),
            corner_inside_bbox_outside_circle.green(),
            corner_inside_bbox_outside_circle.blue(),
            corner_inside_bbox_outside_circle.alpha()
        );
    }

    #[test]
    fn layer_mask_magic_wand_gradient_map_and_poster_typography_work() {
        // 1. Non-destructive Layer Mask hides painted brush area while leaving rest visible
        let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
        doc.artboard.width = 200.0;
        doc.artboard.height = 200.0;
        doc.artboard.background = Rgba8::rgb(0x10, 0x18, 0x28);

        let mut rect = DesignNode::new(
            "海报主色块",
            NodeKind::Rect {
                x: 20.0,
                y: 20.0,
                width: 160.0,
                height: 160.0,
                radius: 12.0,
                fill: Paint::solid(Rgba8::rgb(0xF5, 0x9E, 0x0B)),
                stroke: None,
            },
        );
        let mut lmask = LayerMask::reveal_all();
        lmask.bitmap.stroke_segment(
            [100.0, 100.0],
            [100.0, 100.0],
            22.0,
            0.9,
            Rgba8::BLACK,
            false,
        );
        rect.layer_mask = Some(lmask);
        doc.layers.push(rect);

        let pm = render_document_pixmap(&doc, 1.0).expect("render with layer mask");
        let hidden_center = pm.pixel(100, 100).unwrap();
        let revealed_corner = pm.pixel(40, 40).unwrap();
        assert!(
            hidden_center.red() < 0x25,
            "Layer mask painted center should reveal dark background, got r={}",
            hidden_center.red()
        );
        assert!(
            revealed_corner.red() > 0xD0,
            "Unpainted layer mask region should remain amber, got r={}",
            revealed_corner.red()
        );

        // 2. Magic Wand selects dark background around the amber card, feathers, inverts, and converts to LayerMask
        let mut sel = SelectionMask::magic_wand_from_pixmap(&pm, 5, 5, 16, true);
        assert!(sel.selected_pixel_count() > 5000);
        assert_eq!(sel.alpha[40 * 200 + 40], 0, "Magic Wand should not spill into amber card");
        sel.feather(3.0);
        sel.invert();
        let mut fill_bm = TiledBitmap::new();
        sel.fill_on_bitmap(&mut fill_bm, Rgba8::rgb(0x10, 0xB9, 0x81), 0.9);
        assert!(!fill_bm.is_empty());
        let converted_mask = sel.to_layer_mask();
        assert_eq!(converted_mask.visibility_at(40.0, 40.0), 255);

        // 3. Commercial Poster Typography (vertical + outline + glow) & Global Gradient Map
        let mut title = DesignNode::new(
            "商业海报竖排主标题",
            NodeKind::Text {
                x: 110.0,
                y: 24.0,
                width: 72.0,
                height: 150.0,
                content: "商业海报".into(),
                font_size: 28.0,
                bold: true,
                color: Rgba8::WHITE,
                align: TextAlign::Center,
            },
        );
        title.text_style = PosterTextStyle {
            font_style: PosterFontStyle::Display,
            letter_spacing: 4.0,
            line_height: 1.25,
            vertical: true,
            stroke_color: Some(Rgba8::rgb(0x0F, 0x17, 0x2A)),
            stroke_width: 2.5,
            glow_color: Some(Rgba8::rgb(0x38, 0xBD, 0xF8)),
            glow_radius: 6.0,
        };
        doc.layers.push(title);
        doc.post_grade.gradient_map = GradientMapPreset::TealOrange;
        doc.post_grade.gradient_map_strength = 0.65;
        doc.post_grade.contrast = 0.12;

        let graded = render_document_pixmap(&doc, 1.0).expect("render poster typography + gradient map");
        let graded_corner = graded.pixel(40, 40).unwrap();
        assert_ne!(
            (graded_corner.red(), graded_corner.green(), graded_corner.blue()),
            (revealed_corner.red(), revealed_corner.green(), revealed_corner.blue()),
            "Global TealOrange Gradient Map should shift poster color grading"
        );
    }

    #[test]
    fn tiled_bitmap_copy_on_write_shares_untouched_tiles_and_deduplicates_on_reload() {
        let mut bm = TiledBitmap::new();
        bm.stroke_segment([20.0, 20.0], [24.0, 24.0], 6.0, 1.0, Rgba8::rgb(20, 40, 80), false);
        bm.stroke_segment([200.0, 200.0], [204.0, 204.0], 6.0, 1.0, Rgba8::rgb(80, 40, 20), false);
        assert_eq!(bm.tiles.len(), 2);

        let snap = bm.clone();
        assert!(std::sync::Arc::ptr_eq(&bm.tiles[&(0, 0)], &snap.tiles[&(0, 0)]));
        assert!(std::sync::Arc::ptr_eq(&bm.tiles[&(3, 3)], &snap.tiles[&(3, 3)]));

        // Mutating tile (0, 0) forks ONLY (0, 0); tile (3, 3) stays zero-copy shared.
        bm.stroke_segment([22.0, 22.0], [26.0, 26.0], 6.0, 1.0, Rgba8::rgb(200, 10, 10), false);
        assert!(!std::sync::Arc::ptr_eq(&bm.tiles[&(0, 0)], &snap.tiles[&(0, 0)]));
        assert!(std::sync::Arc::ptr_eq(&bm.tiles[&(3, 3)], &snap.tiles[&(3, 3)]));

        // Round-tripping through `.qdesign` JSON and deduplicating re-shares identical tiles.
        let mut doc = DesignDocument::blank(ArtboardPreset::Icon512);
        doc.layers.push(DesignNode::with_id(
            "layer-a",
            "底稿",
            NodeKind::Raster { bitmap: bm },
        ));
        let json = save_qdesign(&doc).expect("save qdesign");
        let mut reloaded = load_qdesign(&json).expect("load qdesign");
        reloaded.share_identical_tiles_from(&doc);
        let NodeKind::Raster { bitmap: a } = &doc.layers[0].kind else { unreachable!() };
        let NodeKind::Raster { bitmap: b } = &reloaded.layers[0].kind else { unreachable!() };
        assert!(std::sync::Arc::ptr_eq(&a.tiles[&(0, 0)], &b.tiles[&(0, 0)]));
        assert!(std::sync::Arc::ptr_eq(&a.tiles[&(3, 3)], &b.tiles[&(3, 3)]));
    }
}
