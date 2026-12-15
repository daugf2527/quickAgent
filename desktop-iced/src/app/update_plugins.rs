//! Office launcher, external studio context, and plugin inventory/skill lifecycle handlers.

#[allow(unused_imports)]
use crate::QuickAgentApp;
#[allow(unused_imports)]
use crate::kernel::*;
#[allow(unused_imports)]
use crate::state::*;
use crate::theme::PaperTone;
use iced::Task;
#[allow(unused_imports)]
use std::path::Path;

impl QuickAgentApp {
    pub(super) fn update_plugins(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::LoadOfficeRecents => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_recent_office_docs(Some(&ws)).unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::OfficeRecentsLoaded,
                )
            }
            Message::OfficeRecentsLoaded(docs) => {
                self.state.office_recents = docs;
                Task::none()
            }
            Message::SetOfficeFilter(filter) => {
                self.state.office_filter = filter;
                Task::none()
            }
            Message::SetOfficeSearch(query) => {
                self.state.office_search = query;
                Task::none()
            }
            Message::OpenOfficePath(path) => {
                let clean = strip_verbatim_prefix(&path);
                let _ = open_path_in_os(Path::new(&clean));
                self.notify_toast(format!("已调用系统应用打开 {}", workspace_basename(&clean)), false)
            }
            Message::OpenOfficeInWebEditor { path, slot_id } => {
                let clean = strip_verbatim_prefix(&path).replace('\\', "/");
                let fname = workspace_basename(&clean);
                let ws = self.state.active_session_workspace();
                let abs_path = {
                    let p_obj = Path::new(&clean);
                    if p_obj.is_absolute() || ws.trim().is_empty() {
                        clean.clone()
                    } else {
                        let in_ws = Path::new(&ws).join(&clean);
                        let chosen = if in_ws.is_file() {
                            in_ws
                        } else {
                            let in_chat = chat_assets_dir().join(&clean);
                            if in_chat.is_file() { in_chat } else { in_ws }
                        };
                        strip_verbatim_prefix(&chosen.to_string_lossy()).replace('\\', "/")
                    }
                };
                if slot_id == "database" {
                    return self.update(Message::Db(DbMessage::Enter(Some(abs_path))));
                }
                if slot_id == "markdown" {
                    return self.update(Message::Markdown(MarkdownMessage::Enter(
                        (!abs_path.trim().is_empty()).then_some(abs_path),
                    )));
                }
                if slot_id == "word" {
                    return self.update(Message::Word(WordMessage::Enter(
                        (!abs_path.trim().is_empty()).then_some(abs_path),
                    )));
                }
                if slot_id == "excel" {
                    return self.update(Message::Excel(ExcelMessage::Enter(
                        (!abs_path.trim().is_empty()).then_some(abs_path),
                    )));
                }
                if slot_id == "pdf" {
                    return self.update(Message::Pdf(PdfMessage::Enter(
                        (!abs_path.trim().is_empty()).then_some(abs_path),
                    )));
                }
                if slot_id == "ppt" {
                    return self.update(Message::Ppt(PptMessage::Enter(
                        (!abs_path.trim().is_empty()).then_some(abs_path),
                    )));
                }
                if slot_id == "design" {
                    return self.update(Message::Design(DesignMessage::Enter(
                        (!abs_path.trim().is_empty()).then_some(abs_path),
                    )));
                }
                let Some(client) = self.state.client.as_ref() else {
                    // Offline fallback: still open via OS default app if file exists locally
                    if Path::new(&abs_path).is_file() {
                        let _ = open_path_in_os(Path::new(&abs_path));
                        return self.notify_toast(format!("内核离线，已用系统应用打开 {fname}"), false);
                    }
                    return self.notify_toast("本地内核尚未连接，无法打开插件", true);
                };

                // Build an HTTP file URL that HTML plugins (`pdf` / `word` / `excel` / `ppt` / `markdown` / `database`) can `fetch(file)` directly.
                let file_param = if clean.starts_with("http://")
                    || clean.starts_with("https://")
                    || clean.starts_with("/agent/")
                {
                    clean.clone()
                } else if let Some(tid) = self.state.active_task_id.as_deref()
                    && !Path::new(&clean).is_absolute()
                {
                    format!(
                        "/agent/tasks/{}/workspace-file?path={}",
                        urlencoding::encode(tid),
                        urlencoding::encode(&clean),
                    )
                } else {
                    format!("/agent/office/local-file?path={}", urlencoding::encode(&abs_path))
                };

                let theme_str = if self.state.tone.is_dark() { "dark" } else { "light" };
                let matched_card = self
                    .state
                    .studio_catalog
                    .iter()
                    .find(|c| {
                        (c.slot_id == slot_id
                            || (slot_id == "database" && c.accent == "database"))
                            && c.ready
                            && c.owner.is_some()
                            && (c.native_page.is_some() || c.page.is_some())
                    })
                    .cloned();
                if let Some(card) = matched_card
                    && let Some(owner) = card.owner.clone()
                {
                    if let Some(native_page) = card.native_page.clone() {
                        return self.update(Message::OpenPluginNativeUi {
                            owner,
                            page: native_page,
                            file: Some(abs_path),
                        });
                    }
                    if let Some(page) = card.page.as_deref() {
                        let url = build_studio_url(
                            &client.base_url,
                            &owner,
                            page,
                            Some("edit"),
                            Some(&file_param),
                            Some(&fname),
                            Some(theme_str),
                        );
                        let _ = open_path_in_os(Path::new(&url));
                        return self.notify_toast(
                            format!("已打开「{}」插件：{fname}", card.title),
                            false,
                        );
                    }
                }
                // If no dedicated HTML plugin is installed for this slot, fall back to system app cleanly.
                if Path::new(&abs_path).is_file() {
                    let _ = open_path_in_os(Path::new(&abs_path));
                    return self.notify_toast(
                        format!("未安装 {slot_id} 插件，已调用系统应用打开 {fname}"),
                        false,
                    );
                }
                let fallback_url = format!("{}/", client.base_url);
                let _ = open_path_in_os(Path::new(&fallback_url));
                self.notify_toast(format!("未找到 {slot_id} 插件页，已打开本地 Web 工作台"), false)
            }
            Message::PickLocalOfficeFile => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                Message::LocalOfficeFilesPicked,
            ),
            Message::LocalOfficeFilesPicked(paths) => {
                if let Some(first) = paths.into_iter().next() {
                    let clean = strip_verbatim_prefix(&first).replace('\\', "/");
                    let name = workspace_basename(&clean);
                    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                    let slot_id = match ext.as_str() {
                        "pptx" => "ppt",
                        "docx" => "word",
                        "xlsx" => "excel",
                        "pdf" => "pdf",
                        "md" | "markdown" => "markdown",
                        "db" | "sqlite" | "sqlite3" => "database",
                        "svg" | "qdesign" => "design",
                        _ => "markdown",
                    }
                    .to_string();
                    if !self.state.office_recents.iter().any(|d| d.path == clean) {
                        self.state.office_recents.insert(
                            0,
                            OfficeRecentDoc {
                                path: clean.clone(),
                                name,
                                slot_id: slot_id.clone(),
                                file_url: String::new(),
                            },
                        );
                    }
                    return self.update(Message::OpenOfficeInWebEditor {
                        path: clean,
                        slot_id,
                    });
                }
                Task::none()
            }
            Message::OpenPluginWebPage { owner, page } => {
                let Some(client) = self.state.client.as_ref() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let theme_str = if self.state.tone.is_dark() { "dark" } else { "light" };
                let url = build_studio_url(
                    &client.base_url,
                    &owner,
                    &page,
                    Some("edit"),
                    None,
                    None,
                    Some(theme_str),
                );
                let _ = open_path_in_os(Path::new(&url));
                self.notify_toast(format!("已在浏览器中打开插件页面：{owner}/{page}"), false)
            }
            Message::OpenPluginNativeUi { owner, page, file } => {
                let Some(client) = self.state.client.clone() else {
                    return self.notify_toast("本地内核尚未连接", true);
                };
                let ws = self.state.active_workspace();
                let workspace = (!ws.trim().is_empty()).then_some(ws);
                let theme_str = match self.state.tone {
                    PaperTone::PureWhite => "pure_white",
                    PaperTone::WarmCotton => "warm_paper",
                    PaperTone::FlatInk => "dark",
                }
                .to_owned();
                let owner_label = owner.clone();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .open_plugin_native_ui(
                                    &owner,
                                    Some(page.as_str()),
                                    workspace.as_deref(),
                                    file.as_deref(),
                                    &theme_str,
                                )
                                .map(|_| format!("已启动原生工作台：{owner_label}"))
                                .map_err(|e| format!("启动原生工作台失败：{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::NativeUiOpened,
                )
            }
            Message::NativeUiOpened(Ok(msg)) => self.notify_toast(msg, false),
            Message::NativeUiOpened(Err(err)) => self.notify_toast(err, true),
            Message::StudioContextsLoaded(list) => {
                self.state.external_studio_context = list.into_iter().next();
                Task::none()
            }
            Message::RefreshStudioContexts => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.list_studio_contexts().unwrap_or_default()
                        })
                        .await
                        .unwrap_or_default()
                    },
                    Message::StudioContextsLoaded,
                )
            }
            Message::DismissExternalStudioContext(plugin_id) => {
                if let Some(ref ext) = self.state.external_studio_context
                    && ext.plugin_id == plugin_id
                {
                    self.state.dismissed_external_studio_ctx =
                        Some(format!("{}:{}", ext.plugin_id, ext.updated_at_ms));
                }
                self.state.external_studio_context = None;
                if let Some(client) = self.state.client.clone() {
                    return Task::perform(
                        async move {
                            let _ = tokio::task::spawn_blocking(move || {
                                let _ = client.clear_studio_context(&plugin_id);
                            })
                            .await;
                        },
                        |()| Message::StudioContextCleared,
                    );
                }
                Task::none()
            }
            Message::StudioContextCleared => Task::none(),
            Message::RevealOfficeFolder(path) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let _ = client.reveal_office_folder(&path);
                self.notify_toast("已在文件管理器中定位目录", false)
            }
            Message::LoadPluginsInventory => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .get_plugins_inventory()
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::PluginsInventoryLoaded,
                )
            }
            Message::PluginsInventoryLoaded(Ok(inv)) => {
                self.state.studio_catalog = build_studio_catalog(&inv.packages);
                self.state.plugins_inventory = Some(inv);
                Task::none()
            }
            Message::PluginsInventoryLoaded(Err(e)) => self.notify_toast(e, true),
            Message::ToggleSkillPackage(id, enabled) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .set_skill_package_enabled(&id, enabled)
                                .map(|_| {
                                    if enabled {
                                        "已启用技能包".into()
                                    } else {
                                        "已停用技能包".into()
                                    }
                                })
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillOpDone,
                )
            }
            Message::ReloadSkillPackage(id) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .reload_skill_package(&id)
                                .map(|_| "已重载技能包".into())
                                .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillOpDone,
                )
            }
            Message::SkillInstallPathChanged(v) => {
                self.state.skill_install_path = v;
                Task::none()
            }
            Message::InstallSkillPackage => {
                let path = self.state.skill_install_path.trim().to_string();
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                if path.is_empty() {
                    return Task::none();
                }
                self.state.skill_install_path.clear();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            if path.starts_with("http://") || path.starts_with("https://") {
                                client.connect_remote_skill_package(&path, "")
                            } else {
                                client.install_skill_package(&path)
                            }
                            .map(|_| "技能包安装成功".into())
                            .map_err(|e| format!("{e:#}"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("{e}")))
                    },
                    Message::SkillOpDone,
                )
            }
            Message::OpenPluginPage(page) => {
                if page.as_deref() == Some("daily-report") && !self.state.daily_report_available() {
                    return self.notify_toast("当前 QuickAgent 内核未提供工作日报接口。", true);
                }
                if page.is_some() {
                    self.state.active_dock = ActiveDock::Plugins;
                }
                self.state.active_plugin_page = page.clone();
                if page.as_deref() == Some("daily-report") {
                    return self.update(Message::LoadDailyReport);
                }
                Task::none()
            }
            Message::SkillOpDone(res) => match res {
                Ok(m) => Task::batch([
                    self.notify_toast(m, false),
                    self.update(Message::LoadPluginsInventory),
                ]),
                Err(e) => self.notify_toast(e, true),
            },
            _ => Task::none(),
        }
    }
}