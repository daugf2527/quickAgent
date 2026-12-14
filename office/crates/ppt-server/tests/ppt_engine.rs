use rust_pptx::{
    AlignOnSlide, PptAlign, PptDeck, PptLayout, PptShape, PptTheme, PptVAlign, PptVisual, ZOrderOp,
    normalize_new_ppt_relpath, ops, tool_rpc,
};
use serde_json::json;
use std::fs::File;
use std::io::Read;
use zip::ZipArchive;

/// Minimal valid 1x1 PNG bytes for embedded image round-trip tests.
const TINY_PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D',
    b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
    0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, b'I', b'D', b'A', b'T', 0x08, 0xd7, 0x63, 0xf8,
    0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
    0x00, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn ppt_no_edit_preserves_original_parts() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.pptx");
    let b = dir.path().join("b.pptx");
    PptDeck::demo().export(&a, false).unwrap();
    let d = PptDeck::open(&a).unwrap();
    d.export(&b, false).unwrap();
    let mut before = ZipArchive::new(File::open(a).unwrap()).unwrap();
    let mut after = ZipArchive::new(File::open(b).unwrap()).unwrap();
    assert_eq!(before.len(), after.len());
    for i in 0..before.len() {
        let mut f = before.by_index(i).unwrap();
        let name = f.name().to_owned();
        let mut x = vec![];
        let mut y = vec![];
        f.read_to_end(&mut x).unwrap();
        after.by_name(&name).unwrap().read_to_end(&mut y).unwrap();
        assert_eq!(x, y, "{name}");
    }
}

#[test]
fn ppt_rich_shapes_table_image_theme_footer_and_exports_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("rich.pptx");
    let mut deck = PptDeck::new();
    deck.slides.push(rust_pptx::PptSlide::from_layout(PptLayout::TwoColumn, 2));
    deck.slides.push(rust_pptx::PptSlide::from_layout(PptLayout::ThreeCards, 3));

    // Add rich shapes to slide 1
    let mut arrow = PptShape::arrow_badge();
    arrow.italic = true;
    arrow.underline = true;
    arrow.stroke = Some(0x172f47);
    arrow.stroke_width_pt = 1.5;
    deck.slides[0].shapes.push(arrow);
    deck.slides[0].shapes.push(PptShape::table_block(3, 3));
    deck.slides[0].shapes.push(PptShape::image_block(
        "diagram.png",
        TINY_PNG.to_vec(),
        "png",
        [0.55, 0.35, 0.32, 0.35],
    ));

    ops::apply_theme(&mut deck, PptTheme::BusinessBlue, None);
    ops::apply_footer_and_numbers(&mut deck, "CONFIDENTIAL · 2026", true);

    deck.export(&out, false).unwrap();
    let reopened = PptDeck::open(&out).unwrap();
    assert_eq!(reopened.slides.len(), 3);
    assert!(reopened.show_slide_numbers);
    assert_eq!(reopened.footer_text, "CONFIDENTIAL · 2026");

    let s0 = &reopened.slides[0];
    let arrow_read = s0
        .shapes
        .iter()
        .find(|s| matches!(s.visual, PptVisual::Arrow))
        .expect("arrow persisted");
    assert!(arrow_read.italic);
    assert!(arrow_read.underline);
    assert_eq!(arrow_read.valign, PptVAlign::Middle);
    assert_eq!(arrow_read.stroke, Some(0x172f47));

    let tbl_read = s0
        .shapes
        .iter()
        .find(|s| matches!(s.visual, PptVisual::Table { .. }))
        .expect("table persisted");
    if let PptVisual::Table { rows, .. } = &tbl_read.visual {
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0][0], "列 1");
    }

    let img_read = s0
        .shapes
        .iter()
        .find(|s| matches!(s.visual, PptVisual::Image { .. }))
        .expect("image persisted");
    if let PptVisual::Image { bytes, ext } = &img_read.visual {
        assert_eq!(bytes.as_ref(), TINY_PNG);
        assert_eq!(ext, "png");
    }

    let md = ops::export_markdown(&reopened, "rich.pptx");
    assert!(md.contains("| 列 1 | 列 2 | 列 3 |"));
    let html = ops::export_html(&reopened, "rich.pptx");
    assert!(html.contains("<table class=\"qa-tbl\">"));
}

#[test]
fn ppt_rpc_tools_end_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().to_string_lossy().to_string();
    std::fs::write(dir.path().join("logo.png"), TINY_PNG).unwrap();

    // 1. create_pptx
    let c = tool_rpc::call(
        "ppt__create_pptx",
        &ws,
        json!({ "path": "decks/roadmap.pptx", "template": "quarterly_review" }),
    )
    .unwrap();
    assert_eq!(c["slide_count"], 4);

    // 2. add_slide with two_column layout
    let add = tool_rpc::call(
        "ppt__add_slide",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "layout": "two_column",
            "title": "架构对比分析",
            "notes": "重点讲解性能收益"
        }),
    )
    .unwrap();
    assert_eq!(add["slide"], 5);

    // 3. add_shape + update_shape (align + z-order)
    let sh = tool_rpc::call(
        "ppt__add_shape",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "slide": 5,
            "kind": "arrow",
            "text": "推进上线",
            "italic": true
        }),
    )
    .unwrap();
    let sh_idx = sh["shape_index"].as_u64().unwrap() as usize;
    tool_rpc::call(
        "ppt__update_shape",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "slide": 5,
            "shape_index": sh_idx,
            "align_on_slide": "center_h",
            "z_order": "front"
        }),
    )
    .unwrap();

    // 4. insert_image
    let img = tool_rpc::call(
        "ppt__insert_image",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "slide": 5,
            "image_path": "logo.png"
        }),
    )
    .unwrap();
    assert_eq!(img["image"], "logo.png");

    // 5. manage_table (insert + set_cell + add_row)
    let tbl = tool_rpc::call(
        "ppt__manage_table",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "slide": 5,
            "action": "insert",
            "rows": [["模块", "状态"], ["Word", "完成"], ["Excel", "完成"]]
        }),
    )
    .unwrap();
    let tbl_idx = tbl["shape_index"].as_u64().unwrap() as usize;
    tool_rpc::call(
        "ppt__manage_table",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "slide": 5,
            "action": "add_row",
            "shape_index": tbl_idx,
            "values": ["PPT", "升级中"]
        }),
    )
    .unwrap();

    // 6. search_replace (dry_run then apply)
    let dry = tool_rpc::call(
        "ppt__search_replace",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "query": "升级中",
            "replacement": "已完成",
            "dry_run": true
        }),
    )
    .unwrap();
    assert_eq!(dry["matches"], 1);
    assert_eq!(dry["modified"], false);

    let rep = tool_rpc::call(
        "ppt__search_replace",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "query": "升级中",
            "replacement": "已完成"
        }),
    )
    .unwrap();
    assert_eq!(rep["modified"], true);

    // 7. apply_theme + focus_view + read_slide
    let th = tool_rpc::call(
        "ppt__apply_theme",
        &ws,
        json!({ "path": "decks/roadmap.pptx", "theme": "midnight_tech" }),
    )
    .unwrap();
    assert_eq!(th["slides_updated"], 5);

    let fv = tool_rpc::call(
        "ppt__focus_view",
        &ws,
        json!({
            "path": "decks/roadmap.pptx",
            "slide": 5,
            "shape_index": tbl_idx,
            "view_mode": "stage",
            "show_notes": true
        }),
    )
    .unwrap();
    assert_eq!(fv["ok"], true);

    let read = tool_rpc::call(
        "ppt__read_slide",
        &ws,
        json!({ "path": "decks/roadmap.pptx", "slide": 5 }),
    )
    .unwrap();
    let shapes = read["slides"][0]["shapes"].as_array().unwrap();
    assert!(shapes.iter().any(|s| s["kind"] == "table" && s["rows"][3][1] == "已完成"));
    assert!(shapes.iter().any(|s| s["kind"] == "image"));
}

#[test]
fn ppt_helpers_align_zorder_and_paths() {
    let mut slide = rust_pptx::PptSlide::titled_blank(1);
    let mut sh = PptShape::text_box();
    sh.align = PptAlign::Left;
    ops::align_shape_on_slide(&mut sh, AlignOnSlide::CenterH);
    assert!((sh.xywh[0] - 0.22).abs() < 0.001);
    let new_idx = ops::reorder_shape(&mut slide, 0, ZOrderOp::BringToFront).unwrap();
    assert_eq!(new_idx, slide.shapes.len() - 1);

    assert_eq!(
        normalize_new_ppt_relpath(r"decks\Q3-Plan").unwrap(),
        "decks/Q3-Plan.pptx"
    );
    assert!(normalize_new_ppt_relpath("../escape.pptx").is_err());
    assert!(normalize_new_ppt_relpath(r"C:\abs\deck.pptx").is_err());
}

#[test]
fn ppt_compose_svg_create_replace_and_append_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().to_string_lossy().to_string();

    let cover_svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1280 720">
  <rect width="1280" height="720" fill="#0F172A" />
  <rect x="80" y="180" width="120" height="8" rx="4" fill="#10B981" />
  <text x="80" y="270" font-size="52" font-weight="bold" fill="#F8FAFC">2026 年度架构汇报</text>
  <text x="80" y="330" font-size="22" fill="#94A3B8">SVG 设计语言 → 原生可编辑 PPTX</text>
  <circle cx="1040" cy="360" r="110" fill="#1E293B" stroke="#10B981" stroke-width="3" />
  <path d="M1000 360 L1040 310 L1080 360 L1040 410 Z" fill="#10B981" />
</svg>"##;

    let body_svg = r##"
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1280 720">
  <rect width="1280" height="720" fill="#F8FAFC" />
  <text x="64" y="80" font-size="32" font-weight="bold" fill="#0F172A">核心指标</text>
  <rect x="64" y="140" width="540" height="460" rx="16" fill="#FFFFFF" stroke="#E2E8F0" stroke-width="1.5" />
  <text x="96" y="210" font-size="24" font-weight="bold" fill="#087164">99.95% 可用性</text>
</svg>"##;

    // 1. Create a 2-slide deck from inline SVGs
    let created = tool_rpc::call(
        "ppt__compose_svg",
        &ws,
        json!({
            "path": "decks/svg-brief.pptx",
            "mode": "create",
            "slides": [
                { "svg": cover_svg, "notes": "开场封面备注" },
                { "svg": body_svg }
            ]
        }),
    )
    .unwrap();
    assert_eq!(created["slide_count"], 2);
    assert_eq!(created["slides_composed"], 2);
    assert!(created["editable_text_shapes"].as_u64().unwrap() >= 4);
    assert!(created["rasterized_vectors"].as_u64().unwrap() >= 1);

    // 2. Re-open the written PPTX and verify native editable shapes & background survived round-trip
    let reopened = PptDeck::open(&dir.path().join("decks/svg-brief.pptx")).unwrap();
    assert_eq!(reopened.slides.len(), 2);
    assert_eq!(reopened.slides[0].background, 0x0F172A);
    assert_eq!(reopened.slides[0].notes, "开场封面备注");
    assert!(reopened.slides[0].shapes.iter().any(|s| s.text == "2026 年度架构汇报" && s.text_box));
    assert!(reopened.slides[0].shapes.iter().any(|s| matches!(s.visual, PptVisual::Image { .. })));

    // 3. Replace slide 2 from an .svg file on disk
    std::fs::create_dir_all(dir.path().join("svgs")).unwrap();
    let v2_svg = body_svg.replace("99.95% 可用性", "99.99% 极速交付");
    std::fs::write(dir.path().join("svgs/slide2.svg"), &v2_svg).unwrap();
    let replaced = tool_rpc::call(
        "ppt__compose_svg",
        &ws,
        json!({
            "path": "decks/svg-brief.pptx",
            "mode": "replace",
            "slide": 2,
            "svg_path": "svgs/slide2.svg",
            "notes": "第2页更新后备注"
        }),
    )
    .unwrap();
    assert_eq!(replaced["slide"], 2);
    assert_eq!(replaced["slide_count"], 2);

    let read2 = tool_rpc::call(
        "ppt__read_slide",
        &ws,
        json!({ "path": "decks/svg-brief.pptx", "slide": 2 }),
    )
    .unwrap();
    assert_eq!(read2["slides"][0]["notes"], "第2页更新后备注");
    assert!(
        read2["slides"][0]["shapes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["text"] == "99.99% 极速交付")
    );
}
