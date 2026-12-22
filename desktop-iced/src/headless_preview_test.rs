use super::*;
use crate::state::{InspectorTab, PermissionTarget, SidebarMode, TranscriptBlock};

#[path = "headless_comment_test.rs"]
mod comments;
#[path = "headless_office_preview_test.rs"]
mod office;
#[path = "headless_revision_test.rs"]
mod revisions;
#[path="headless_archive_test.rs"]
mod archive_tests;

async fn click(s: &mut HeadlessSession, label: &str) {
    s.exec_action(HeadlessAction::ClickText {
        text: label.into(),
        index: 0,
        exact: true,
    })
    .await
    .unwrap();
}
async fn shot(s: &mut HeadlessSession, name: &str) {
    if let Ok(dir) = std::env::var("QA_PREVIEW_SHOT") {
        s.exec_action(HeadlessAction::Screenshot {
            out: format!("{dir}/{name}.png"),
            crop: None,
            zoom: None,
        })
        .await
        .unwrap();
    }
}
async fn select(s: &mut HeadlessSession, phrase: &str, index: usize) {
    let matches: Vec<_> = s
        .find_text_nodes(phrase, true)
        .into_iter()
        .filter(|n| n.x > 600.)
        .collect();
    let b = &matches[index];
    assert!(b.x > 600.);
    s.exec_action(HeadlessAction::Drag {
        from_x: b.x + 0.1,
        from_y: b.cy,
        to_x: b.x + b.width - 0.2,
        to_y: b.cy,
    })
    .await
    .unwrap();
    assert_eq!(
        s.app.state.preview_selection.as_ref().unwrap().quote.text,
        phrase
    );
}
#[test]
fn chat_file_selection_returns_to_the_same_composer() {
    let _guard = super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(exercise_chat_preview());
}

async fn exercise_chat_preview() {
    let mut s = HeadlessSession::new(Size::new(1260., 780.), 1., Some("tiny-skia"), None, 450)
        .await
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let phrase = "支架间距按计算书确定。";
    let content = format!(
        "# 支架施工方案\n\n## 一、编制依据\n\n{phrase}\n\n## 二、现场布置\n\n**{phrase}**\n\n现场复核后，补充测量记录及对应图号。"
    );
    let md = tmp.path().join("支架施工方案.md");
    std::fs::write(&md, &content).unwrap();
    let doc = rust_docx::ast::Document {
        blocks: vec![rust_docx::ast::Block::Paragraph {
            id: "a".into(),
            align: Default::default(),
            runs: vec![rust_docx::ast::Run {
                text: "请复核现场测量记录。".into(),
                ..Default::default()
            }],
        }],
        ..Default::default()
    };
    let bytes = rust_docx::ooxml::export(&doc).unwrap();
    std::fs::write(tmp.path().join("复核记录.docx"), &bytes).unwrap();
    std::fs::write(tmp.path().join("清单.txt"), "Alpha Bravo").unwrap();
    let app = &mut s.app.state;
    app.active_dock = ActiveDock::Home;
    app.hero_mode = false;
    app.right_open = false;
    app.right_panel_width = 450.;
    app.selected_workspace = Some(tmp.path().to_string_lossy().into_owned());
    app.switch_main_draft(SidebarMode::Code, Some("review".into()));
    app.set_draft("这里依据哪份计算书");
    app.transcript_blocks=vec![
            TranscriptBlock::User{seq:1,turn:1,text:"把支架施工方案的初稿和待复核资料发我看看。".into(),studio_badge:None,attachments:vec![],interjection:false},
            TranscriptBlock::Assistant{seq:2,turn:1,text:"初稿和复核资料已整理好，现场数据还有几项待确认。\n\n- [支架施工方案.md](支架施工方案.md)\n- [复核记录.docx](复核记录.docx)\n- [清单.txt](清单.txt)".into(),reasoning:String::new(),streaming:false,tool_progress:None,question:None}].into();
    click(&mut s, "支架施工方案.md").await;
    assert!(s.app.state.right_open);
    assert_eq!(s.app.state.inspector_tab, InspectorTab::Preview);
    assert!(!s.app.state.active_preview_tab().unwrap().markdown_source);
    select(&mut s, phrase, 1).await;
    assert_eq!(
        s.app
            .state
            .preview_selection
            .as_ref()
            .unwrap()
            .quote
            .location,
        "预览第 5 段"
    );
    shot(&mut s, "chat-selection").await;
    click(&mut s, "问 AI").await;
    assert_eq!(s.app.state.draft, "这里依据哪份计算书");
    assert_eq!(
        s.app.state.composer_quotes.last().unwrap().quote.text,
        phrase
    );
    assert_eq!(s.app.state.active_task_id.as_deref(), Some("review"));
    assert!(!s.app.state.sending && s.app.state.pending_user_messages.is_empty());
    assert!(!s.app.state.active_preview_tab().unwrap().dirty);
    let commit = iced::advanced::graphics::core::input_method::Event::Commit("？".into());
    s.sync_ui_events(&[Event::InputMethod(commit)], Duration::from_millis(100))
        .await;
    assert_eq!(s.app.state.draft, "这里依据哪份计算书？");
    shot(&mut s, "chat-quote").await;
    s.app
        .state
        .switch_main_draft(SidebarMode::Chat, Some("another".into()));
    assert!(s.app.state.composer_quotes.is_empty());
    s.app
        .state
        .switch_main_draft(SidebarMode::Code, Some("review".into()));
    s.app.state.client = Some(Arc::new(KernelClient::test_client()));
    let _unsent = s.app.update(Message::SendPrompt);
    let pending = s
        .app
        .state
        .visible_pending(PermissionTarget::Main)
        .next()
        .unwrap();
    let context = &pending.body;
    assert_eq!(pending.session.as_deref(), Some("review"));
    assert!(context.ends_with("这里依据哪份计算书？"));
    assert!(context.contains("支架施工方案.md") && context.matches(phrase).count() == 1);
    assert!(!context.contains("补充测量记录"));
    s.app.state.client = None;
    s.app.state.sending = false;
    assert!(s.app.state.composer_quotes.is_empty());
    assert_eq!(std::fs::read_to_string(&md).unwrap(), content);
    let a = s.find_text_nodes(phrase, true).pop().unwrap();
    let b = s
        .find_text_nodes("现场复核后，补充测量记录及对应图号。", true)
        .pop()
        .unwrap();
    s.exec_action(HeadlessAction::Drag {
        from_x: a.x + 0.1,
        from_y: a.cy,
        to_x: b.x + b.width - 0.1,
        to_y: b.cy,
    })
    .await
    .unwrap();
    assert_eq!(
        s.app.state.preview_selection.as_ref().unwrap().quote.text,
        format!("{phrase}\n现场复核后，补充测量记录及对应图号。")
    );
    click(&mut s, "复核记录.docx").await;
    assert!(s.app.state.preview_selection.is_none());
    assert_eq!(s.app.state.active_dock, ActiveDock::Home);
    select(&mut s, "请复核现场测量记录。", 0).await;
    click(&mut s, "问 AI").await;
    assert_eq!(
        s.app.state.composer_quotes.last().unwrap().quote.path,
        "复核记录.docx"
    );
    let remove = s
        .collect_tree()
        .into_iter()
        .find(|n| {
            n.id.as_deref()
                .is_some_and(|id| id.contains("remove-preview-quote"))
        })
        .unwrap();
    s.perform_click(Point::new(remove.cx, remove.cy), mouse::Button::Left)
        .await;
    assert!(s.app.state.composer_quotes.is_empty());
    assert_eq!(
        std::fs::read(tmp.path().join("复核记录.docx")).unwrap(),
        bytes
    );
    click(&mut s, "清单.txt").await;
    assert_eq!(s.app.state.active_preview_tab().unwrap().path, "清单.txt");
    drag_editor(&mut s).await;
    let q = s.app.state.preview_selection.as_ref().unwrap();
    assert_eq!(q.quote.text, "Alpha Bravo");
    assert_eq!(q.quote.location, "第 1 行");
    click(&mut s, "问 AI").await;
    assert_eq!(
        s.app.state.composer_quotes.last().unwrap().quote.text,
        "Alpha Bravo"
    );
    click(&mut s, "支架施工方案.md").await;
    click(&mut s, "编辑源码").await;
    drag_editor(&mut s).await;
    assert_eq!(
        s.app.state.preview_selection.as_ref().unwrap().quote.text,
        "# 支架施工方案"
    );
    assert!(!s.app.state.active_preview_tab().unwrap().dirty);
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("清单.txt"), "另一个项目").unwrap();
    s.app
        .state
        .switch_main_draft(SidebarMode::Code, Some("second".into()));
    s.app.state.selected_workspace = Some(other.path().to_string_lossy().into_owned());
    assert!(s.app.state.active_preview_tab().is_none());
    assert!(s.app.state.composer_quotes.is_empty());
    click(&mut s, "清单.txt").await;
    assert_eq!(
        s.app.state.active_preview_tab().unwrap().editor.text(),
        "另一个项目"
    );
}

async fn drag_editor(s: &mut HeadlessSession) {
    let editor = s
        .collect_tree()
        .into_iter()
        .find(|node| {
            node.id
                .as_deref()
                .is_some_and(|id| id.contains("right_preview_code_scroll"))
        })
        .unwrap();
    let y = editor.y + 17.;
    s.exec_action(HeadlessAction::Drag {
        from_x: editor.x + 42.1,
        from_y: y,
        to_x: editor.x + 230.,
        to_y: y,
    })
    .await
    .unwrap();
}
