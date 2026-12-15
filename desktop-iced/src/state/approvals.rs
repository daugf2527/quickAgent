use super::*;

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct ApprovalKey {
    pub task_id: String,
    pub call_id: String,
    seq: i64,
}

impl ApprovalKey {
    pub fn new(task_id: &str, ap: &PendingApproval) -> Self {
        Self { task_id: task_id.into(), call_id: ap.call_id.clone(), seq: ap.seq }
    }
}

impl AppRuntime {
    pub fn pending_approval(&self, target: PermissionTarget, key: &ApprovalKey) -> Option<&PendingApproval> {
        if self.permission_task(target)? != key.task_id {
            return None;
        }
        let approvals = match target {
            PermissionTarget::Main => &self.cached_approvals,
            PermissionTarget::CodeChat => &self.code_chat.evidence.approvals,
        };
        approvals.iter().find(|ap| ap.call_id == key.call_id && ap.seq == key.seq)
    }

    /// Derive the dialog from live evidence, never enqueue a modal from a background poll.
    pub fn outside_approval(&self) -> Option<(ApprovalKey, &PendingApproval)> {
        let task = self.active_task()?;
        if self.active_dock != ActiveDock::Home || self.chat_sub_view != ChatSubView::Transcript
            || self.hero_mode || self.loading_task || self.select_mode
            || !(task.awaiting_approval || self.is_active_running())
            || self.active_modal.is_some() || self.confirm_dialog.is_some() || self.rename_dialog.is_some()
            || self.model_picker.target.is_some() || self.editor.quick_open_visible
            || self.lightbox.is_some() || self.risk_confirm_target.is_some() || self.ssh.server_modal.is_some()
        {
            return None;
        }
        self.cached_approvals.iter().find_map(|ap| {
            if ap.outside_paths.is_empty() { return None; }
            let key = ApprovalKey::new(&task.task_id, ap);
            (!self.dismissed_approvals.contains(&key) && !self.submitted_approvals.contains(&key))
                .then_some((key, ap))
        })
    }
}
