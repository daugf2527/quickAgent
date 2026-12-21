//! Mouse, Wheel, VS Code Keyboard, Clipboard, and Iced 0.14 Over-the-spot IME event handling.

use super::{
    CODE_LEFT_PAD, CodeEditor, CodeEditorAction, FOLD_COL_W, LINE_HEIGHT, SCROLLBAR_W, TOP_INSET,
    WidgetState, char_col_to_x, gutter_width, x_to_char_col,
};
use iced::advanced::clipboard::Kind as ClipboardKind;
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::layout::Layout;
use iced::advanced::widget::Tree;
use iced::advanced::{Clipboard, Shell};
use iced::keyboard::{self, Key, key::Named};
use iced::{Event, Pixels, Point, Rectangle, Size, mouse};
use qa_editor_core::Pos;
use std::time::{Duration, Instant};

const DOUBLE_CLICK_MS: u64 = 380;

fn hit_test_pos<M>(
    editor: &CodeEditor<'_, M>,
    state: &WidgetState,
    bounds: Rectangle,
    point: Point,
) -> (Pos, bool) {
    let doc = editor.doc;
    let total_doc = doc.line_count();
    let total_vis = doc.visual_line_count();
    let gutter = gutter_width(total_doc);
    let (char_w, cjk_w) = {
        let mut c = state.cache.borrow_mut();
        c.ensure_metrics(editor.font_size)
    };
    let rel_y = (point.y - bounds.y + doc.scroll_y - TOP_INSET).max(0.0);
    let vis_line = ((rel_y / LINE_HEIGHT).floor() as usize).min(total_vis.saturating_sub(1));
    let doc_line = doc.folds().visual_to_doc(vis_line, total_doc);
    let line_str = doc.line(doc_line).unwrap_or("");
    let text_x = point.x - (bounds.x + gutter + CODE_LEFT_PAD - doc.scroll_x);
    let col = x_to_char_col(line_str, text_x, doc.indent().size, char_w, cjk_w);

    let line_end_x = char_col_to_x(
        line_str,
        line_str.chars().count(),
        doc.indent().size,
        char_w,
        cjk_w,
    );
    let clicked_fold_badge =
        doc.folds().hidden_count_at(doc_line) > 0 && text_x >= line_end_x + 4.0 && text_x <= line_end_x + 76.0;

    (Pos::new(doc_line, col), clicked_fold_badge)
}

fn primary_caret_rect<M>(editor: &CodeEditor<'_, M>, state: &WidgetState, bounds: Rectangle) -> Rectangle {
    let doc = editor.doc;
    let pos = doc.cursor_pos();
    let gutter = gutter_width(doc.line_count());
    let (char_w, cjk_w) = {
        let mut c = state.cache.borrow_mut();
        c.ensure_metrics(editor.font_size)
    };
    let vis = doc.folds().doc_to_visual(pos.line);
    let line_str = doc.line(pos.line).unwrap_or("");
    let x = bounds.x + gutter + CODE_LEFT_PAD - doc.scroll_x
        + char_col_to_x(line_str, pos.col, doc.indent().size, char_w, cjk_w);
    let y = bounds.y + TOP_INSET + vis as f32 * LINE_HEIGHT - doc.scroll_y;
    Rectangle::new(
        Point::new(x.clamp(bounds.x + gutter, bounds.x + bounds.width), y.clamp(bounds.y, bounds.y + bounds.height)),
        Size::new(2.0, LINE_HEIGHT),
    )
}

pub(super) fn handle_update<M>(
    editor: &mut CodeEditor<'_, M>,
    tree: &mut Tree,
    event: &Event,
    layout: Layout<'_>,
    cursor: mouse::Cursor,
    clipboard: &mut dyn Clipboard,
    shell: &mut Shell<'_, M>,
) {
    let bounds = layout.bounds();
    let state = tree.state.downcast_mut::<WidgetState>();
    state.last_bounds = bounds;
    let focused = editor.focused || state.is_focused;

    let emit = |shell: &mut Shell<'_, M>, action: CodeEditorAction| {
        shell.publish((editor.on_action)(action));
    };

    // Always advertise IME cursor rectangle while focused so CJK candidate window tracks caret cleanly.
    if focused && editor.editable {
        let caret = primary_caret_rect(editor, state, bounds);
        shell.request_input_method(&InputMethod::Enabled {
            cursor: caret,
            purpose: input_method::Purpose::Normal,
            preedit: state.preedit.as_ref().map(|p| p.as_ref()),
        });
    }

    match event {
        Event::Keyboard(keyboard::Event::ModifiersChanged(mods)) => {
            state.modifiers = *mods;
        }
        Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
            if cursor.is_over(bounds) {
                let (dx, dy) = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (-x * 36.0, -y * LINE_HEIGHT * 3.0),
                    mouse::ScrollDelta::Pixels { x, y } => (-*x, -*y),
                };
                emit(shell, CodeEditorAction::Scroll { dx, dy });
                shell.capture_event();
            }
        }
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
            if let Some(pt) = cursor.position_over(bounds) {
                let total_doc = editor.doc.line_count();
                let total_vis = editor.doc.visual_line_count();
                let gutter = gutter_width(total_doc);

                // Vertical scrollbar track/thumb drag
                if pt.x >= bounds.x + bounds.width - SCROLLBAR_W - 2.0 {
                    let total_h = (total_vis as f32 * LINE_HEIGHT + 2.0 * TOP_INSET).max(bounds.height);
                    let max_scroll = (total_h - bounds.height).max(0.0);
                    let ratio = ((pt.y - bounds.y) / bounds.height.max(1.0)).clamp(0.0, 1.0);
                    state.dragging_vscroll = true;
                    state.vscroll_grab_offset = 0.0;
                    emit(
                        shell,
                        CodeEditorAction::ScrollTo {
                            x: editor.doc.scroll_x,
                            y: ratio * max_scroll,
                        },
                    );
                    shell.capture_event();
                    return;
                }

                if !focused {
                    state.is_focused = true;
                    emit(shell, CodeEditorAction::Focus);
                }

                let rel_y = (pt.y - bounds.y + editor.doc.scroll_y - TOP_INSET).max(0.0);
                let vis_line = ((rel_y / LINE_HEIGHT).floor() as usize).min(total_vis.saturating_sub(1));
                let doc_line = editor.doc.folds().visual_to_doc(vis_line, total_doc);

                // Gutter click: fold chevron vs line select
                if pt.x < bounds.x + gutter {
                    if pt.x >= bounds.x + gutter - FOLD_COL_W - 2.0
                        && (editor.doc.folds().is_foldable(doc_line)
                            || editor.doc.folds().is_folded(doc_line))
                    {
                        emit(shell, CodeEditorAction::ToggleFold(doc_line));
                    } else {
                        emit(shell, CodeEditorAction::SelectLine(doc_line));
                    }
                    shell.capture_event();
                    return;
                }

                let (pos, clicked_fold_badge) = hit_test_pos(editor, state, bounds, pt);
                if clicked_fold_badge {
                    emit(shell, CodeEditorAction::ToggleFold(doc_line));
                    shell.capture_event();
                    return;
                }

                let now = Instant::now();
                let same_spot = state.last_click_pos.is_some_and(|prev| {
                    (prev.x - pt.x).abs() < 6.0 && (prev.y - pt.y).abs() < 6.0
                });
                let fast = state
                    .last_click_at
                    .is_some_and(|t| now.duration_since(t) <= Duration::from_millis(DOUBLE_CLICK_MS));
                if same_spot && fast {
                    state.click_streak = (state.click_streak % 3) + 1;
                } else {
                    state.click_streak = 1;
                }
                state.last_click_at = Some(now);
                state.last_click_pos = Some(pt);

                let mods = state.modifiers;
                if mods.alt() && !mods.command() {
                    emit(shell, CodeEditorAction::ToggleCursorAt(pos));
                } else if mods.command() && !mods.alt() && !mods.shift() {
                    emit(shell, CodeEditorAction::LspGotoDefinitionAt(pos));
                } else if mods.shift() && !mods.command() && !mods.alt() {
                    state.dragging = true;
                    emit(shell, CodeEditorAction::ExtendSelection(pos));
                } else {
                    match state.click_streak {
                        2 => emit(shell, CodeEditorAction::SelectWordAt(pos)),
                        3 => emit(shell, CodeEditorAction::SelectLine(pos.line)),
                        _ => {
                            state.dragging = true;
                            emit(shell, CodeEditorAction::SetCursor(pos));
                        }
                    }
                }
                shell.capture_event();
            } else if focused {
                state.is_focused = false;
                state.preedit = None;
                emit(shell, CodeEditorAction::Blur);
            }
        }
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
            if let Some(pt) = cursor.position_over(bounds) {
                let gutter = gutter_width(editor.doc.line_count());
                if pt.x >= bounds.x + gutter {
                    if !focused {
                        state.is_focused = true;
                        emit(shell, CodeEditorAction::Focus);
                    }
                    let (pos, _) = hit_test_pos(editor, state, bounds, pt);
                    emit(
                        shell,
                        CodeEditorAction::OpenContextMenu {
                            pos,
                            x: pt.x,
                            y: pt.y,
                        },
                    );
                    shell.capture_event();
                }
            }
        }
        Event::Mouse(mouse::Event::CursorMoved { position }) => {
            if state.dragging_vscroll {
                let total_vis = editor.doc.visual_line_count();
                let total_h = (total_vis as f32 * LINE_HEIGHT + 2.0 * TOP_INSET).max(bounds.height);
                let max_scroll = (total_h - bounds.height).max(0.0);
                let ratio = ((position.y - bounds.y) / bounds.height.max(1.0)).clamp(0.0, 1.0);
                emit(
                    shell,
                    CodeEditorAction::ScrollTo {
                        x: editor.doc.scroll_x,
                        y: ratio * max_scroll,
                    },
                );
                shell.capture_event();
                return;
            }
            if state.dragging {
                let (pos, _) = hit_test_pos(editor, state, bounds, *position);
                emit(shell, CodeEditorAction::ExtendSelection(pos));
                shell.capture_event();
                return;
            }
            if bounds.contains(*position) {
                let gutter = gutter_width(editor.doc.line_count());
                if position.x < bounds.x + gutter {
                    let rel_y = (position.y - bounds.y + editor.doc.scroll_y - TOP_INSET).max(0.0);
                    let total_vis = editor.doc.visual_line_count();
                    let vis_line = ((rel_y / LINE_HEIGHT).floor() as usize).min(total_vis.saturating_sub(1));
                    let doc_line = editor.doc.folds().visual_to_doc(vis_line, editor.doc.line_count());
                    state.hovered_gutter_line = Some(doc_line);
                } else {
                    state.hovered_gutter_line = None;
                }
            } else {
                state.hovered_gutter_line = None;
            }
        }
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
            state.dragging = false;
            state.dragging_vscroll = false;
        }
        Event::InputMethod(ime_ev) if focused && editor.editable => {
            match ime_ev {
                input_method::Event::Opened => {}
                input_method::Event::Preedit(content, selection) => {
                    if content.is_empty() {
                        state.preedit = None;
                    } else {
                        state.preedit = Some(input_method::Preedit {
                            content: content.clone(),
                            selection: selection.clone(),
                            text_size: Some(Pixels(editor.font_size)),
                        });
                    }
                    shell.request_redraw();
                }
                input_method::Event::Commit(committed) => {
                    state.preedit = None;
                    if !committed.is_empty() {
                        emit(shell, CodeEditorAction::InsertText(committed.clone()));
                    }
                }
                input_method::Event::Closed => {
                    state.preedit = None;
                    shell.request_redraw();
                }
            }
            shell.capture_event();
        }
        Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modifiers,
            text,
            ..
        }) if focused => {
            if state.preedit.is_some() {
                return;
            }
            let cmd = modifiers.command();
            let shift = modifiers.shift();
            let alt = modifiers.alt();
            let ctrl = modifiers.control();

            // Clipboard operations handled directly with Iced's `Clipboard`
            if cmd && !alt && !shift {
                if let Key::Character(c) = key.as_ref() {
                    if c.eq_ignore_ascii_case("c") {
                        let copied = editor.doc.copy_text();
                        if !copied.is_empty() {
                            clipboard.write(ClipboardKind::Standard, copied);
                        }
                        shell.capture_event();
                        return;
                    }
                    if c.eq_ignore_ascii_case("x") {
                        let copied = editor.doc.copy_text();
                        if !copied.is_empty() {
                            clipboard.write(ClipboardKind::Standard, copied);
                        }
                        if editor.editable {
                            emit(shell, CodeEditorAction::CutSelection);
                        }
                        shell.capture_event();
                        return;
                    }
                    if c.eq_ignore_ascii_case("v") {
                        if editor.editable
                            && let Some(pasted) = clipboard.read(ClipboardKind::Standard)
                            && !pasted.is_empty()
                        {
                            emit(shell, CodeEditorAction::PasteText(pasted));
                        }
                        shell.capture_event();
                        return;
                    }
                }
            }

            if let Some(action) = map_key_to_action(key, cmd, ctrl, shift, alt, text.as_deref(), editor) {
                emit(shell, action);
                shell.capture_event();
            }
        }
        _ => {}
    }
}

fn map_key_to_action<M>(
    key: &Key,
    cmd: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
    text: Option<&str>,
    editor: &CodeEditor<'_, M>,
) -> Option<CodeEditorAction> {
    use CodeEditorAction::*;
    let editable = editor.editable;

    match key.as_ref() {
        // Navigation
        Key::Named(Named::ArrowLeft) if !alt => Some(MoveHorizontal {
            dir: -1,
            word: cmd,
            selecting: shift,
        }),
        Key::Named(Named::ArrowRight) if !alt => Some(MoveHorizontal {
            dir: 1,
            word: cmd,
            selecting: shift,
        }),
        Key::Named(Named::ArrowUp) if cmd && alt => Some(AddCursorVertical(-1)),
        Key::Named(Named::ArrowDown) if cmd && alt => Some(AddCursorVertical(1)),
        Key::Named(Named::ArrowUp) if shift && alt && editable => Some(DuplicateLines { down: false }),
        Key::Named(Named::ArrowDown) if shift && alt && editable => Some(DuplicateLines { down: true }),
        Key::Named(Named::ArrowUp) if alt && editable => Some(MoveLines(-1)),
        Key::Named(Named::ArrowDown) if alt && editable => Some(MoveLines(1)),
        Key::Named(Named::ArrowUp) if !cmd => Some(MoveVertical {
            delta: -1,
            selecting: shift,
        }),
        Key::Named(Named::ArrowDown) if !cmd => Some(MoveVertical {
            delta: 1,
            selecting: shift,
        }),
        Key::Named(Named::Home) => Some(if cmd {
            MoveDocBoundary {
                to_end: false,
                selecting: shift,
            }
        } else {
            MoveHome { selecting: shift }
        }),
        Key::Named(Named::End) => Some(if cmd {
            MoveDocBoundary {
                to_end: true,
                selecting: shift,
            }
        } else {
            MoveEnd { selecting: shift }
        }),
        Key::Named(Named::PageUp) => Some(Page {
            delta: -1,
            selecting: shift,
        }),
        Key::Named(Named::PageDown) => Some(Page {
            delta: 1,
            selecting: shift,
        }),

        // Multi-cursor & Escape
        Key::Named(Named::Escape) => {
            if editor.doc.selections().is_multi() || editor.doc.selections().any_non_empty() {
                Some(CollapseCursors)
            } else {
                None
            }
        }

        // Editing primitives
        Key::Named(Named::Backspace) if editable => Some(Backspace { word: cmd }),
        Key::Named(Named::Delete) if editable => Some(DeleteForward { word: cmd }),
        Key::Named(Named::Enter) if cmd && editable => Some(InsertBlankLine { above: shift }),
        Key::Named(Named::Enter) if !alt && editable => Some(InsertNewline),
        Key::Named(Named::Tab) if !cmd && !alt && editable => Some(Indent { outdent: shift }),
        Key::Named(Named::Space) if ctrl && !shift && !alt => Some(LspTriggerCompletion),
        Key::Named(Named::Space) if !cmd && !alt && editable => Some(InsertText(" ".into())),

        // LSP & F-keys
        Key::Named(Named::F1) => Some(OpenCommandPalette),
        Key::Named(Named::F12) if shift => Some(LspFindReferences),
        Key::Named(Named::F12) => Some(LspGotoDefinition),

        // Command-modified VS Code shortcuts
        Key::Character(c) if cmd && shift && !alt => match c.to_ascii_lowercase().as_str() {
            "p" => Some(OpenCommandPalette),
            "z" if editable => Some(Redo),
            "k" if editable => Some(DeleteLines),
            "d" if editable => Some(DuplicateLines { down: true }),
            "l" => Some(SelectAllOccurrences),
            "[" => Some(FoldAtCursor),
            "]" => Some(UnfoldAtCursor),
            _ => None,
        },
        Key::Character(c) if shift && alt && !cmd => match c.to_ascii_lowercase().as_str() {
            "f" if editable => Some(LspFormatDocument),
            "a" if editable => Some(ToggleBlockComment),
            "i" => Some(AddCursorsToLineEnds),
            _ => None,
        },
        Key::Character(c) if cmd && !shift && !alt => match c.to_ascii_lowercase().as_str() {
            "a" => Some(SelectAll),
            "z" if editable => Some(Undo),
            "y" if editable => Some(Redo),
            "s" => Some(Save),
            "f" => Some(OpenFind { with_replace: false }),
            "h" => Some(OpenFind { with_replace: true }),
            "g" => Some(OpenGotoLine),
            "p" => Some(OpenQuickOpen),
            "d" => Some(SelectNextOccurrence),
            "/" if editable => Some(ToggleLineComment),
            "\\" => Some(ToggleSplitView),
            "l" => Some(AskAiAboutSelection),
            _ => None,
        },

        // Regular printable character input
        _ if !cmd && !alt && editable => {
            let s = text?;
            if s.is_empty() || s.chars().all(|c| c.is_control()) {
                return None;
            }
            Some(InsertText(s.to_owned()))
        }
        _ => None,
    }
}
