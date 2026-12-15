use super::plan_and_media::approval_tool_label;
use crate::icons::{UiIcon, ui_icon};
use crate::kernel::{PendingApproval, strip_verbatim_prefix};
use crate::state::{AppRuntime, ApprovalKey, Message, PermissionTarget};
use crate::theme::*;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font};
use iced::widget::{button, column, container, opaque, row, space, text};
use iced::{Alignment, Color, Element, Length};

fn approval_details(ap: &PendingApproval) -> String {
    if ap.outside_paths.is_empty() {
        return ap.summary.clone();
    }
    // Arguments may be truncated, relative, or name the source of a copy, not its target.
    let paths = ap.outside_paths.iter().map(|path| strip_verbatim_prefix(path)).collect::<Vec<_>>();
    let mut details = paths.join("\n");
    if ap.unsandboxed && !ap.summary.is_empty() {
        details.push_str(&format!("\n\n命令：{}", ap.summary));
    }
    details
}

pub(super) fn approval_card<'a>(
    ap: &PendingApproval, key: ApprovalKey, target: PermissionTarget, p: Palette, popup: bool,
) -> Element<'a, Message> {
    let ink = rgba(p.ink_1);
    let coral = rgba(p.coral);
    let label = if ap.outside_paths.is_empty() {
        approval_tool_label(&ap.tool)
    } else if ap.outside_write {
        "工作区外写入 / 执行"
    } else {
        "工作区外读取"
    };
    let mut header = row![
        ui_icon(UiIcon::ShieldAsk, 17.0, coral),
        column![
            text(format!("需要确认 · {label}"))
                .size(14.0).font(bold_font()).shaping(text::Shaping::Advanced).color(ink),
            text(ap.tool.clone()).size(11.0).font(mono_font()).color(rgba(p.ink_3)),
        ].width(Length::Fill),
    ].spacing(10).align_y(Alignment::Center);
    if popup {
        header = header.push(button(text("稍后处理").size(12.0).shaping(text::Shaping::Advanced))
            .style(ghost_button(rgba(p.ink_2), ink))
            .on_press(Message::DismissApproval(key.clone())));
    }
    let decide = |scope: &str| Message::DecideApproval(target, key.clone(), scope.into());
    let secondary = |title: &'static str, scope: &str, color: Color| {
        button(text(title).size(12.0).font(semibold_font()).shaping(text::Shaping::Advanced).color(color))
            .padding([7, 13])
            .style(flat_button(p.bg_paper, p.bg_tint_hover, color, capsule_cut_radius()))
            .on_press(decide(scope))
    };
    let mut actions = row![leaf_primary_btn("允许这一次", p, decide("once"))]
        .spacing(8).align_y(Alignment::Center);
    if !ap.once_only {
        actions = actions.push(secondary("本会话允许", "session", ink));
        if ap.allow_project {
            actions = actions.push(secondary("该项目允许", "project", rgba(p.brand_deep)));
        }
    }
    if target == PermissionTarget::Main {
        actions = actions.push(space::horizontal());
    }
    actions = actions.push(secondary("拒绝", "deny", coral));
    let actions: Element<'a, Message> = if target == PermissionTarget::Main {
        actions.into()
    } else {
        paper_scroll_x(actions, p).width(Length::Fill).into()
    };
    let details = text(approval_details(ap)).size(12.5).font(mono_font())
        .shaping(text::Shaping::Advanced).color(ink).width(Length::Fill);
    let details: Element<'a, Message> = if popup {
        container(paper_scroll(details, p)).max_height(280.0).into()
    } else {
        details.into()
    };
    container(column![
        header,
        container(details).padding([8, 12]).width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
        actions,
    ].spacing(10))
        .padding([14, 16]).width(Length::Fill)
        .style(move |_| flat_surface(p.coral_soft, 18.0.into())).into()
}

pub fn view_outside_approval(app: &AppRuntime, p: Palette) -> Option<Element<'_, Message>> {
    let (key, ap) = app.outside_approval()?;
    let card = approval_card(ap, key, PermissionTarget::Main, p, true);
    Some(opaque(container(container(card).max_width(540.0))
        .padding(16).width(Length::Fill).height(Length::Fill)
        .align_x(Alignment::Center).align_y(Alignment::Center)
        .style(|_| flat_surface(Color::from_rgba8(14, 24, 21, 0.36), 0.0.into()))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::QuickAgentApp;
    use crate::kernel::{AgentEventItem, TaskItem, extract_pending_approvals};
    use crate::state::{ActiveDock, ModalKind};
    use serde_json::json;

    fn request(seq: i64) -> AgentEventItem {
        AgentEventItem {
            seq, time: 0, event_type: "approval/request".into(),
            data: json!({
                "call_id": "copy", "tool": "copy_path", "outside_write": true,
                "arguments": "{\"path\":\"source.txt\"}",
                "outside_paths": [r"\\?\D:\out\目标.txt", "/outside/other"]
            }),
        }
    }

    #[test]
    fn outside_approval_shows_all_real_targets_after_prior_decision() {
        let events = [request(1), AgentEventItem {
            seq: 2, event_type: "approval/decision".into(), time: 0, data: json!({"call_id":"copy"}),
        }, request(3)];
        assert!(extract_pending_approvals(&events[..2]).is_empty());
        let pending = extract_pending_approvals(&events);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].seq, 3);
        assert_eq!(approval_details(&pending[0]), "D:\\out\\目标.txt\n/outside/other");
    }

    #[test]
    fn outside_approval_is_scoped_dismissible_and_retryable() {
        let mut app = QuickAgentApp::boot_headless(iced::Size::new(1280.0, 800.0), 1.0);
        app.state.hero_mode = false;
        app.state.active_task_id = Some("a".into());
        app.state.tasks = vec![TaskItem {
            task_id: "a".into(), status: "running".into(), ..Default::default()
        }];
        app.state.cached_approvals = extract_pending_approvals(&[request(1)]);
        app.state.active_dock = ActiveDock::Git;
        assert!(app.state.outside_approval().is_none());
        app.state.active_dock = ActiveDock::Home;
        app.state.active_modal = Some(ModalKind::Settings);
        assert!(app.state.outside_approval().is_none());
        app.state.active_modal = None;
        let key = app.state.outside_approval().unwrap().0;
        app.state.submitted_approvals.insert(key.clone());
        assert!(app.state.outside_approval().is_none());
        let _ = app.update(Message::ApprovalSubmitted(key.clone(), Err("offline".into())));
        assert!(app.state.outside_approval().is_some());
        let _ = app.update(Message::DismissApproval(key.clone()));
        app.state.cached_approvals = extract_pending_approvals(&[request(1)]);
        assert!(app.state.outside_approval().is_none());
        assert!(app.state.pending_approval(PermissionTarget::Main, &key).is_some());
        app.state.active_task_id = Some("b".into());
        app.state.tasks[0].task_id = "b".into();
        assert!(app.state.pending_approval(PermissionTarget::Main, &key).is_none());
        assert!(app.state.outside_approval().is_some());
        app.state.cached_approvals[0].outside_paths.clear();
        assert!(app.state.outside_approval().is_none());
    }
}
