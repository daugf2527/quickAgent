use super::*;
use excel_editor_engine::{
    codec,
    model::{Cell, Sheet, Workbook},
};

pub(super) fn workbook() -> Vec<u8> {
    let mut wb = Workbook::blank();
    wb.sheets[0].name = "汇总".into();
    wb.sheets[0]
        .cells
        .insert("A1".into(), Cell::from_raw("汇总表内容".into()));
    let mut sheet = Sheet {
        name: "工程量".into(),
        ..Default::default()
    };
    for (addr, raw) in [
        ("A1", "项目"),
        ("B1", "长度"),
        ("C1", "宽度"),
        ("D1", "面积"),
        ("A2", "一号区"),
        ("B2", "12"),
        ("C2", "5"),
        ("D2", "=B2*C2"),
        ("A3", "二号区"),
        ("B3", "16"),
        ("C3", "6"),
        ("D3", "=B3*C3"),
        ("A4", "未选内容"),
        ("A3000", "尾行"),
    ] {
        sheet.cells.insert(addr.into(), Cell::from_raw(raw.into()));
    }
    wb.sheets.push(sheet);
    codec::encode(&wb).unwrap()
}

#[test]
fn office_file_selection_preserves_page_range_and_formula() {
    let _guard = super::super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(exercise());
}

async fn exercise() {
    let mut s = HeadlessSession::new(Size::new(1360., 800.), 1., Some("tiny-skia"), None, 1600)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let pdf = rust_pdf::sample::generate().unwrap();
    let xlsx = workbook();
    std::fs::write(tmp.path().join("编制指南.pdf"), &pdf).unwrap();
    std::fs::write(tmp.path().join("工程量清单.xlsx"), &xlsx).unwrap();
    let legacy = std::env::var_os("QA_PREVIEW_XLS");
    if let Some(path) = &legacy {
        std::fs::copy(path, tmp.path().join("旧清单.xls")).unwrap();
    }
    if let Ok(dir) = std::env::var("QA_PREVIEW_SHOT") {
        std::fs::write(Path::new(&dir).join("sample.xlsx"), &xlsx).unwrap();
    }
    let app = &mut s.app.state;
    app.active_dock = ActiveDock::Home;
    app.hero_mode = false;
    app.right_open = false;
    app.right_panel_width = 530.;
    app.selected_workspace = Some(tmp.path().to_string_lossy().into_owned());
    app.switch_main_draft(SidebarMode::Code, Some("office-review".into()));
    app.set_draft("这里的依据是什么？");
    app.transcript_blocks=vec![
        TranscriptBlock::User{seq:1,turn:1,text:"整理一下编制指南和现场工程量清单。".into(),studio_badge:None,attachments:vec![],interjection:false},
        TranscriptBlock::Assistant{seq:2,turn:1,text:"请核对以下资料。\n\n- [编制指南.pdf](编制指南.pdf)\n- [工程量清单.xlsx](工程量清单.xlsx)\n- [旧清单.xls](旧清单.xls)".into(),reasoning:String::new(),streaming:false,tool_progress:None,question:None}].into();
    click(&mut s, "编制指南.pdf").await;
    assert_eq!(s.app.state.active_dock, ActiveDock::Home);
    assert!(s.app.state.right_open);
    assert_eq!(s.find_text_nodes("The Paper Trail", true).len(), 1);
    click(&mut s, "下一页").await;
    select(&mut s, "A Better Review", 0).await;
    assert_eq!(
        s.app
            .state
            .preview_selection
            .as_ref()
            .unwrap()
            .quote
            .location,
        "第 2 页"
    );
    shot(&mut s, "pdf-selection").await;
    click(&mut s, "问 AI").await;
    assert_eq!(s.app.state.draft, "这里的依据是什么？");
    let q = &s.app.state.composer_quotes.last().unwrap().quote;
    assert_eq!(q.path, "编制指南.pdf");
    assert_eq!(q.text, "A Better Review");
    assert_eq!(q.location, "第 2 页");
    assert!(s.app.state.pending_user_messages.is_empty());
    click(&mut s, "上一页").await;
    assert_eq!(
        s.app.state.composer_quotes.last().unwrap().quote.location,
        "第 2 页"
    );
    select(&mut s, "The Paper Trail", 0).await;
    click(&mut s, "下一页").await;
    assert!(s.app.state.preview_selection.is_none());
    let pdf_prompt = s
        .app
        .state
        .take_composer(PermissionTarget::Main)
        .context
        .unwrap();
    assert!(
        pdf_prompt.contains("第 2 页")
            && pdf_prompt.contains("A Better Review")
            && !pdf_prompt.contains("The Paper Trail")
    );
    s.app.state.set_draft("这两行的面积是怎么算的？");
    click(&mut s, "工程量清单.xlsx").await;
    assert_eq!(s.app.state.active_dock, ActiveDock::Home);
    assert_eq!(s.find_text_nodes("汇总表内容", true).len(), 1);
    click(&mut s, "工程量").await;
    assert!(s.find_text_nodes("尾行", true).is_empty());
    click(&mut s, "一号区").await;
    assert_eq!(
        s.app
            .state
            .preview_selection
            .as_ref()
            .unwrap()
            .quote
            .location,
        "工程量!A2"
    );
    click(&mut s, "汇总").await;
    assert!(s.app.state.preview_selection.is_none());
    click(&mut s, "工程量").await;
    select_cells(&mut s).await;
    shot(&mut s, "excel-selection").await;
    click(&mut s, "问 AI").await;
    assert_eq!(s.app.state.active_task_id.as_deref(), Some("office-review"));
    assert!(s.app.state.pending_user_messages.is_empty());
    assert_eq!(
        s.app.state.composer_quotes.last().unwrap().quote.location,
        "工程量!B2:D3"
    );
    assert_eq!(s.app.state.draft, "这两行的面积是怎么算的？");
    shot(&mut s, "excel-quote").await;
    let item = s.app.state.take_composer(PermissionTarget::Main);
    let prompt = item.context.unwrap();
    assert!(prompt.contains("工程量清单.xlsx") && prompt.contains("工程量!B2:D3"));
    assert!(prompt.contains("=B2*C2") && prompt.contains("=B3*C3"));
    assert!(
        !prompt.contains("一号区")
            && !prompt.contains("未选内容")
            && !prompt.contains("汇总表内容")
    );
    if legacy.is_some() {
        click(&mut s, "旧清单.xls").await;
        click(&mut s, "工程量").await;
        select_cells(&mut s).await;
        click(&mut s, "问 AI").await;
        let q = &s.app.state.composer_quotes.last().unwrap().quote;
        assert_eq!(q.path, "旧清单.xls");
        assert!(q.text.contains("B2*C2"), "{}", q.text);
        let chinese = std::path::PathBuf::from(legacy.unwrap()).with_extension("pdf");
        if chinese.is_file() {
            let doc = rust_pdf::load(&std::fs::read(chinese).unwrap()).unwrap();
            let page = crate::state::pdf_page(&doc, 1).unwrap();
            assert!(page.contains("汇总表内容"), "{page}");
        }
    }
    assert_eq!(std::fs::read(tmp.path().join("编制指南.pdf")).unwrap(), pdf);
    assert_eq!(
        std::fs::read(tmp.path().join("工程量清单.xlsx")).unwrap(),
        xlsx
    );
}

#[test]
fn blank_pdf_page_has_no_spurious_quote() {
    let bytes = rust_pdf::sample::generate().unwrap();
    let mut doc = rust_pdf::load(&bytes).unwrap();
    let page = doc.get_pages()[&1];
    doc.change_page_content(page, Vec::new()).unwrap();
    assert!(crate::state::pdf_page(&doc, 1).is_err());
    assert!(
        crate::state::pdf_page(&doc, 2)
            .unwrap()
            .contains("A Better Review")
    );
}

async fn select_cells(s: &mut HeadlessSession) {
    let a = s.find_text_nodes("96", true).pop().unwrap();
    let b = s
        .find_text_nodes("12", true)
        .into_iter()
        .find(|n| n.cx > a.cx - 240. && n.cy < a.cy && n.cy > a.cy - 46.)
        .unwrap();
    s.exec_action(HeadlessAction::Drag {
        from_x: a.cx,
        from_y: a.cy,
        to_x: b.cx,
        to_y: b.cy,
    })
    .await
    .unwrap();
    let q = &s.app.state.preview_selection.as_ref().unwrap().quote;
    assert_eq!(q.location, "工程量!B2:D3");
    assert!(
        q.text.contains("D3  96") && q.text.contains("B2  12"),
        "{}",
        q.text
    );
}
