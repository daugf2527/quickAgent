use crate::{QuickAgentApp, state::*};
use iced::{
    Task,
    widget::{operation, scrollable},
};
use std::sync::Arc;

impl QuickAgentApp {
    pub(super) fn update_office_preview(&mut self, action: OfficeAction) -> Task<Message> {
        use OfficeAction::*;
        if let Read { doc, page, result } = action {
            // A late result belongs to the tab that requested it, even after switching files.
            for tab in &mut self.state.open_preview_tabs {
                if let Some(OfficePreview::Pdf {
                    doc: open,
                    page: current,
                    body,
                    ..
                }) = &mut tab.office
                    && Arc::ptr_eq(open, &doc)
                    && *current == page
                {
                    *body = Some(result);
                    break;
                }
            }
            return Task::none();
        }
        if matches!(action, Page(_) | Sheet(_) | Start(_)) {
            self.state.preview_selection = None;
            crate::widgets::clear_preview_highlight();
        }
        let Some(office) = self
            .state
            .active_preview_tab_mut()
            .and_then(|t| t.office.as_mut())
        else {
            return Task::none();
        };
        match (office, action) {
            (
                OfficePreview::Pdf {
                    doc,
                    count,
                    page,
                    body,
                },
                Page(next),
            ) if (1..=*count).contains(&next) && *page != next => {
                *page = next;
                *body = None;
                let doc = doc.clone();
                let read = doc.clone();
                return Task::perform(
                    async move {
                        let result = tokio::task::spawn_blocking(move || pdf_page(&read, next))
                            .await
                            .unwrap_or_else(|err| Err(err.to_string()));
                        Message::PreviewOffice(Read {
                            doc,
                            page: next,
                            result,
                        })
                    },
                    |msg| msg,
                );
            }
            (OfficePreview::Excel(data), Sheet(index)) => {
                data.select_sheet(index);
                return Task::batch(
                    ["preview-sheet-x", "preview-sheet-y"]
                        .map(|id| operation::snap_to(id, scrollable::RelativeOffset::START)),
                );
            }
            (OfficePreview::Excel(data), Start(c)) => {
                data.anchor = Some(c);
                data.extend(c);
            }
            (OfficePreview::Excel(data), Extend(c)) => data.extend(c),
            (OfficePreview::Excel(data), CancelDrag) => data.anchor = None,
            _ => {}
        }
        Task::none()
    }
}
