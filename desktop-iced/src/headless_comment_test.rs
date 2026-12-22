use super::*;
use crate::state::{NoteAction, OfficePreview, PreviewReview};

async fn write(s: &mut HeadlessSession, comment: &str) {
    let commit = iced::advanced::graphics::core::input_method::Event::Commit(comment.into());
    s.sync_ui_events(&[Event::InputMethod(commit)], Duration::from_millis(140))
        .await;
}

async fn create(s: &mut HeadlessSession, comment: &str) {
    click(s, "批注").await;
    write(s, comment).await;
    click(s, "保存批注").await;
    assert!(
        s.app
            .state
            .preview_review
            .book(&s.app.state.active_workspace())
            .unwrap()
            .draft
            .is_none()
    );
}

fn book(s: &HeadlessSession) -> &crate::state::ReviewBook {
    s.app
        .state
        .preview_review
        .book(&s.app.state.active_workspace())
        .unwrap()
}

#[test]
fn preview_comments_from_chat_links() {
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
    let mut s = HeadlessSession::new(Size::new(1360., 800.), 1., Some("tiny-skia"), None, 1500)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("桥梁工程");
    std::fs::create_dir_all(&ws).unwrap();
    let phrase = "支架间距按计算书确定。";
    let text = format!(
        "# 支架施工方案\n\n## 一、编制依据\n\n{phrase}\n\n## 二、现场布置\n\n{phrase}\n\n复核后，补充现场测量记录。"
    );
    let md = ws.join("支架方案.md");
    std::fs::write(&md, &text).unwrap();
    let pdf = rust_pdf::sample::generate().unwrap();
    let xlsx = office::workbook();
    std::fs::write(ws.join("计算书.pdf"), &pdf).unwrap();
    std::fs::write(ws.join("清单.xlsx"), &xlsx).unwrap();
    let app = &mut s.app.state;
    app.active_dock = ActiveDock::Home;
    app.hero_mode = false;
    app.right_open = false;
    app.preview_review = PreviewReview::new(tmp.path().into());
    app.right_panel_width = 520.;
    app.selected_workspace = Some(ws.to_string_lossy().into_owned());
    app.switch_main_draft(SidebarMode::Code, Some("comments".into()));
    app.set_draft("请帮我核对这些资料。");
    app.transcript_blocks=vec![
        TranscriptBlock::User{seq:1,turn:1,text:"先把方案初稿、计算书和清单给我看看。".into(),studio_badge:None,attachments:vec![],interjection:false},
        TranscriptBlock::Assistant{seq:2,turn:1,text:"以下是待复核的文件。\n\n- [支架方案.md](支架方案.md)\n- [计算书.pdf](计算书.pdf)\n- [清单.xlsx](清单.xlsx)".into(),reasoning:String::new(),streaming:false,tool_progress:None,question:None}
    ].into();
    click(&mut s, "支架方案.md").await;
    select(&mut s, phrase, 1).await;
    shot(&mut s, "menu").await;
    click(&mut s, "批注").await;
    let first = "请补上计算书页码和现场复核记录。";
    write(&mut s, first).await;
    assert_eq!(book(&s).draft.as_ref().unwrap().input.text(), first);
    shot(&mut s, "comment").await;
    click(&mut s, "保存批注").await;
    assert_eq!(book(&s).pending(), 1);
    assert_eq!(book(&s).notes[0].quote.location, "预览第 5 段");
    click(&mut s, "计算书.pdf").await;
    click(&mut s, "下一页").await;
    select(&mut s, "A Better Review", 0).await;
    create(&mut s, "核对这页的复核说明。").await;
    click(&mut s, "清单.xlsx").await;
    click(&mut s, "工程量").await;
    click(&mut s, "一号区").await;
    create(&mut s, "补充一号区工程量的测量日期。").await;
    assert_eq!(book(&s).pending(), 3);
    assert_eq!(s.app.state.draft, "请帮我核对这些资料。");
    assert!(s.app.state.composer_quotes.is_empty() && s.app.state.pending_user_messages.is_empty());
    assert_eq!(std::fs::read_to_string(&md).unwrap(), text);
    assert_eq!(std::fs::read(ws.join("清单.xlsx")).unwrap(), xlsx);
    assert_eq!(std::fs::read(ws.join("计算书.pdf")).unwrap(), pdf);
    click(&mut s, "意见 3").await;
    s.app.state.open_preview_tabs.clear();
    s.app.state.active_preview_idx = 0;
    s.app.state.preview_review = PreviewReview::new(tmp.path().into());
    let _ = s.app.update(Message::PreviewReview(NoteAction::Reload));
    assert_eq!(book(&s).pending(), 3);
    shot(&mut s, "comments-list").await;
    click(&mut s, "定位原文").await;
    assert!(
        matches!(&s.app.state.active_preview_tab().unwrap().office,Some(OfficePreview::Excel(sheet)) if sheet.current==1 && sheet.selected.unwrap().start.a1()=="A2")
    );
    click(&mut s, "意见 3").await;
    click(&mut s, "标为已处理").await;
    assert_eq!(book(&s).pending(), 2);
    click(&mut s, "定位原文").await;
    assert!(matches!(
        &s.app.state.active_preview_tab().unwrap().office,
        Some(OfficePreview::Pdf {
            page: 2,
            body: Some(Ok(_)),
            ..
        })
    ));
    click(&mut s, "意见 2").await;
    click(&mut s, "标为已处理").await;
    click(&mut s, "定位原文").await;
    assert_eq!(
        s.app.state.active_preview_tab().unwrap().path,
        "支架方案.md"
    );
    shot(&mut s, "located").await;
    let same = "复核后再复核";
    let tmpfile = ws.join("重复.md");
    std::fs::write(&tmpfile, same).unwrap();
    let task = s.app.update(Message::PreviewFile("重复.md".into()));
    s.pump_task(task, Duration::from_millis(900)).await;
    let b = s.find_text_nodes(same, true).pop().unwrap();
    s.exec_action(HeadlessAction::Drag {
        from_x: b.x + b.width * 0.67,
        from_y: b.cy,
        to_x: b.x + b.width - 0.2,
        to_y: b.cy,
    })
    .await
    .unwrap();
    let selection = s.app.state.preview_selection.as_ref().unwrap();
    assert_eq!(selection.quote.text, "复核");
    assert_eq!(
        selection.anchor,
        crate::state::ReviewAnchor::Block {
            block: 1,
            offset: 12
        }
    );
    click(&mut s, "意见 1").await;
    click(&mut s, "编辑").await;
    write(&mut s, "请尽快核实。").await;
    click(&mut s, "保存批注").await;
    assert!(book(&s).notes[2].comment.ends_with("请尽快核实。"));
    std::fs::write(&md, "新版本").unwrap();
    click(&mut s, "定位原文").await;
    assert!(!s.find_text_nodes("原稿已变化", false).is_empty());
    click(&mut s, "意见 1").await;
    click(&mut s, "已处理 2").await;
    click(&mut s, "重新打开").await;
    assert_eq!(book(&s).pending(), 2);
    assert_eq!(
        PreviewReview::new(tmp.path().into())
            .ensure(ws.to_str().unwrap())
            .pending(),
        2
    );
}

#[test]
fn preview_comments_preserve_concurrent_edits_and_isolate_workspaces() {
    use crate::state::{PreviewQuote, PreviewSelection, ReviewAnchor};
    let tmp = tempfile::tempdir().unwrap();
    let mut one = PreviewReview::new(tmp.path().into());
    let mut two = PreviewReview::new(tmp.path().into());
    let a = one.ensure(r"\\?\C:\review");
    let b = two.ensure("c:/review/");
    for book in [&mut *a, &mut *b] {
        book.begin(PreviewSelection {
            quote: PreviewQuote {
                path: "notes.md".into(),
                version: "v1".into(),
                location: "第 1 行".into(),
                text: "text".into(),
            },
            anchor: ReviewAnchor::Lines { first: 1, last: 1 },
            position: Point::ORIGIN,
        });
        assert!(book.save().is_err());
        book.draft.as_mut().unwrap().input = iced::widget::text_editor::Content::with_text("核实");
    }
    a.save().unwrap();
    assert!(b.save().is_err());
    assert!(b.draft.is_some());
    b.reload();
    b.save().unwrap();
    assert_eq!(b.pending(), 2);
    assert_eq!(two.ensure("c:/other").pending(), 0);
}
