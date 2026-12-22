use crate::{QuickAgentApp, state::*, views::right_panel};
use iced::{
    Task,
    widget::{operation, scrollable::AbsoluteOffset},
};

impl QuickAgentApp {
    pub(super) fn update_preview_review(&mut self, action: NoteAction) -> Task<Message> {
        use NoteAction::*;
        let ws = self.state.active_workspace();
        let book = self.state.preview_review.ensure(&ws);
        match action {
            Work(a) => return self.review_work(a),
            Begin => {
                if book.draft.is_some() {
                    return self.notify_toast("请先保存或取消当前批注", true);
                }
                let Some(s) = self.state.preview_selection.take() else {
                    return Task::none();
                };
                if !self
                    .state
                    .active_preview_tab()
                    .is_some_and(|t| t.path == s.quote.path && !t.loading)
                {
                    return Task::none();
                }
                self.state.preview_review.ensure(&ws).begin(s);
                crate::widgets::clear_preview_highlight();
                return operation::focus("preview-comment-input");
            }
            Input(a) => {
                if let Some(d) = &mut book.draft {
                    d.input.perform(a);
                }
            }
            Cancel => {
                book.draft = None;
                book.reload();
            }
            Save => {
                let editing = book.draft.as_ref().is_some_and(|d| d.editing);
                if let Err(e) = book.save() {
                    book.error = Some(e);
                    return Task::none();
                }
                if !editing {
                    book.done = false;
                }
                book.located = None;
            }
            Reload => {
                book.reload();
                return self.sync_project(ws);
            }
            Filter(done) => book.done = done,
            Edit(id) => {
                if book.draft.is_none() {
                    book.edit(&id);
                }
                return operation::focus("preview-comment-input");
            }
            Resolve(id) => {
                if let Err(e) = book.resolve(&id) {
                    book.error = Some(e)
                }
            }
            Dismiss => {
                book.located = None;
                crate::widgets::clear_preview_highlight();
            }
            Locate(id) => {
                let Some(note) = book.note(&id) else {
                    return Task::none();
                };
                let path = note.quote.path.clone();
                let open = self.update(Message::PreviewFileAt { path, lines: None });
                let refresh = self
                    .state
                    .active_preview_tab()
                    .is_some_and(|t| !t.loading && !t.dirty && !t.saving && t.doc.is_some());
                self.state.preview_review.ensure(&ws).located = Some(id.clone());
                let task = if refresh {
                    self.update(Message::RefreshActivePreviewTab)
                } else {
                    open
                };
                return task.chain(Task::done(Message::PreviewReview(Reveal {
                    workspace: ws,
                    id,
                })));
            }
            Reveal { workspace, id } => {
                if ws != workspace
                    || book.located.as_ref() != Some(&id)
                    || self.state.inspector_tab != InspectorTab::Preview
                {
                    return Task::none();
                }
                let Some(note) = book.note(&id).cloned() else {
                    return Task::none();
                };
                let Some(tab) = self.state.active_preview_tab_mut() else {
                    return Task::none();
                };
                if tab.path != note.quote.path
                    || tab.dirty
                    || tab.loading
                    || tab.error.is_some()
                    || !tab
                        .doc
                        .as_ref()
                        .is_some_and(|doc| doc.version == note.quote.version)
                {
                    return Task::none();
                }
                match note.anchor {
                    ReviewAnchor::Lines { first, last }
                    | ReviewAnchor::Exact { first, last, .. } => {
                        tab.markdown_source = true;
                        tab.highlight_lines = Some((first, last));
                        tab.editor_viewport.set(None);
                        return operation::scroll_to(
                            right_panel::preview_code_scroll_id(),
                            AbsoluteOffset {
                                x: 0.,
                                y: first.saturating_sub(3) as f32
                                    * right_panel::PREVIEW_CODE_LINE_HEIGHT,
                            },
                        );
                    }
                    ReviewAnchor::Block { block, offset } => {
                        tab.markdown_source = false;
                        return crate::widgets::reveal_preview_block(
                            block,
                            offset,
                            note.quote.text,
                        );
                    }
                    ReviewAnchor::Pdf {
                        page,
                        block,
                        offset,
                    } => {
                        let Some(OfficePreview::Pdf {
                            page: current,
                            body,
                            ..
                        }) = &tab.office
                        else {
                            return Task::none();
                        };
                        if *current != page {
                            return self
                                .update(Message::PreviewOffice(OfficeAction::Page(page)))
                                .chain(Task::done(Message::PreviewReview(Reveal {
                                    workspace,
                                    id,
                                })));
                        }
                        if matches!(body, Some(Ok(_))) {
                            return crate::widgets::reveal_preview_block(
                                block,
                                offset,
                                note.quote.text,
                            );
                        }
                    }
                    ReviewAnchor::Cells { sheet, range } => {
                        let Some(OfficePreview::Excel(data)) = &mut tab.office else {
                            return Task::none();
                        };
                        let Some(index) = data.sheets.iter().position(|s| s.name == sheet) else {
                            return Task::none();
                        };
                        let Ok(range) = excel_editor_engine::model::Range::parse(&range) else {
                            return Task::none();
                        };
                        data.select_sheet(index);
                        data.selected = Some(range);
                        return right_panel::reveal_sheet_range(data, range.start);
                    }
                }
            }
        }
        Task::none()
    }
}
