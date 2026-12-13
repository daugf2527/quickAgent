use super::*;
use crate::state::WordMessage;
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

#[test]
fn word_rich_formatting_find_replace_format_painter_and_ooxml_roundtrip() {
    let _guard = super::tests::UI_TEST_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut session =
            HeadlessSession::new(Size::new(1280., 860.), 1., Some("tiny-skia"), None, 80)
                .await
                .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("rich.docx");
        let doc = Document {
            title: "Rich Test".into(),
            blocks: vec![
                paragraph("p1", "Hello World Hello"),
                paragraph("p2", "Target Line"),
            ],
            ..Document::default()
        };
        std::fs::write(&path, ooxml::export(&doc).unwrap()).unwrap();
        session.app.state.active_dock = ActiveDock::Word;
        let open = session.app.update(Message::Word(WordMessage::OpenFile(
            path.to_string_lossy().into_owned(),
        )));
        session.pump_task(open, Duration::from_secs(2)).await;

        // Select "Hello" in block 0 and apply highlight + font family + line spacing + first-line indent + indent
        session.app.state.word_studio.paper_action(crate::state::PaperEdit::Place(
            crate::state::WordCaret { block: 0, byte: 0 },
            false,
        ));
        session.app.state.word_studio.paper_action(crate::state::PaperEdit::Place(
            crate::state::WordCaret { block: 0, byte: 5 },
            true,
        ));
        let _ = session.app.update(Message::Word(WordMessage::SetHighlight(Some("#FEF08A".into()))));
        let _ = session.app.update(Message::Word(WordMessage::SetFontFamily(
            crate::state::WordFontFamilyOption::SimSun,
        )));
        let _ = session.app.update(Message::Word(WordMessage::SetLineSpacing(
            crate::state::WordLineSpacingOption::OneHalf,
        )));
        let _ = session.app.update(Message::Word(WordMessage::ToggleFirstLineIndent));
        let _ = session.app.update(Message::Word(WordMessage::AdjustIndent(1)));
        let _ = session.app.update(Message::Word(WordMessage::SetHeaderText("Header A".into())));
        let _ = session.app.update(Message::Word(WordMessage::SetFooterText("Footer B".into())));
        let _ = session.app.update(Message::Word(WordMessage::TogglePageNumbers));

        // Format Painter: arm from block 0 run 0, then apply to block 1
        let _ = session.app.update(Message::Word(WordMessage::ToggleFormatPainter));
        assert!(session.app.state.word_studio.format_painter.is_some());
        session.app.state.word_studio.paper_action(crate::state::PaperEdit::Place(
            crate::state::WordCaret { block: 1, byte: 0 },
            false,
        ));
        session.app.state.word_studio.paper_action(crate::state::PaperEdit::Place(
            crate::state::WordCaret { block: 1, byte: 6 },
            true,
        ));
        let _ = session.app.update(Message::Word(WordMessage::ApplyFormatPainter));
        assert!(session.app.state.word_studio.format_painter.is_none());
        assert_eq!(
            session.app.state.word_studio.document.blocks[1].runs().unwrap()[0]
                .highlight
                .as_deref(),
            Some("#FEF08A")
        );

        // Find & Replace Current
        let _ = session.app.update(Message::Word(WordMessage::FindQueryChanged("Hello".into())));
        assert_eq!(session.app.state.word_studio.find_matches().len(), 2);
        let _ = session.app.update(Message::Word(WordMessage::ReplaceTextChanged("Hi".into())));
        let _ = session.app.update(Message::Word(WordMessage::ReplaceCurrent));
        assert_eq!(session.app.state.word_studio.paper_text(0), "Hi World Hello");
        assert_eq!(session.app.state.word_studio.find_matches().len(), 1);

        // Save and verify full OOXML round-trip
        let save = session.app.update(Message::Word(WordMessage::Save));
        session.pump_task(save, Duration::from_secs(2)).await;
        let reopened = ooxml::parse(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(reopened.page.header_text.as_deref(), Some("Header A"));
        assert_eq!(reopened.page.footer_text.as_deref(), Some("Footer B"));
        assert!(reopened.page.show_page_numbers);
        assert_eq!(
            reopened.blocks[0].runs().unwrap()[0].highlight.as_deref(),
            Some("#FEF08A")
        );
        assert_eq!(
            reopened.blocks[0].runs().unwrap()[0].font_family.as_deref(),
            Some("SimSun")
        );
        let st = reopened.block_styles.get("p1").expect("p1 block_style persisted");
        assert_eq!(st.line_spacing, Some(1.5));
        assert_eq!(st.first_line_indent_chars, Some(2.0));
        assert_eq!(st.indent_level, Some(1));

        // HTML export contains header, highlight, and content
        let html = session.app.state.word_studio.to_html();
        assert!(html.contains("Header A"));
        assert!(html.contains("#FEF08A"));
        assert!(html.contains("Hi"));

        // Verify studio context exposes exact active block_id for AI
        session.app.state.word_studio.select_block(0);
        let ctx = session.app.state.active_studio_context().expect("word context");
        assert!(ctx.prompt_text.contains("当前光标块 ID：p1"), "prompt was: {}", ctx.prompt_text);

        // Simulate AI editing the file on disk and emitting document_updated via studio-actions bus
        let mut ai_doc = ooxml::parse(&std::fs::read(&path).unwrap()).unwrap();
        *ai_doc.blocks[1].runs_mut().unwrap() = vec![Run {
            text: "AI Updated Target".into(),
            ..Run::default()
        }];
        std::fs::write(&path, ooxml::export(&ai_doc).unwrap()).unwrap();
        let sync_task = session.app.update(Message::Word(WordMessage::ActionPoll(Ok(
            serde_json::json!({
                "seq": 7,
                "actions": [{
                    "action": "document_updated",
                    "params": {
                        "tool": "word__replace_block",
                        "path": path.to_string_lossy(),
                        "focus_block_id": "p2"
                    }
                }]
            }),
        ))));
        session.pump_task(sync_task, Duration::from_secs(2)).await;
        assert_eq!(session.app.state.word_studio.paper_text(1), "AI Updated Target");
        assert_eq!(session.app.state.word_studio.selected_block, Some(1));
        assert_eq!(session.app.state.word_studio.action_seq, 7);

        // Ctrl+Z Undo immediately reverts AI's live edit!
        assert!(session.app.state.word_studio.undo());
        assert_eq!(session.app.state.word_studio.paper_text(1), "Target Line");

        // Simulate word__focus_view action
        let _ = session.app.update(Message::Word(WordMessage::ActionPoll(Ok(
            serde_json::json!({
                "seq": 8,
                "actions": [{
                    "action": "focus_view",
                    "params": {
                        "path": path.to_string_lossy(),
                        "block_id": "p1",
                        "find_query": "World",
                        "zoom_pct": 115,
                        "open_inspector": true,
                        "message": "AI 已定位到段落 p1"
                    }
                }]
            }),
        ))));
        assert_eq!(session.app.state.word_studio.selected_block, Some(0));
        assert!(session.app.state.word_studio.find_open);
        assert_eq!(session.app.state.word_studio.find_query, "World");
        assert_eq!(session.app.state.word_studio.zoom_pct, 115);
        assert!(session.app.state.word_studio.inspector_open);
    });
}
