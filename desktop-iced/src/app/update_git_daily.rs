//! Git workbench and Daily Report workbench update handlers and helpers.

use crate::QuickAgentApp;
use crate::kernel::*;
use crate::state::*;
use iced::widget::text_editor;
use iced::Task;
use serde_json::json;

impl QuickAgentApp {
    pub(super) fn update_git_daily(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::SelectGitTab(t) => {
                self.state.git.tab = Some(t);
                Task::none()
            }
            Message::LoadGit => {
                let ws = self.state.active_workspace();
                let git = &mut self.state.git;
                if git.workspace != ws {
                    git.workspace.clone_from(&ws);
                    git.snapshot = None;
                    git.repo_files.clear();
                    git.close_diff();
                    git.selected_commit = None;
                }
                git.loading = true;
                let source = ws.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let snap = read_git_snapshot(&ws);
                            let files = list_repo_files(&ws, 20_000);
                            (snap, files)
                        })
                        .await
                        .unwrap_or_else(|_| (GitSnapshot::default(), Vec::new()))
                    },
                    move |(snap, files)| Message::GitLoaded(source.clone(), snap, files),
                )
            }
            Message::GitLoaded(ws, snap, files) => {
                if self.state.git.workspace != ws || self.state.active_workspace() != ws {
                    return Task::none();
                }
                self.state.git.loading = false;
                self.state.git.snapshot = Some(snap);
                self.state.git.repo_files = files;
                Task::none()
            }
            Message::GitFilterChanged(v) => {
                self.state.git.filter = v;
                Task::none()
            }
            Message::GitCommitMsgChanged(v) => {
                self.state.git.commit_message = v;
                Task::none()
            }
            Message::GitStageFile(path) => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_stage_file(&ws, &path)
                                .map(|_| format!("已暂存 {path}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitUnstageFile(path) => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_unstage_file(&ws, &path)
                                .map(|_| format!("已取消暂存 {path}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitStageAll => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_stage_all(&ws)
                                .map(|_| "已全部暂存".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitCommitSubmit => {
                let msg = self.state.git.commit_message.trim().to_string();
                if msg.is_empty() {
                    return self.notify_toast("请输入提交说明", true);
                }
                self.state.git.commit_message.clear();
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_commit(&ws, &msg).map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitCheckout(branch) => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            git_checkout_branch(&ws, &branch)
                                .map(|_| format!("已切换分支：{branch}"))
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::GitOpDone,
                )
            }
            Message::GitFetch => self.run_git_op(|ws| git_fetch(&ws)),
            Message::GitPull => self.run_git_op(|ws| git_pull(&ws)),
            Message::GitPush => self.run_git_op(|ws| git_push(&ws)),
            Message::GitStashPush => self.run_git_op(|ws| git_stash_push(&ws, "QuickAgent stash")),
            Message::GitStashApply(r) => self.run_git_op(move |ws| git_stash_apply(&ws, &r)),
            Message::GitStashPop(r) => self.run_git_op(move |ws| git_stash_pop(&ws, &r)),
            Message::GitStashDrop(r) => self.run_git_op(move |ws| git_stash_drop(&ws, &r)),
            Message::GitResizeChanges(event) => {
                self.state.git_changes_stack.resize(event.split, event.ratio);
                Task::none()
            }
            Message::GitCloseDiff => {
                self.state.git.close_diff();
                Task::none()
            }
            Message::GitSelectCommit(hash) => {
                self.state.git.close_diff();
                self.state.git.selected_commit = None;
                let revision = self.state.git.selection_revision;
                let ws = self.state.active_workspace();
                let source = ws.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            read_git_commit_detail(&ws, &hash).map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    move |result| Message::GitCommitDetailLoaded(revision, source.clone(), result),
                )
            }
            Message::GitCommitDetailLoaded(revision, ws, result) => {
                if revision != self.state.git.selection_revision || ws != self.state.active_workspace() {
                    return Task::none();
                }
                match result {
                    Ok(detail) => {
                        self.state.git.selected_commit = Some(detail);
                        Task::none()
                    }
                    Err(error) => self.notify_toast(error, true),
                }
            }
            Message::GitSelectWorkingDiff(path, staged) => {
                self.state.git.selected_commit = None;
                self.load_git_diff(path, move |ws, path| read_git_file_diff_scoped(ws, path, staged))
            }
            Message::GitSelectCommitFile(path) => {
                let Some(detail) = &self.state.git.selected_commit else {
                    return Task::none();
                };
                let hash = detail.hash.clone();
                self.load_git_diff(path, move |ws, path| read_git_commit_file_diff(ws, &hash, path))
            }
            Message::GitDiffLoaded(revision, ws, diff) => {
                if revision == self.state.git.selection_revision && ws == self.state.active_workspace() {
                    self.state.git.active_diff_text = diff;
                }
                Task::none()
            }
            Message::GitSelectRepoFile(path) => {
                let norm_path = strip_verbatim_prefix(&path).replace('\\', "/");
                let ws = self.state.active_workspace();
                match classify_file_open_kind(&norm_path) {
                    FileOpenKind::Plugin { slot_id } => {
                        return self.update(Message::OpenOfficeInWebEditor {
                            path: norm_path,
                            slot_id: slot_id.to_string(),
                        });
                    }
                    FileOpenKind::Image { is_svg } => {
                        self.state.git.tab = Some(GitTab::Files);
                        self.state.git.active_file_path = norm_path.clone();
                        self.state.git.active_file_text.clear();
                        self.state.git.active_file_editor = iced::widget::text_editor::Content::new();
                        self.state.git.active_file_version.clear();
                        self.state.git.active_file_dirty = false;
                        self.state.git.active_file_saving = false;
                        self.state.git.active_file_image =
                            resolve_preview_image_path(Some(&ws), &norm_path);
                        self.state.git.active_file_is_svg = is_svg;
                        return Task::none();
                    }
                    FileOpenKind::Code { .. } => {}
                }

                self.state.git.tab = Some(GitTab::Files);
                self.state.git.active_file_path = norm_path.clone();
                self.state.git.active_file_image = None;
                self.state.git.active_file_is_svg = false;
                self.state.git.active_file_dirty = false;
                self.state.git.active_file_saving = false;
                let client_opt = self.state.client.clone();
                let tid_opt = self.state.active_task_id.clone();
                Task::perform(
                    async move {
                        let p_clone = norm_path.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            if let (Some(client), Some(tid)) = (client_opt, tid_opt.as_deref()) {
                                client
                                    .read_workspace_doc(tid, &p_clone)
                                    .map_err(|e| format!("{e:#}"))
                            } else {
                                let content = read_repo_file_text(&ws, &p_clone);
                                Ok(WorkspaceDoc {
                                    path: p_clone,
                                    version: String::new(),
                                    bytes: content.len(),
                                    line_ending: "lf".into(),
                                    truncated: false,
                                    binary: false,
                                    editable: true,
                                    text: content,
                                })
                            }
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        (norm_path, res)
                    },
                    |(p, r)| Message::GitRepoFileLoaded(p, r),
                )
            }
            Message::GitRepoFileLoaded(path, res) => {
                self.state.git.active_file_path = path;
                match res {
                    Ok(doc) => {
                        self.state.git.active_file_text = doc.text.clone();
                        self.state.git.active_file_editor =
                            iced::widget::text_editor::Content::with_text(&doc.text);
                        self.state.git.active_file_version = doc.version;
                        self.state.git.active_file_dirty = false;
                        self.state.git.active_file_saving = false;
                        Task::none()
                    }
                    Err(err) => {
                        self.state.git.active_file_text = err.clone();
                        self.state.git.active_file_editor =
                            iced::widget::text_editor::Content::with_text(&err);
                        self.state.git.active_file_dirty = false;
                        self.notify_toast(format!("读取文件失败：{err}"), true)
                    }
                }
            }
            Message::GitEditorAction(action) => {
                let is_edit = action.is_edit();
                self.state.git.active_file_editor.perform(action);
                if is_edit {
                    self.state.git.active_file_dirty = true;
                }
                Task::none()
            }
            Message::GitSaveActiveFile => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接，无法保存文件", true);
                };
                if self.state.git.active_file_path.is_empty()
                    || self.state.git.active_file_image.is_some()
                    || self.state.git.active_file_saving
                {
                    return Task::none();
                }
                let ws = self.state.active_workspace();
                let path = self.state.git.active_file_path.clone();
                let base_ver = self.state.git.active_file_version.clone();
                let next_text = self.state.git.active_file_editor.text();
                self.state.git.active_file_saving = true;
                Task::perform(
                    async move {
                        let p_clone = path.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            client
                                .patch_workspace_doc(Some(&ws), &p_clone, &base_ver, &next_text, false)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()));
                        (path, res)
                    },
                    |(p, r)| Message::GitFileSaved(p, r),
                )
            }
            Message::GitFileSaved(path, res) => {
                self.state.git.active_file_saving = false;
                match res {
                    Ok(resp) => {
                        self.state.git.active_file_dirty = false;
                        self.state.git.active_file_version = resp.version;
                        self.state.git.active_file_text = self.state.git.active_file_editor.text();
                        Task::batch([
                            self.notify_toast(format!("已保存 {}", workspace_basename(&path)), false),
                            self.update(Message::LoadGit),
                        ])
                    }
                    Err(err) => self.notify_toast(format!("保存失败：{err}"), true),
                }
            }
            Message::GitSendFileToChat(path) => {
                self.state.active_dock = ActiveDock::Home;
                if !self.state.draft.is_empty() {
                    self.state.draft.push(' ');
                }
                self.state.draft.push_str(&format!("@{path} "));
                self.notify_toast(format!("已将 @{path} 插入对话输入框"), false)
            }
            Message::GitOpDone(res) => match res {
                Ok(m) => Task::batch([self.notify_toast(m, false), self.update(Message::LoadGit)]),
                Err(e) => self.notify_toast(e, true),
            },

            // Daily Report
            Message::SelectDailyReportTab(t) => {
                self.state.daily.tab = Some(t);
                Task::none()
            }
            Message::LoadDailyReport => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                self.state.daily.loading = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .get_daily_report_snapshot(&ws)
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportLoaded,
                )
            }
            Message::DailyReportLoaded(Ok(snap)) => {
                self.state.daily.loading = false;
                if self.state.daily.draft_date.is_empty() {
                    self.state.daily.draft_date = snap.draft_date.clone();
                }
                if self.state.daily.calendar_month.is_empty() && snap.draft_date.len() >= 7 {
                    self.state.daily.calendar_month = snap.draft_date[..7].to_string();
                }
                if self.state.daily.draft_project.is_empty() {
                    self.state.daily.draft_project = snap.draft_project.clone();
                    self.state.daily.project_filter = snap.draft_project.clone();
                }
                if self.state.daily.draft_work.is_empty() {
                    self.state.daily.draft_work = snap.draft_work.clone();
                    self.state.daily.work_editor = text_editor::Content::with_text(&snap.draft_work);
                }
                if self.state.daily.draft_problems.is_empty() && !snap.draft_problems.is_empty() {
                    self.state.daily.draft_problems = snap.draft_problems.clone();
                    self.state.daily.problems_editor =
                        text_editor::Content::with_text(&snap.draft_problems);
                }
                if self.state.daily.draft_remark.is_empty() && !snap.draft_remark.is_empty() {
                    self.state.daily.draft_remark = snap.draft_remark.clone();
                    self.state.daily.remark_editor =
                        text_editor::Content::with_text(&snap.draft_remark);
                }
                self.state.daily.draft_overtime = snap.overtime_hours;
                self.state.daily.draft_leave = snap.leave_hours;
                if snap.draft_reimbursement > 0.0 && self.state.daily.draft_reimbursement.is_empty() {
                    self.state.daily.draft_reimbursement =
                        format!("{:.2}", snap.draft_reimbursement);
                }
                if self.state.daily.draft_reimbursement_reason.is_empty() {
                    self.state.daily.draft_reimbursement_reason =
                        snap.draft_reimbursement_reason.clone();
                }
                if self.state.daily.auth_url.is_empty() {
                    self.state.daily.auth_url = snap.base_url.clone();
                }
                if !self.state.daily.guide_dirty {
                    self.state.daily.guide_text = snap.guide_content.clone();
                    self.state.daily.guide_editor =
                        text_editor::Content::with_text(&snap.guide_content);
                }
                self.state.daily.draft_report_id = snap.draft_report_id.clone();
                self.state.daily.snapshot = Some(snap);
                Task::none()
            }
            Message::DailyReportLoaded(Err(e)) => {
                self.state.daily.loading = false;
                self.notify_toast(format!("加载日报失败: {e}"), true)
            }
            Message::DailyReportFieldChanged(field, val) => {
                match field {
                    DailyField::Date => {
                        if val.len() >= 7 {
                            self.state.daily.calendar_month = val[..7].to_string();
                        }
                        self.state.daily.draft_date = val;
                    }
                    DailyField::Reimbursement => self.state.daily.draft_reimbursement = val,
                    DailyField::ReimbursementReason => {
                        self.state.daily.draft_reimbursement_reason = val;
                    }
                    DailyField::BaseUrl => self.state.daily.auth_url = val,
                    DailyField::Username => self.state.daily.auth_user = val,
                    DailyField::Password => self.state.daily.auth_pass = val,
                    DailyField::Token => self.state.daily.auth_token = val,
                }
                Task::none()
            }
            Message::DailyReportToggleProjectPicker => {
                self.state.daily.project_picker_open = !self.state.daily.project_picker_open;
                if self.state.daily.project_picker_open {
                    self.state.daily.project_filter = self.state.daily.draft_project.clone();
                }
                Task::none()
            }
            Message::DailyReportProjectFilterChanged(val) => {
                self.state.daily.project_filter = val.clone();
                self.state.daily.draft_project = val;
                self.state.daily.project_picker_open = true;
                Task::none()
            }
            Message::DailyReportPickProject(name) => {
                self.state.daily.draft_project = name.clone();
                self.state.daily.project_filter = name;
                self.state.daily.project_picker_open = false;
                Task::none()
            }
            Message::DailyReportWorkAction(action) => {
                self.state.daily.work_editor.perform(action);
                self.state.daily.draft_work = self.state.daily.work_editor.text();
                Task::none()
            }
            Message::DailyReportProblemsAction(action) => {
                self.state.daily.problems_editor.perform(action);
                self.state.daily.draft_problems = self.state.daily.problems_editor.text();
                Task::none()
            }
            Message::DailyReportRemarkAction(action) => {
                self.state.daily.remark_editor.perform(action);
                self.state.daily.draft_remark = self.state.daily.remark_editor.text();
                Task::none()
            }
            Message::DailyReportGuideAction(action) => {
                let edited = action.is_edit();
                self.state.daily.guide_editor.perform(action);
                if edited {
                    self.state.daily.guide_text = self.state.daily.guide_editor.text();
                    self.state.daily.guide_dirty = true;
                }
                Task::none()
            }
            Message::DailyReportSetOvertime(h) => {
                self.state.daily.draft_overtime = h;
                Task::none()
            }
            Message::DailyReportSetLeave(h) => {
                self.state.daily.draft_leave = h;
                Task::none()
            }
            Message::DailyReportShiftMonth(delta) => {
                let cur = if self.state.daily.calendar_month.is_empty() {
                    "2026-11".to_string()
                } else {
                    self.state.daily.calendar_month.clone()
                };
                self.state.daily.calendar_month = shift_calendar_month(&cur, delta);
                Task::none()
            }
            Message::DailyReportSelectDate(date) => {
                self.state.daily.draft_date = date.clone();
                if date.len() >= 7 {
                    self.state.daily.calendar_month = date[..7].to_string();
                }
                self.state.daily.tab = Some(DailyReportTab::Compose);
                if let Some(snap) = &self.state.daily.snapshot {
                    if let Some(row) = snap.reports.iter().find(|r| r.report_date == date) {
                        self.load_report_into_form(row.clone());
                    } else {
                        self.state.daily.draft_report_id = None;
                    }
                }
                Task::none()
            }
            Message::DailyReportLoadHistoryRow(id) => {
                if let Some(row) = self
                    .state
                    .daily
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.reports.iter().find(|r| r.id == id).cloned())
                {
                    self.load_report_into_form(row);
                    self.state.daily.tab = Some(DailyReportTab::Compose);
                }
                Task::none()
            }
            Message::DailyReportCarryYesterday => {
                if let Some(prev) = self
                    .state
                    .daily
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.reports.first())
                {
                    let carry = prev
                        .projects
                        .iter()
                        .map(|(_, _, work)| work.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    if let Some((_, proj, _)) = prev.projects.first() {
                        if self.state.daily.draft_project.trim().is_empty() {
                            self.state.daily.draft_project = proj.clone();
                            self.state.daily.project_filter = proj.clone();
                        }
                    }
                    if !carry.is_empty() {
                        self.state.daily.draft_work = carry.clone();
                        self.state.daily.work_editor = text_editor::Content::with_text(&carry);
                        return self.notify_toast("已带入上一条历史日报内容", false);
                    }
                }
                self.notify_toast("暂无可续写的历史日报", false)
            }
            Message::DailyReportSaveDraft => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let payload = self.build_daily_payload();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_save_draft(&payload)
                                .map(|_| "已保存日报草稿".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportSubmit => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let payload = self.build_daily_payload();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_submit(&payload)
                                .map(|_| "日报已提交".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportSaveGuide => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.daily.guide_dirty = false;
                let content = self.state.daily.guide_text.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_save_guide(&content)
                                .map(|_| "已保存 guide.md 写作规范".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportLogin => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let url = self.state.daily.auth_url.trim().to_string();
                let token = self.state.daily.auth_token.trim().to_string();
                let user = self.state.daily.auth_user.trim().to_string();
                let pass = self.state.daily.auth_pass.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if !token.is_empty() {
                                client.daily_report_login_token(&url, &token)
                            } else {
                                client.daily_report_login(&url, &user, &pass)
                            }
                            .map(|_| "日报系统登录成功".into())
                            .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportLogout => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .daily_report_logout()
                                .map(|_| "已退出日报登录".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::DailyReportOpDone,
                )
            }
            Message::DailyReportOpDone(res) => match res {
                Ok(m) => Task::batch([
                    self.notify_toast(m, false),
                    self.update(Message::LoadDailyReport),
                ]),
                Err(e) => self.notify_toast(e, true),
            },

            // SSH Workbench
            _ => unreachable!("message routed to wrong domain handler"),
        }
    }

    fn load_git_diff(
        &mut self,
        path: String,
        read: impl FnOnce(&str, &str) -> String + Send + 'static,
    ) -> Task<Message> {
        let git = &mut self.state.git;
        git.selection_revision = git.selection_revision.wrapping_add(1);
        git.active_diff_title.clone_from(&path);
        git.active_diff_text.clear();
        let revision = git.selection_revision;
        let ws = self.state.active_workspace();
        let source = ws.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || read(&ws, &path))
                    .await
                    .unwrap_or_else(|error| format!("无法读取 Diff：{error}"))
            },
            move |diff| Message::GitDiffLoaded(revision, source.clone(), diff),
        )
    }

    pub(super) fn run_git_op(
        &self,
        op: impl FnOnce(String) -> anyhow::Result<String> + Send + 'static,
    ) -> Task<Message> {
        let ws = self.state.active_workspace();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || op(ws).map_err(|e| format!("{e:#}")))
                    .await
                    .unwrap_or_else(|e| Err(format!("{e}")))
            },
            Message::GitOpDone,
        )
    }


    pub(super) fn load_report_into_form(&mut self, row: DailyReportHistoryRow) {
        self.state.daily.draft_report_id = Some(row.id);
        self.state.daily.draft_date = row.report_date;
        if let Some((_, proj, work)) = row.projects.first() {
            self.state.daily.draft_project = proj.clone();
            self.state.daily.project_filter = proj.clone();
            self.state.daily.draft_work = work.clone();
            self.state.daily.work_editor = text_editor::Content::with_text(work);
        }
        self.state.daily.draft_problems = row.problems.clone();
        self.state.daily.problems_editor = text_editor::Content::with_text(&row.problems);
        self.state.daily.draft_remark = row.remark.clone();
        self.state.daily.remark_editor = text_editor::Content::with_text(&row.remark);
        self.state.daily.draft_overtime = row.overtime_hours;
        self.state.daily.draft_leave = row.leave_hours;
        self.state.daily.draft_reimbursement = if row.reimbursement > 0.0 {
            format!("{:.2}", row.reimbursement)
        } else {
            String::new()
        };
        self.state.daily.draft_reimbursement_reason = row.reimbursement_reason;
        self.state.daily.project_picker_open = false;
    }

    pub(super) fn build_daily_payload(&self) -> serde_json::Value {
        let project_id = self
            .state
            .daily
            .snapshot
            .as_ref()
            .and_then(|s| {
                s.projects_catalog
                    .iter()
                    .find(|p| p.name == self.state.daily.draft_project)
                    .and_then(|p| p.id)
            });
        let reimbursement: f64 = self
            .state
            .daily
            .draft_reimbursement
            .trim()
            .parse::<f64>()
            .unwrap_or(0.0)
            .max(0.0);
        json!({
            "id": self.state.daily.draft_report_id,
            "reportDate": self.state.daily.draft_date,
            "projectId": project_id,
            "projectName": self.state.daily.draft_project,
            "workContent": self.state.daily.draft_work,
            "problems": self.state.daily.draft_problems,
            "remark": self.state.daily.draft_remark,
            "overtimeHours": self.state.daily.draft_overtime,
            "leaveHours": self.state.daily.draft_leave,
            "reimbursement": reimbursement,
            "reimbursementReason": if reimbursement > 0.0 {
                self.state.daily.draft_reimbursement_reason.as_str()
            } else {
                ""
            },
        })
    }

}
