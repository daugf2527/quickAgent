use super::*;
use crate::state::{PaperEdit, WordCaret, WordReview, WordStudioState};
use iced::widget::text_editor;

async fn click(s: &mut HeadlessSession, txt: &str) {
    s.exec_action(HeadlessAction::ClickText {
        text: txt.into(),
        index: 0,
        exact: true,
    })
    .await
    .unwrap();
}
async fn select(s: &mut HeadlessSession) {
    let lines = s.find_text_nodes("Alpha", true);
    let b = &lines[1];
    s.exec_action(HeadlessAction::Drag {
        from_x: b.x + 0.1,
        from_y: b.cy,
        to_x: b.x + b.width - 0.1,
        to_y: b.cy,
    })
    .await
    .unwrap();
    assert_eq!(s.app.state.word_studio.paper_selected_text(), "Alpha");
    assert_eq!(s.app.state.word_studio.paper.range().start.block, 1);
}

#[test]
fn word_review_clicks_and_draft() {
    let _lock = super::super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut s =
                HeadlessSession::new(Size::new(1280., 860.), 1., Some("tiny-skia"), None, 80)
                    .await
                    .unwrap();
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("sample.docx");
            let doc = Document {
                blocks: vec![paragraph("a", "Alpha"), paragraph("b", "Alpha")],
                ..Default::default()
            };
            let bytes = ooxml::export(&doc).unwrap();
            std::fs::write(&path, &bytes).unwrap();
            s.app.state.active_dock = ActiveDock::Word;
            let task = s.app.update(Message::Word(WordMessage::OpenFile(
                path.to_string_lossy().into_owned(),
            )));
            s.pump_task(task, Duration::from_secs(2)).await;
            s.app.state.word_studio.review = WordReview::open(path.to_str(), tmp.path());
            select(&mut s).await;
            click(&mut s, "批注").await;
            let commit =
                iced::advanced::graphics::core::input_method::Event::Commit("请补充依据".into());
            s.sync_ui_events(&[Event::InputMethod(commit)], Duration::from_millis(120))
                .await;
            click(&mut s, "保存批注").await;
            assert_eq!(s.app.state.word_studio.review.pending(), 1);
            assert_eq!(s.app.state.word_studio.review.notes[0].text, "请补充依据");
            assert!(!s.app.state.word_studio.dirty);
            s.app.state.word_studio.review = WordReview::open(path.to_str(), tmp.path());
            click(&mut s, "审阅 1").await;
            click(&mut s, "定位原文").await;
            assert_eq!(s.app.state.word_studio.paper.range().start.block, 1);
            if let Ok(out) = std::env::var("QA_WORD_REVIEW_SHOT") {
                s.exec_action(HeadlessAction::Screenshot {
                    out,
                    crop: None,
                    zoom: None,
                })
                .await
                .unwrap();
            }
            click(&mut s, "标为已处理").await;
            assert_eq!(WordReview::open(path.to_str(), tmp.path()).pending(), 0);
            click(&mut s, "已处理 1").await;
            click(&mut s, "重新打开").await;
            assert_eq!(s.app.state.word_studio.review.pending(), 1);
            click(&mut s, "修改").await;
            click(&mut s, "拒绝修改").await;
            assert!(!s.app.state.word_studio.dirty);
            click(&mut s, "修改").await;
            s.exec_action(HeadlessAction::Key {
                key: "a".into(),
                ctrl: true,
                shift: false,
                alt: false,
                logo: false,
            })
            .await
            .unwrap();
            s.exec_action(HeadlessAction::Type {
                text: "Beta".into(),
            })
            .await
            .unwrap();
            click(&mut s, "接受修改").await;
            assert_eq!(s.app.state.word_studio.paper_text(0), "Alpha");
            assert_eq!(s.app.state.word_studio.paper_text(1), "Beta");
            click(&mut s, "撤销").await;
            assert_eq!(s.app.state.word_studio.paper_text(1), "Alpha");
            select(&mut s).await;
            click(&mut s, "查找").await;
            assert_eq!(s.app.state.word_studio.find_query, "Alpha");
            assert_eq!(s.app.state.word_studio.find_match_count(), 2);
            s.app.state.set_code_chat_draft("草稿");
            click(&mut s, "问 AI").await;
            let chat = &s.app.state.code_chat;
            assert!(chat.open && chat.draft.starts_with("草稿") && chat.draft.contains("Alpha"));
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        })
}

fn selected() -> WordStudioState {
    let mut w = WordStudioState::default();
    w.load_document(
        None,
        Document {
            blocks: vec![paragraph("a", "甲井乙井")],
            ..Default::default()
        },
    );
    w.paper_action(PaperEdit::Place(WordCaret { block: 0, byte: 12 }, false));
    w.paper_action(PaperEdit::Place(WordCaret { block: 0, byte: 6 }, true));
    w
}

#[test]
fn word_review_rejects_stale_and_preserves_other_text() {
    let mut w = selected();
    w.begin_review(true).unwrap();
    w.review.draft.as_mut().unwrap().input = text_editor::Content::with_text("丙井");
    w.paper_action(PaperEdit::Insert("新井".into()));
    assert!(w.submit_review().is_err());
    assert_eq!(w.paper_text(0), "甲井新井");
    assert!(w.undo());
    assert!(w.submit_review().unwrap());
    assert_eq!(w.paper_text(0), "甲井丙井");
    assert!(w.undo());
    assert_eq!(w.paper_text(0), "甲井乙井");
    assert!(w.redo());
    assert_eq!(w.paper_text(0), "甲井丙井");
}

#[test]
fn word_review_storage_isolated_and_concurrent_changes_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let path = Some("a/b.docx");
    let mut w = selected();
    let mut other = selected();
    for state in [&mut w, &mut other] {
        state.review = WordReview::open(path, temp.path());
        state.begin_review(false).unwrap();
        state.review.draft.as_mut().unwrap().input = text_editor::Content::with_text("复核");
    }
    assert!(!w.submit_review().unwrap());
    assert!(other.submit_review().is_err());
    assert!(other.review.draft.is_some());
    assert_eq!(WordReview::open(Some("a/c.docx"), temp.path()).pending(), 0);
    assert_eq!(WordReview::open(path, temp.path()).pending(), 1);
    w.paper_action(PaperEdit::Insert("变化".into()));
    assert!(w.locate_review(0).is_err());
}
