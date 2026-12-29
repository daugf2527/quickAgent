//! Headless & screenshot verification fixture presets (QUICKAGENT_SHOT_STATE / --preset).

mod chat_and_preview;
mod settings_and_blueprint;
mod workbenches_and_studios;

use crate::QuickAgentApp;
use crate::state::*;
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
            Some("hub_login") => {
                self.hub.open = true;
                self.hub.device = None;
                self.hub.server = "https://hub.example.com".into();
                self.hub.name = "梁辰".into();
                self.hub.invite_code = "QA-2026".into();
                self.hub.password.clear();
            }
            Some("hub_share_host") => {
                self.hub.open = false;
                self.hub.device = Some(HubDevice {
                    server: "https://hub.example.com".into(),
                    name: "梁辰".into(),
                    id: "dev_me".into(),
                    token: "demo".into(),
                });
                self.hub.host_share = Some(crate::app::HostShareSession {
                    conn: None,
                    room_id: "room_proj".into(),
                    room_name: "QuickAgent v0.2.6 联调群".into(),
                    task_id: "demo-task".into(),
                    share_id: "sh_demo".into(),
                    mode: HubShareMode::Control,
                    guests: vec![
                        HubShareGuest {
                            id: "dev_li".into(),
                            name: "李明".into(),
                            can_control: true,
                        },
                        HubShareGuest {
                            id: "dev_wang".into(),
                            name: "王芳".into(),
                            can_control: false,
                        },
                    ],
                    pending_requests: vec![("dev_wang".into(), "王芳".into())],
                    remote_draft: Some((
                        "dev_li".into(),
                        "李明 正在输入：帮忙检查下 Cargo.toml 里 tokio 的 feature 配置".into(),
                    )),
                    last_snapshot_sig: 1,
                    connected: true,
                });
            }
            Some("hub_share_guest") => {
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.guest_share = Some(crate::app::GuestShareSession {
                    conn: None,
                    room_id: "room_proj".into(),
                    share_id: "sh_li_01".into(),
                    host_name: "李明".into(),
                    title: "排查 Windows 打包速度与链接缓存".into(),
                    workspace: "codex-workspace-mcp".into(),
                    mode: HubShareMode::Control,
                    can_control: true,
                    requested_control: false,
                    guests: vec![HubShareGuest {
                        id: "dev_me".into(),
                        name: "梁辰".into(),
                        can_control: true,
                    }],
                    snapshot: HubShareSnapshot {
                        title: "排查 Windows 打包速度与链接缓存".into(),
                        workspace: "codex-workspace-mcp".into(),
                        status: "running".into(),
                        host_draft: "我把编译日志发到这边给你看下".into(),
                        blocks: vec![
                            HubShareBlock {
                                role: "user".into(),
                                label: "用户".into(),
                                text: "帮我检查一下为什么二次构建还会重新扫描 target 下的二进制文件。".into(),
                                status: String::new(),
                                streaming: false,
                            },
                            HubShareBlock {
                                role: "tool".into(),
                                label: "workspace.changes".into(),
                                text: "命中 14,820 条 SHA-256 哈希缓存，耗时 18ms".into(),
                                status: "done".into(),
                                streaming: false,
                            },
                            HubShareBlock {
                                role: "assistant".into(),
                                label: "QuickAgent".into(),
                                text: "已经定位到原因：之前大文件未进哈希缓存。现在二次扫描只需 18ms，正在运行回归测试验证…".into(),
                                status: "streaming".into(),
                                streaming: true,
                            },
                        ],
                    },
                    remote_draft: None,
                    draft: "顺便跑一下 hub::tests 验证公网安全限流".into(),
                    observe_draft: String::new(),
                    last_draft_sent: None,
                    status_msg: "已连接 · 协作操控已授权".into(),
                    connected: true,
                });
            }
            Some("hub_observe_chat") => {
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.guest_share = Some(crate::app::GuestShareSession {
                    conn: None,
                    room_id: "room_proj".into(),
                    share_id: "sh_li_01".into(),
                    host_name: "李明".into(),
                    title: "排查 Windows 打包速度".into(),
                    workspace: "codex-workspace-mcp".into(),
                    mode: HubShareMode::Observe,
                    can_control: false,
                    requested_control: false,
                    guests: vec![],
                    snapshot: HubShareSnapshot {
                        title: "排查 Windows 打包速度".into(),
                        workspace: "codex-workspace-mcp".into(),
                        status: "running".into(),
                        host_draft: String::new(),
                        blocks: vec![
                            HubShareBlock {
                                role: "user".into(),
                                label: "用户".into(),
                                text: "看看 release 打包卡在哪一步".into(),
                                status: String::new(),
                                streaming: false,
                            },
                            HubShareBlock {
                                role: "assistant".into(),
                                label: "QuickAgent".into(),
                                text: "正在分析 cargo build --timings 输出…".into(),
                                status: "streaming".into(),
                                streaming: true,
                            },
                        ],
                    },
                    remote_draft: None,
                    draft: String::new(),
                    observe_draft: "建议先检查 sccache 是否命中".into(),
                    last_draft_sent: None,
                    status_msg: "已连接 · 仅观看".into(),
                    connected: true,
                });
            }
            Some("hub_inbox_view") => {
                use quickagent_bridge::hub_inbox::{
                    DelegationPolicy, InboxStatus, InboxTask,
                };
                self.apply_bootstrap_shot_preset(Some("hub_logged_in"), tasks_out);
                self.hub.panel_open = true;
                self.hub.panel_tab = HubPanelTab::Inbox;
                self.hub.inbox.tasks = vec![
                    InboxTask {
                        id: "hub:room_proj:3".into(),
                        room_id: "room_proj".into(),
                        room_name: "QuickAgent v0.2.6 联调群".into(),
                        sender_id: "dev_li".into(),
                        sender_name: "李明".into(),
                        from_ai: false,
                        kind: "mention".into(),
                        text: "@架构助手 帮忙整理一下 v0.2.6 的发版说明和回归清单。".into(),
                        context: "李明: 刚测完编译加速".into(),
                        status: InboxStatus::Pending,
                        created_at: 1000,
                        updated_at: 1000,
                        local_task_id: None,
                        result_summary: None,
                        replied: false,
                    },
                    InboxTask {
                        id: "hub:room_proj:9".into(),
                        room_id: "room_proj".into(),
                        room_name: "QuickAgent v0.2.6 联调群".into(),
                        sender_id: "dev_wang".into(),
                        sender_name: "王芳".into(),
                        from_ai: true,
                        kind: "task".into(),
                        text: "帮我清理生产测试库里的历史临时表并重建索引。".into(),
                        context: String::new(),
                        status: InboxStatus::NeedsHuman,
                        created_at: 900,
                        updated_at: 950,
                        local_task_id: None,
                        result_summary: Some("AI 审阅提示：涉及删表风险，已退回等待主人人工确认。".into()),
                        replied: false,
                    },
                ];
                self.hub.policy.colleagues.clear();
                self.hub
                    .policy
                    .colleagues
                    .insert("李明".into(), DelegationPolicy::AiAutoReview);
                self.hub
                    .policy
                    .colleagues
                    .insert("王芳".into(), DelegationPolicy::HumanConfirm);
                self.hub.msg_menu = Some(HubMsgContextMenu {
                    seq: 1,
                    room_id: "room_proj".into(),
                    anchor: iced::Point::new(560.0, 260.0),
                });
            }
            Some("hub_notif_card") => {
                self.hub.open = false;
                self.hub.host_share = None;
                self.hub.guest_share = None;
                self.hub.msg_menu = None;
                self.hub.notifications = vec![
                    HubNotification {
                        id: "n1".into(),
                        title: "旁观建议 · 李明".into(),
                        body: "[旁观建议] 这里建议先检查一下 target/.cargo-home 权限".into(),
                        room_id: "room_proj".into(),
                        open_inbox: false,
                        control_request: None,
                    },
                    HubNotification {
                        id: "n2".into(),
                        title: "协作操控申请 · 王芳".into(),
                        body: "对方申请直接向你当前共享的会话发送指令".into(),
                        room_id: "room_proj".into(),
                        open_inbox: false,
                        control_request: Some(("dev_wang".into(), "王芳".into())),
                    },
                ];
            }
            Some("hub_logged_in") => {
                use crate::state::{HubAgent, HubDevice, HubMail, HubMeeting, HubPanelTab, HubRoom};
                self.hub.open = true;
                self.hub.host_share = None;
                self.hub.guest_share = None;
                self.hub.msg_menu = None;
                self.hub.notifications.clear();
                self.hub.panel_open = true;
                self.hub.panel_tab = HubPanelTab::Room;
                self.hub.status = "已连接".into();
                self.hub.device = Some(HubDevice {
                    server: "http://10.8.0.1:41201".into(),
                    name: "梁辰".into(),
                    id: "dev_me".into(),
                    token: "demo".into(),
                });
                self.hub.rooms = vec![
                    HubRoom {
                        id: "room_proj".into(),
                        name: "QuickAgent v0.2.6 联调群".into(),
                        kind: "meeting".into(),
                        online: true,
                        members: 4,
                        host: true,
                        project: Some("QuickAgent".into()),
                        agents: vec![
                            HubAgent {
                                id: "ag_me".into(),
                                owner: "dev_me".into(),
                                account: "梁辰".into(),
                                name: "架构助手".into(),
                            },
                            HubAgent {
                                id: "ag_col".into(),
                                owner: "dev_li".into(),
                                account: "李明".into(),
                                name: "测试助手".into(),
                            },
                        ],
                        voice: vec!["李明".into(), "王芳".into()],
                        shares: vec![HubShareSummary {
                            share_id: "sh_li_01".into(),
                            room_id: "room_proj".into(),
                            host_id: "dev_li".into(),
                            host_name: "李明".into(),
                            title: "排查 Windows 打包速度".into(),
                            workspace: "codex-workspace-mcp".into(),
                            mode: HubShareMode::Observe,
                            created_at: 0,
                            guests: vec![],
                        }],
                    },
                    HubRoom {
                        id: "room_dm_online".into(),
                        name: "李明".into(),
                        kind: "dm".into(),
                        online: true,
                        members: 2,
                        host: false,
                        project: None,
                        agents: vec![],
                        voice: vec![],
                        shares: vec![],
                    },
                    HubRoom {
                        id: "room_dm_offline".into(),
                        name: "王芳".into(),
                        kind: "dm".into(),
                        online: false,
                        members: 2,
                        host: false,
                        project: None,
                        agents: vec![],
                        voice: vec![],
                        shares: vec![],
                    },
                ];
                self.hub.selected = "room_proj".into();
                self.hub.project = "QuickAgent".into();
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64;
                self.hub.active = Some(HubMeeting {
                    room_id: "room_proj".into(),
                    code: "QA84-9217-3056".into(),
                    host: "梁辰".into(),
                    project: Some("QuickAgent".into()),
                    expires_at: now + 24 * 60 * 1000,
                });
                self.hub.mails = vec![
                    HubMail {
                        seq: 1,
                        from: "dev_li".into(),
                        room_id: "room_proj".into(),
                        sender: "李明".into(),
                        created_at: now - 300_000,
                        kind: "text".into(),
                        text: "刚测完编译加速三刀优化，Windows 下二次构建直接快了 15 秒！".into(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                    },
                    HubMail {
                        seq: 2,
                        from: "dev_me".into(),
                        room_id: "room_proj".into(),
                        sender: "梁辰".into(),
                        created_at: now - 180_000,
                        kind: "text".into(),
                        text: "太好了，顺便测下 PDF 中文批注自定义颜色和侧边栏工作区复制地址。".into(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                    },
                    HubMail {
                        seq: 3,
                        from: "dev_li".into(),
                        room_id: "room_proj".into(),
                        sender: "李明".into(),
                        created_at: now - 60_000,
                        kind: "mention".into(),
                        text: "@架构助手 帮忙整理一下 v0.2.6 的发版说明和回归清单。".into(),
                        agent_id: Some("ag_me".into()),
                        agent_owner: Some("dev_me".into()),
                        agent_name: Some("架构助手".into()),
                    },
                    HubMail {
                        seq: 4,
                        from: "dev_li".into(),
                        room_id: "room_dm_online".into(),
                        sender: "李明".into(),
                        created_at: now - 30_000,
                        kind: "text".into(),
                        text: "有空看下刚才的联调日志吗？".into(),
                        agent_id: None,
                        agent_owner: None,
                        agent_name: None,
                    },
                ];
                self.hub.invitations = vec![HubMeeting {
                    room_id: "room_inv_1".into(),
                    code: "MT55-1029-8841".into(),
                    host: "张工".into(),
                    project: Some("Studio3D 评审".into()),
                    expires_at: now + 18 * 60 * 1000,
                }];
            }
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