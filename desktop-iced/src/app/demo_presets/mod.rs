//! Headless & screenshot verification fixture presets (QUICKAGENT_SHOT_STATE / --preset).

mod chat_and_preview;
mod settings_and_blueprint;
mod workbenches_and_studios;

use crate::QuickAgentApp;
use crate::state::Message;
use iced::Task;

impl QuickAgentApp {
    pub(super) fn apply_bootstrap_shot_preset(
        &mut self,
        shot_state: Option<&str>,
        tasks_out: &mut Vec<Task<Message>>,
    ) {
        if self.try_apply_chat_and_preview_preset(shot_state, tasks_out)
            || self.try_apply_settings_and_blueprint_preset(shot_state, tasks_out)
            || self.try_apply_workbenches_and_studios_preset(shot_state, tasks_out)
        {
            return;
        }
        match shot_state {
                    _ => {
                        if self.state.active_task_id.is_none() {
                            if let Some(first) = self.state.tasks.iter().find(|t| !t.archived) {
                                let id = first.task_id.clone();
                                tasks_out.push(self.update(Message::SelectTask(id)));
                            }
                        }
                    }
                }
    }
}