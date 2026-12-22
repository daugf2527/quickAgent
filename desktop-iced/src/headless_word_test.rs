use super::*;
use crate::state::WordMessage;
#[path = "word_review_test.rs"]
mod review;
use rust_docx::{
    ast::{Align, Block, Document, Run},
    ooxml,
};

fn paragraph(id: &str, text: &str) -> Block {
    Block::Paragraph {
        id: id.into(),
        align: Align::Left,
        runs: vec![Run {
            text: text.into(),
            ..Run::default()
        }],
    }
}

#[test]
fn word_paper_accepts_continuous_input_selection_and_docx_save() {
    let _guard = super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut session =
            HeadlessSession::new(Size::new(1100., 810.), 1., Some("tiny-skia"), None, 80)
                .await
                .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("paper.docx");
        let doc = Document {
            blocks: vec![paragraph("a", "Alpha"), paragraph("b", "Beta")],
            ..Document::default()
        };
        std::fs::write(&path, ooxml::export(&doc).unwrap()).unwrap();
        session.app.state.active_dock = ActiveDock::Word;
        let open = session.app.update(Message::Word(WordMessage::OpenFile(
            path.to_string_lossy().into_owned(),
        )));
        session.pump_task(open, Duration::from_secs(2)).await;
        let alpha = session
            .find_text_nodes("Alpha", true)
            .into_iter()
            .next()
            .unwrap();
        let beta = session
            .find_text_nodes("Beta", true)
            .into_iter()
            .next()
            .unwrap();
        session
            .exec_action(HeadlessAction::Drag {
                from_x: alpha.x + 0.1,
                from_y: alpha.cy,
                to_x: beta.x + beta.width - 0.1,
                to_y: beta.cy,
            })
            .await
            .unwrap();
        assert_eq!(
            session.app.state.word_studio.paper_selected_text(),
            "Alpha\nBeta"
        );
        session
            .exec_action(HeadlessAction::ClickText {
                text: "B".into(),
                index: 0,
                exact: true,
            })
            .await
            .unwrap();
        assert!(
            session
                .app
                .state
                .word_studio
                .document
                .blocks
                .iter()
                .all(|b| b.runs().unwrap()[0].bold == Some(true))
        );
        let ime = iced::advanced::graphics::core::input_method::Event::Commit("中文".into());
        session
            .sync_ui_events(&[Event::InputMethod(ime)], Duration::from_millis(100))
            .await;
        for key in ["Enter", "Backspace", "Enter"] {
            session
                .exec_action(HeadlessAction::Key {
                    key: key.into(),
                    ctrl: false,
                    shift: false,
                    alt: false,
                    logo: false,
                })
                .await
                .unwrap();
        }
        session
            .exec_action(HeadlessAction::Type {
                text: "New paragraph".into(),
            })
            .await
            .unwrap();
        let st = &session.app.state.word_studio;
        assert_eq!(st.document.blocks.len(), 2);
        assert_eq!(st.paper_text(0), "中文");
        assert_eq!(st.paper_text(1), "New paragraph");
        assert!(session.find_text_nodes("复制块", true).is_empty());
        let save = session.app.update(Message::Word(WordMessage::Save));
        session.pump_task(save, Duration::from_secs(2)).await;
        let reopened = ooxml::parse(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            reopened
                .blocks
                .iter()
                .map(|b| rust_docx::ops::text(b.runs().unwrap()))
                .collect::<Vec<_>>(),
            ["中文", "New paragraph"]
        );
        assert_eq!(reopened.blocks[0].runs().unwrap()[0].bold, Some(true));
    });
}
