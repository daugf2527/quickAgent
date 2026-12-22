use rust_docx::{
    ast::{Align, Block, Cell, Document, Media, Row, Run},
    ooxml::{export, package, parse},
};
use serde_json::json;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn para(id: &str, text: &str) -> Block {
    Block::Paragraph {
        id: id.into(),
        align: Align::Left,
        runs: vec![Run {
            text: text.into(),
            ..Run::default()
        }],
    }
}
fn sample() -> Document {
    let mut doc = Document {
        title: "项目计划 & 节点".into(),
        ..Document::default()
    };
    for level in 1..=3 {
        doc.blocks.push(Block::Heading {
            id: format!("h{level}"),
            level,
            align: Align::Center,
            runs: vec![Run {
                text: format!("标题 {level}"),
                ..Run::default()
            }],
        });
    }
    doc.blocks.push(Block::Paragraph {
        id: "p".into(),
        align: Align::Justify,
        runs: vec![Run {
            text: "粗体 & 样式\t换行\n继续".into(),
            bold: Some(true),
            italic: Some(true),
            underline: Some(true),
            strike: Some(false),
            color: Some("#12aBcD".into()),
            highlight: None,
            font_size_pt: Some(13.5),
            font_family: Some("Noto Serif CJK SC".into()),
        }],
    });
    for (i, ordered) in [false, true].into_iter().enumerate() {
        doc.blocks.push(Block::ListItem {
            id: format!("l{i}"),
            ordered,
            level: i as u8,
            runs: vec![Run {
                text: "清单".into(),
                ..Run::default()
            }],
        });
    }
    doc.blocks.push(Block::Table {
        id: "tbl".into(),
        rows: (0..2)
            .map(|r| Row {
                id: format!("row{r}"),
                cells: (0..3)
                    .map(|c| Cell {
                        id: format!("cell{r}{c}"),
                        blocks: vec![para(&format!("p{r}{c}"), "单元格")],
                        col_span: None,
                        row_merge: None,
                    })
                    .collect(),
            })
            .collect(),
    });
    doc.media.insert("logo".into(),Media{mime:"image/png".into(),data_base64:"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a3woAAAAASUVORK5CYII=".into()});
    doc.blocks.push(Block::Image {
        id: "im".into(),
        media_id: "logo".into(),
        width_px: 96.125,
        height_px: 64.5,
        alt: "图片 <示例>".into(),
    });
    doc.blocks.push(Block::PageBreak { id: "br".into() });
    doc
}
fn without_package(mut d: Document) -> Document {
    d.preserved_package_base64 = None;
    d
}
#[test]
fn docx_roundtrip_exact_ast_and_original_archive() {
    let doc = sample();
    let bytes = export(&doc).unwrap();
    assert!(bytes.starts_with(b"PK\x03\x04"));
    let parsed = parse(&bytes).unwrap();
    assert_eq!(without_package(parsed.clone()), doc);
    assert_eq!(export(&parsed).unwrap(), bytes);
}

#[test]
fn docx_roundtrip_highlight_block_styles_and_header_footer() {
    let mut doc = sample();
    doc.page.header_text = Some("QuickAgent 技术规范".into());
    doc.page.footer_text = Some("内部评审稿".into());
    doc.page.show_page_numbers = true;
    doc.blocks[3].runs_mut().unwrap()[0].highlight = Some("#FEF08A".into());
    doc.block_styles.insert(
        "p".into(),
        rust_docx::ast::BlockStyle {
            line_spacing: Some(1.5),
            first_line_indent_chars: Some(2.0),
            indent_level: Some(1),
        },
    );
    let bytes = export(&doc).unwrap();
    let mut parsed = parse(&bytes).unwrap();
    assert_eq!(without_package(parsed.clone()), doc);

    // Mutate style in-place on an existing archive and verify patch round-trip
    parsed.block_styles.insert(
        "p".into(),
        rust_docx::ast::BlockStyle {
            line_spacing: Some(2.0),
            first_line_indent_chars: None,
            indent_level: Some(2),
        },
    );
    parsed.blocks[3].runs_mut().unwrap()[0].highlight = Some("#BBF7D0".into());
    let patched = export(&parsed).unwrap();
    let reparsed = parse(&patched).unwrap();
    assert_eq!(without_package(reparsed), without_package(parsed));
}
#[test]
fn preserves_unmodeled_parts_relationships_and_inline_xml() {
    let mut original = package::read(&export(&sample()).unwrap()).unwrap();
    let legacy = String::from_utf8(original["word/document.xml"].clone())
        .unwrap()
        .replace(
            "<w:body>",
            "<w:body><!-- other body child --><w:sdt><w:sdtContent><w:p/></w:sdtContent></w:sdt>",
        )
        .replace("<w:sectPr", "<w:sectPr")
        .replace(
            "<w:pgSz",
            "<w:headerReference w:type=\"default\" r:id=\"rIdH\"/><w:pgSz",
        )
        .replace(
            "<w:jc w:val=\"both\"/>",
            "<w:spacing w:line=\"300\"/><w:jc w:val=\"both\"/>",
        )
        .replace("<w:rFonts", "<w:rStyle w:val=\"LegacyRun\"/><w:rFonts");
    original.insert("word/document.xml".into(), legacy.into_bytes());
    original.insert("word/header1.xml".into(),b"<w:hdr xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:p/></w:hdr>".to_vec());
    original.insert(
        "customXml/item1.xml".into(),
        b"<?xml version='1.0'?><vendor><opaque a='b'/></vendor>".to_vec(),
    );
    let rel = "word/_rels/document.xml.rels";
    let rr=String::from_utf8(original[rel].clone()).unwrap().replace("</Relationships>","<Relationship Id='rIdH' Target='header1.xml' Type='http://schemas.openxmlformats.org/officeDocument/2006/relationships/header'/><Relationship Id='rIdCustom' Target='../customXml/item1.xml' Type='urn:vendor'/></Relationships>");
    original.insert(rel.into(), rr.into_bytes());
    let mut edited = parse(&package::write(&original).unwrap()).unwrap();
    edited.blocks[3].runs_mut().unwrap()[0].text = "改写".into();
    edited.blocks.insert(0, para("new", "插入"));
    if let Block::Table { rows, .. } = &mut edited.blocks[7] {
        rows[0].cells[1].blocks[0].runs_mut().unwrap()[0].bold = Some(true);
    }
    let bytes = export(&edited).unwrap();
    let out = package::read(&bytes).unwrap();
    for (k, v) in &original {
        if k != "word/document.xml" {
            assert_eq!(&out[k], v, "{k}");
        }
    }
    let xml = String::from_utf8(out["word/document.xml"].clone()).unwrap();
    for f in [
        "<!-- other body child -->",
        "<w:sdt>",
        "<w:spacing w:line=\"300\"/>",
        "<w:rStyle w:val=\"LegacyRun\"/>",
        "<w:headerReference",
    ] {
        assert!(xml.contains(f), "{f}");
    }
    assert_eq!(
        without_package(parse(&bytes).unwrap()),
        without_package(edited)
    );
}
#[test]
fn insert_png_and_styles_into_imported_archive() {
    let mut d = Document {
        blocks: vec![para("a", "before")],
        ..Document::default()
    };
    let mut p = package::read(&export(&d).unwrap()).unwrap();
    p.remove("word/numbering.xml");
    p.remove("word/styles.xml");
    p.remove("word/_rels/document.xml.rels");
    d = parse(&package::write(&p).unwrap()).unwrap();
    let mut rich = sample();
    d.blocks.append(&mut rich.blocks);
    d.media = rich.media;
    let bytes = export(&d).unwrap();
    assert_eq!(without_package(parse(&bytes).unwrap()), without_package(d));
}
#[test]
fn preserves_stable_ids_of_legacy_paragraphs_after_insert() {
    let d = Document {
        blocks: vec![para("a", "one"), para("b", "two")],
        ..Document::default()
    };
    let mut p = package::read(&export(&d).unwrap()).unwrap();
    let xml = String::from_utf8(p["word/document.xml"].clone())
        .unwrap()
        .replace(" de:id=\"a\"", "")
        .replace(" de:id=\"b\"", "");
    p.insert("word/document.xml".into(), xml.into_bytes());
    let mut p = parse(&package::write(&p).unwrap()).unwrap();
    p.blocks.insert(0, para("prepend", "zero"));
    assert_eq!(
        without_package(parse(&export(&p).unwrap()).unwrap()),
        without_package(p)
    );
}
fn stdio(body: &[u8]) -> Vec<u8> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_word-server"))
        .arg("--tool")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(body).unwrap();
    let answer = child.wait_with_output().unwrap();
    assert!(answer.status.success());
    assert!(answer.stderr.is_empty());
    assert!(answer.stdout.len() <= 200 * 1024);
    answer.stdout
}
fn rpc(root: &Path, tool: &str, args: serde_json::Value) -> serde_json::Value {
    let req = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":format!("word__{tool}"),"arguments":args,"workspace_root":root}});
    let out = stdio(&serde_json::to_vec(&req).unwrap());
    assert_eq!(out.iter().filter(|c| **c == b'\n').count(), 1);
    let val: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(val["jsonrpc"], "2.0");
    assert_eq!(val["id"], 1);
    val
}
#[test]
fn all_eight_tools_use_host_stdio_envelope() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "report.docx";
    let mut doc = sample();
    doc.blocks.push(para("x", "abc"));
    let call = |tool, args| {
        let v = rpc(root, tool, args);
        assert!(v["error"].is_null(), "{v}");
        v["result"].clone()
    };
    assert_eq!(
        call("create_docx", json!({"path":path,"document":doc}))["created"],
        true
    );
    assert_eq!(
        call("get_outline", json!({"path":path,"limit":2}))["next_index"],
        2
    );
    assert_eq!(
        call("read_blocks", json!({"path":path,"block_ids":["h3"]}))["blocks"][0]["id"],
        "h3"
    );
    assert_eq!(
        call(
            "replace_block",
            json!({"path":path,"block_id":"x","text":"needle"})
        )["updated"],
        true
    );
    assert_eq!(
        call(
            "insert_blocks",
            json!({"path":path,"after_block_id":null,"blocks":[para("y","needle")]})
        )["inserted"],
        1
    );
    assert_eq!(
        call("delete_blocks", json!({"path":path,"block_ids":["h2"]}))["deleted"],
        1
    );
    assert_eq!(
        call(
            "update_table_cell",
            json!({"path":path,"table_id":"tbl","row":1,"col":2,"text":"Needle"})
        )["updated"],
        true
    );
    let before = fs::read(root.join(path)).unwrap();
    assert_eq!(
        call(
            "search_replace",
            json!({"path":path,"query":"needle","replacement":"found","dry_run":true})
        )["matches"],
        3
    );
    assert_eq!(before, fs::read(root.join(path)).unwrap());
    assert_eq!(
        call(
            "search_replace",
            json!({"path":path,"query":"needle","replacement":"found"})
        )["matches"],
        3
    );
    let read = call("read_blocks", json!({"path":path,"block_ids":["x","tbl"]}));
    assert_eq!(read["blocks"][0]["runs"][0]["text"], "found");
    assert_eq!(
        read["blocks"][1]["rows"][1]["cells"][2]["blocks"][0]["runs"][0]["text"],
        "found"
    );

    // Exercise the 5 extended AI control tools: format_blocks, set_page_setup, modify_table, insert_image, focus_view
    let fmt = call(
        "format_blocks",
        json!({
            "path": path,
            "block_ids": ["x"],
            "align": "justify",
            "line_spacing": 1.5,
            "first_line_indent_chars": 2.0,
            "indent_level": 1,
            "run_style": { "bold": true, "highlight": "#FEF08A", "fontFamily": "SimSun" }
        }),
    );
    assert_eq!(fmt["formatted"], 1);

    let page_res = call(
        "set_page_setup",
        json!({
            "path": path,
            "preset": "a4_landscape",
            "margin_preset": "narrow",
            "header_text": "AI 实时操控测试",
            "footer_text": "机密",
            "show_page_numbers": true
        }),
    );
    assert_eq!(page_res["updated"], true);

    let tbl_add_row = call(
        "modify_table",
        json!({ "path": path, "table_id": "tbl", "operation": "add_row", "cells": ["A", "B", "C"] }),
    );
    assert_eq!(tbl_add_row["rows"], 3);
    let tbl_add_col = call(
        "modify_table",
        json!({ "path": path, "table_id": "tbl", "operation": "add_col", "header": "备注", "values": ["备注", "ok", "ok2"] }),
    );
    assert_eq!(tbl_add_col["cols"], 4);

    // Write a 1x1 PNG inside workspace and insert it via word__insert_image
    let png_bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a3woAAAAASUVORK5CYII=",
    )
    .unwrap();
    fs::write(root.join("chart.png"), png_bytes).unwrap();
    let img_res = call(
        "insert_image",
        json!({ "path": path, "image_path": "chart.png", "after_block_id": "x", "width_px": 240.0, "alt": "图表" }),
    );
    assert_eq!(img_res["inserted"], true);
    let img_id = img_res["block_id"].as_str().unwrap().to_owned();

    let focus_res = call(
        "focus_view",
        json!({ "path": path, "block_id": img_id, "find_query": "found", "zoom_pct": 115, "message": "已定位" }),
    );
    assert_eq!(focus_res["ok"], true);

    let final_doc = parse(&fs::read(root.join(path)).unwrap()).unwrap();
    assert_eq!(final_doc.page.header_text.as_deref(), Some("AI 实时操控测试"));
    assert!(final_doc.page.show_page_numbers);
    assert_eq!(final_doc.block_styles["x"].line_spacing, Some(1.5));
    assert_eq!(final_doc.block_styles["x"].first_line_indent_chars, Some(2.0));
    let x_block = final_doc.blocks.iter().find(|b| b.id() == "x").unwrap();
    assert_eq!(x_block.runs().unwrap()[0].highlight.as_deref(), Some("#FEF08A"));
}
#[test]
fn malformed_rpc_denials_and_atomic_failure() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let malformed: serde_json::Value = serde_json::from_slice(&stdio(b"not-json")).unwrap();
    assert_eq!(malformed["error"]["code"], -32700);
    let invalid: serde_json::Value =
        serde_json::from_slice(&stdio(br#"{"jsonrpc":"2.0","id":7,"method":"bogus"}"#)).unwrap();
    assert_eq!(invalid["error"]["code"], -32601);
    assert!(stdio(br#"{"jsonrpc":"2.0","method":"tools/call"}"#).is_empty());
    assert_eq!(
        rpc(root, "create_docx", json!({"path":"../outside.docx"}))["error"]["code"],
        -32602
    );
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("out")).unwrap();
        assert_eq!(
            rpc(root, "create_docx", json!({"path":"out/outside.docx"}))["error"]["code"],
            -32602
        );
        assert!(!outside.path().join("outside.docx").exists());
    }
    let file = root.join("safe.docx");
    let data = export(&sample()).unwrap();
    fs::write(&file, &data).unwrap();
    assert!(rpc(root, "create_docx", json!({"path":"safe.docx"}))["error"].is_object());
    assert!(
        rpc(
            root,
            "insert_blocks",
            json!({"path":"safe.docx","after_block_id":"h1","blocks":[para("h3","collision")]})
        )["error"]
            .is_object()
    );
    assert_eq!(fs::read(file).unwrap(), data);
}
#[test]
fn pages_by_wire_bytes_including_a_single_oversized_block() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let path = "large.docx";
    let text = "字\"\\".repeat(68_000);
    let d = Document {
        blocks: vec![
            para("a", &"a".repeat(115_000)),
            para("b", &"b".repeat(115_000)),
            para("c", &text),
        ],
        ..Document::default()
    };
    fs::write(root.join(path), export(&d).unwrap()).unwrap();
    let mut next = 0;
    let mut offset = 0;
    let mut buffer = String::new();
    let mut ids = Vec::new();
    for _ in 0..20 {
        let p = rpc(
            root,
            "read_blocks",
            json!({"path":path,"start_index":next,"fragment_offset":offset}),
        )["result"]
            .clone();
        for b in p["blocks"].as_array().unwrap() {
            ids.push(b["id"].as_str().unwrap().to_owned());
        }
        if let Some(chunk) = p["fragment"]["text"].as_str() {
            buffer.push_str(chunk);
        }
        offset = p["next_fragment_offset"].as_u64().unwrap_or(0);
        let Some(n) = p["next_index"].as_u64() else {
            break;
        };
        next = n;
    }
    assert_eq!(ids, ["a", "b"]);
    let b: Block = serde_json::from_str(&buffer).unwrap();
    assert_eq!(b, d.blocks[2]);
}

#[test]
fn engineering_construction_plan_docx_mutations_are_blocked_by_guardrail() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = rpc(
        dir.path(),
        "create_docx",
        json!({
            "path": "434m竖井专项施工方案.docx",
            "title": "施工方案",
            "blocks": [{"type": "paragraph", "text": "test"}]
        }),
    );
    let msg = blocked["error"]["message"].as_str().unwrap_or("");
    assert!(
        msg.contains("ENGINEERING_WORD_GUARDRAIL"),
        "expected engineering guardrail error, got: {blocked}"
    );
}

#[test]
fn parses_sdt_six_level_chinese_headings_cjk_fonts_and_merged_nested_tables() {
    let mut parts = package::read(&export(&Document::default()).unwrap()).unwrap();
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="标题 1"/></w:pPr><w:r><w:t>第一章 工程概况</w:t></w:r></w:p>
    <w:p><w:pPr><w:pStyle w:val="Heading4"/></w:pPr><w:r><w:t>1.1.1.1 爆破参数</w:t></w:r></w:p>
    <w:sdt><w:sdtPr/><w:sdtContent>
      <w:p><w:r><w:rPr><w:rFonts w:ascii="Times New Roman" w:eastAsia="宋体"/></w:rPr><w:t>SDT控件正文</w:t></w:r></w:p>
    </w:sdtContent></w:sdt>
    <w:tbl>
      <w:tr>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr>
          <w:p><w:r><w:t>合并表头</w:t></w:r></w:p>
          <w:tbl><w:tr><w:tc><w:p><w:r><w:t>嵌套表格内容</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:tc>
      </w:tr>
    </w:tbl>
    <w:sectPr/>
  </w:body>
</w:document>"#;
    parts.insert("word/document.xml".into(), doc_xml.as_bytes().to_vec());
    let bytes = package::write(&parts).unwrap();
    let parsed = parse(&bytes).unwrap();
    let headings: Vec<(u8, String)> = parsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            Block::Heading { level, runs, .. } => {
                Some((*level, runs.iter().map(|r| r.text.as_str()).collect()))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        headings,
        vec![
            (1, "第一章 工程概况".to_owned()),
            (4, "1.1.1.1 爆破参数".to_owned()),
        ]
    );
    let sdt_para = parsed
        .blocks
        .iter()
        .find(|b| b.runs().is_some_and(|rs| rs.iter().any(|r| r.text.contains("SDT控件正文"))))
        .expect("SDT paragraph must be extracted");
    assert_eq!(
        sdt_para.runs().unwrap()[0].font_family.as_deref(),
        Some("宋体")
    );
    let tbl = parsed
        .blocks
        .iter()
        .find_map(|b| match b {
            Block::Table { rows, .. } => Some(rows),
            _ => None,
        })
        .expect("table must be parsed");
    let cell = &tbl[0].cells[0];
    assert_eq!(cell.col_span, Some(2));
    assert_eq!(cell.row_merge.as_deref(), Some("restart"));
    assert!(
        cell.blocks
            .iter()
            .any(|b| matches!(b, Block::Table { .. })),
        "nested table inside cell must be preserved"
    );
    parsed.validate().unwrap();
}
