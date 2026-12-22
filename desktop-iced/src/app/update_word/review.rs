use super::*;
use iced::widget::operation;
impl QuickAgentApp {
    pub(super) fn update_word_review(&mut self, action: ReviewAction) -> Task<Message> {
        use ReviewAction::*;
        let w = &mut self.state.word_studio;
        let result = match action {
            Toggle => {
                w.review.open = !w.review.open;
                if w.review.open {
                    w.inspector_open = false;
                }
                return Task::none();
            }
            Begin(edit) => match w.begin_review(edit) {
                Ok(()) => {
                    w.inspector_open = false;
                    return operation::focus("word-review-input");
                }
                Err(err) => Err(err),
            },
            Input(a) => {
                if let Some(d) = &mut w.review.draft {
                    d.input.perform(a);
                }
                return Task::none();
            }
            Cancel => {
                w.review.draft = None;
                w.review.error = None;
                w.review.open = false;
                return Task::none();
            }
            Submit => w.submit_review().map(|edit| {
                w.notice = Some(
                    if edit {
                        "已应用修改，尚未保存正文"
                    } else {
                        "已保存本机批注"
                    }
                    .into(),
                );
            }),
            Ask => {
                let selected = w.paper_selected_text();
                if w.loading || w.selected_cell.is_some() || selected.trim().is_empty() {
                    return self.notify_toast("请选择正文", true);
                }
                let name = w
                    .file_path
                    .as_deref()
                    .and_then(|p| Path::new(p).file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or(&w.document.title);
                let excerpt = format!(
                    "引用《{name}》第 {} 段起的选文：\n{}\n\n请只讨论这段选文，不修改文件。",
                    w.paper.range().start.block + 1,
                    selected
                );
                let draft = &self.state.code_chat.draft;
                self.state.set_code_chat_draft(if draft.is_empty() {
                    excerpt
                } else {
                    format!("{draft}\n\n{excerpt}")
                });
                self.state.code_chat.open = true;
                return self.notify_toast("选文已加入 AI 草稿，尚未发送", false);
            }
            Lookup => {
                let query = w.paper_selected_text();
                if !query.trim().is_empty() {
                    w.find_query = query;
                    w.find_open = true;
                }
                return Task::none();
            }
            ShowDone(done) => {
                w.review.done = done;
                return Task::none();
            }
            Resolve(i) => w.review.resolve(i),
            Locate(i) => match w.locate_review(i) {
                Ok(()) => return operation::focus("word-paper-editor"),
                Err(e) => Err(e),
            },
        };
        if let Err(e) = result {
            w.review.open = true;
            w.inspector_open = false;
            w.review.error = Some(e)
        }
        Task::none()
    }
}
