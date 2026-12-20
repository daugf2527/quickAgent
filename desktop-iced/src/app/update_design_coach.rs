//! Interactive AI Drawing Coach handlers and dirty-canvas auto-sync for Design Studio.

use crate::QuickAgentApp;
use crate::kernel::{
    chat_assets_dir, design_brushes_dir, pick_local_files_dialog, strip_verbatim_prefix,
    workspace_basename,
};
use crate::state::{
    ActiveDock, DesignMessage, DesignRevealAnim, DesignTool, Message, PermissionTarget,
};
use iced::Task;
use rust_design::{
    BrushPresetId, DesignDocument, DesignNode, NodeKind, Rgba8, TiledBitmap, export_svg,
    import_svg, load_qdesign, save_qdesign,
};
use std::path::{Path, PathBuf};

fn write_design_doc_sync(path: &str, doc: &DesignDocument) -> Result<String, String> {
    let clean = strip_verbatim_prefix(path);
    let target = PathBuf::from(&clean);
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let ext = target
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    let content = if ext == "qdesign" {
        save_qdesign(doc).map_err(|e| format!("序列化 .qdesign 失败：{e}"))?
    } else {
        export_svg(doc)
    };
    std::fs::write(&target, content.as_bytes()).map_err(|e| format!("写入文件失败：{e}"))?;
    Ok(clean.replace('\\', "/"))
}

fn load_design_doc_sync(path: String) -> Option<DesignDocument> {
    let clean = strip_verbatim_prefix(&path).replace('\\', "/");
    let ext = Path::new(&clean)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    for attempt in 0..3 {
        if let Ok(raw) = std::fs::read_to_string(&clean) {
            let parsed = if ext == "qdesign" {
                load_qdesign(&raw).ok()
            } else {
                import_svg(&raw).ok()
            };
            if parsed.is_some() {
                return parsed;
            }
        }
        if attempt < 2 {
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
    None
}

impl QuickAgentApp {
    pub(super) fn handle_select_textbook_step(&mut self, idx: Option<usize>) -> Task<Message> {
        let len = self.state.design_studio.doc.steps.len();
        let next = idx.filter(|&i| i < len);
        self.state.design_studio.active_step_index = next;
        match next {
            Some(i) => self.state.design_studio.ensure_step_texture(i),
            None => self.state.design_studio.release_decoded_step_textures(),
        }
        self.state.design_studio.reveal_anim = None;
        self.state.design_studio.canvas_revision =
            self.state.design_studio.canvas_revision.wrapping_add(1);
        Task::none()
    }

    pub(super) fn handle_toggle_structure_layer(&mut self) -> Task<Message> {
        if let Some((id, visible)) = self.state.design_studio.structure_layer_state()
            && let Some(node) = self.state.design_studio.doc.find_node_mut(&id)
        {
            node.visible = !visible;
            self.state.design_studio.active_step_index = None;
            self.state.design_studio.release_decoded_step_textures();
            self.state.design_studio.mark_changed(false);
            self.state.design_studio.notice = Some(if !visible {
                "已显示结构辅助层（对照比例与透视骨架）".into()
            } else {
                "已隐藏结构辅助层".into()
            });
        }
        Task::none()
    }
    pub(super) fn handle_design_action_poll(
        &mut self,
        res: Result<serde_json::Value, String>,
    ) -> Task<Message> {
        self.state.design_studio.action_polling = false;
        let Ok(val) = res else {
            return Task::none();
        };
        if let Some(latest) = val["latest_seq"].as_u64() {
            self.state.design_studio.action_seq = self.state.design_studio.action_seq.max(latest);
        }
        let Some(actions) = val["actions"].as_array() else {
            return Task::none();
        };
        if actions.is_empty() {
            return Task::none();
        }
        let ws = self.state.active_session_workspace();
        let mut tasks: Vec<Task<Message>> = Vec::new();
        let mut need_scan = false;
        let mut latest_doc_reload: Option<(
            PathBuf,
            String,
            Option<String>,
            String,
            Option<String>,
        )> = None;
        for act in actions {
            let kind = act["action"].as_str().unwrap_or("");
            let params = &act["params"];
            if let Some(tid) = params["task_id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let changed = self.state.design_studio.bound_task_id.as_deref() != Some(tid);
                self.state.design_studio.bound_task_id = Some(tid.to_owned());
                if changed
                    && self.state.active_dock == ActiveDock::Design
                    && self.state.code_chat.open
                    && self.state.code_chat.task_id.as_deref() != Some(tid)
                {
                    tasks.push(self.update(Message::CodeChatSelectTask(tid.to_owned())));
                }
            }
            match kind {
                "coach_step" => {
                    if let Some(raw_path) = params["path"].as_str().filter(|s| !s.trim().is_empty())
                    {
                        let resolved = resolve_design_file_path(&ws, raw_path);
                        let display =
                            strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                        need_scan = true;
                        latest_doc_reload = None;
                        tasks.push(Self::spawn_coach_step_reload(resolved, display, params));
                    }
                }
                "doc_updated" => {
                    let Some(raw_path) = params["path"].as_str().filter(|s| !s.trim().is_empty())
                    else {
                        continue;
                    };
                    let resolved = resolve_design_file_path(&ws, raw_path);
                    let display =
                        strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                    let created = params["created"].as_bool().unwrap_or(false);
                    if created {
                        need_scan = true;
                    }
                    let same_open = self
                        .state
                        .design_studio
                        .current_path
                        .as_deref()
                        .is_some_and(|cur| {
                            let a = cur.replace('\\', "/");
                            if cfg!(windows) {
                                a.eq_ignore_ascii_case(&display)
                            } else {
                                a == display
                            }
                        });
                    let focus_key = params["task_id"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|tid| format!("task:{tid}"))
                        .unwrap_or_else(|| format!("path:{display}"));
                    let first_for_task = self.state.design_studio.auto_entered_task_key.as_deref()
                        != Some(focus_key.as_str());
                    if first_for_task {
                        self.state.design_studio.auto_entered_task_key = Some(focus_key);
                        self.state.active_dock = ActiveDock::Design;
                    }
                    let auto_open = first_for_task
                        || (self.state.active_dock == ActiveDock::Design
                            && self.state.design_studio.current_path.is_none()
                            && !self.state.design_studio.dirty);
                    if same_open || auto_open {
                        let layer_id = params["layer_id"].as_str().map(str::to_owned);
                        let source_tool = params["tool"].as_str().unwrap_or("design").to_owned();
                        let note = params["note"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned);
                        latest_doc_reload = Some((resolved, display, layer_id, source_tool, note));
                    }
                }
                "focus_view" => {
                    // Only auto-switch into Design Studio on the FIRST trigger of a new
                    // task/document; if the user switches away, don't repeatedly yank them back.
                    let focus_key = params["task_id"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|tid| format!("task:{tid}"))
                        .or_else(|| {
                            params["path"]
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|p| format!("path:{p}"))
                        })
                        .unwrap_or_else(|| "default".into());
                    if self.state.design_studio.auto_entered_task_key.as_deref()
                        != Some(focus_key.as_str())
                    {
                        self.state.design_studio.auto_entered_task_key = Some(focus_key);
                        self.state.active_dock = ActiveDock::Design;
                    }
                    let layer_id = params["layer_id"].as_str().map(str::to_owned);
                    let tool = params["tool"].as_str().and_then(parse_design_tool_name);
                    let zoom = params["zoom"].as_f64().map(|v| (v as f32).clamp(0.25, 4.0));
                    let focus_target = parse_design_focus_target(params);
                    let inspector_tab = params["inspector_tab"]
                        .as_str()
                        .and_then(parse_design_inspector_tab);
                    let show_left_panel = params["show_left_panel"].as_bool();
                    let show_inspector = params["show_inspector"].as_bool();
                    let message = params["message"].as_str().map(str::to_owned);

                    if let Some(raw_path) = params["path"].as_str().filter(|s| !s.trim().is_empty())
                    {
                        let resolved = resolve_design_file_path(&ws, raw_path);
                        let display =
                            strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                        need_scan = true;
                        latest_doc_reload = None;
                        tasks.push(spawn_ai_design_reload_ext(
                            resolved,
                            display,
                            layer_id,
                            tool,
                            zoom,
                            focus_target,
                            inspector_tab,
                            show_left_panel,
                            show_inspector,
                            "design__focus_view".into(),
                            message,
                        ));
                    } else {
                        apply_design_focus_options_ext(
                            &mut self.state.design_studio,
                            layer_id,
                            tool,
                            zoom,
                            focus_target,
                            inspector_tab,
                            show_left_panel,
                            show_inspector,
                        );
                        if let Some(msg) = message {
                            self.state.design_studio.notice = Some(msg.clone());
                            if self.state.active_dock == ActiveDock::Design {
                                tasks.push(self.notify_toast(msg, false));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if need_scan {
            tasks.push(self.scan_design_files_task());
        }
        if let Some((resolved, display, layer_id, source_tool, note)) = latest_doc_reload {
            tasks.push(spawn_ai_design_reload_ext(
                resolved,
                display,
                layer_id,
                None,
                None,
                None,
                None,
                None,
                None,
                source_tool,
                note,
            ));
        }
        Task::batch(tasks)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_ai_synced_reload(
        &mut self,
        path: String,
        mut doc: DesignDocument,
        layer_id: Option<String>,
        tool: Option<DesignTool>,
        zoom: Option<f32>,
        focus_target: Option<crate::state::DesignFocusTarget>,
        inspector_tab: Option<crate::state::DesignInspectorTab>,
        show_left_panel: Option<bool>,
        show_inspector: Option<bool>,
        source_tool: String,
        message: Option<String>,
    ) -> Task<Message> {
        let same_doc = self
            .state
            .design_studio
            .current_path
            .as_deref()
            .is_some_and(|cur| {
                let a = cur.replace('\\', "/");
                if cfg!(windows) {
                    a.eq_ignore_ascii_case(&path)
                } else {
                    a == path
                }
            });
        if same_doc {
            // Reuse existing `Arc<Vec<u8>>` tile allocations for every untouched tile so
            // repeated AI reloads don't multiply memory across `undo_stack`.
            doc.share_identical_tiles_from(&self.state.design_studio.doc);
        }
        let prev_doc = same_doc.then(|| self.state.design_studio.doc.clone());
        let prev_anim = same_doc
            .then(|| self.state.design_studio.reveal_anim.take())
            .flatten();
        let prev_layers = prev_doc.as_ref().map(|d| d.layers.len()).unwrap_or(0);
        let new_layers = doc.layers.len();
        self.state.design_studio.push_undo();
        self.state.design_studio.current_path = Some(path.clone());
        self.state.design_studio.doc = doc;
        self.state.design_studio.dirty = false;
        self.state.design_studio.error = None;
        self.state.design_studio.pen_draft.clear();
        self.state.design_studio.active_step_index = None;
        self.state.design_studio.rebuild_step_textures();
        let heavy_composite = self.state.design_studio.doc_needs_true_composite();
        if !heavy_composite
            && let Some(dissolve_anim) = DesignRevealAnim::start_block_dissolve(
                prev_doc.as_ref(),
                &self.state.design_studio.doc,
                prev_anim.as_ref(),
                false,
                message.clone(),
            )
        {
            self.state.design_studio.reveal_anim = Some(dissolve_anim);
        } else if !heavy_composite && same_doc {
            if let Some(mut anim) = prev_anim
                && anim.dissolve.is_none()
            {
                if new_layers >= anim.visible_layers {
                    anim.extend_to(new_layers);
                    self.state.design_studio.reveal_anim = Some(anim);
                } else {
                    self.state.design_studio.reveal_anim = None;
                }
            } else if new_layers > prev_layers {
                self.state.design_studio.reveal_anim =
                    DesignRevealAnim::start(prev_layers, new_layers, false);
            }
        } else if !heavy_composite {
            self.state.design_studio.reveal_anim = if new_layers > 1 {
                DesignRevealAnim::start(0, new_layers, false)
            } else {
                None
            };
        } else {
            self.state.design_studio.reveal_anim = None;
        }
        apply_design_focus_options_ext(
            &mut self.state.design_studio,
            layer_id,
            tool,
            zoom,
            focus_target,
            inspector_tab,
            show_left_panel,
            show_inspector,
        );
        self.state.design_studio.ensure_valid_selection();
        self.state.design_studio.mark_changed(true);
        let name = workspace_basename(&path);
        if let Some(ref m) = message
            && !m.trim().is_empty()
        {
            self.state.design_studio.last_block_note = Some(m.trim().to_owned());
        }
        let note = message.unwrap_or_else(|| format!("AI 已同步更新画布：{name} ({source_tool})"));
        self.state.design_studio.notice = Some(note.clone());
        if self.state.active_dock == ActiveDock::Design {
            self.notify_toast(note, false)
        } else {
            Task::none()
        }
    }

    /// Synchronously flush unsaved Design Studio edits to disk right before sending a side AI
    /// chat message so the AI always inspects the student's latest strokes/Bezier handles.
    pub(super) fn flush_dirty_design_canvas_sync(&mut self) -> Option<String> {
        let st = &mut self.state.design_studio;
        if let Some(existing) = st.current_path.clone() {
            if st.dirty {
                if let Ok(saved) = write_design_doc_sync(&existing, &st.doc) {
                    st.current_path = Some(saved.clone());
                    st.dirty = false;
                    return Some(saved);
                }
            }
            return Some(existing);
        }
        if st.dirty || st.coach.active {
            let has_raster = st.doc.layers.iter().any(|n| n.is_raster() || n.is_image());
            let ext = if has_raster { "qdesign" } else { "svg" };
            let dir = chat_assets_dir();
            let target = dir.join(format!("design_live_draft.{ext}"));
            let target_str = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
            if let Ok(saved) = write_design_doc_sync(&target_str, &st.doc) {
                st.current_path = Some(saved.clone());
                st.dirty = false;
                return Some(saved);
            }
        }
        None
    }

    fn ensure_practice_layer_selected(&mut self) {
        let practice_name = self.state.design_studio.coach.practice_layer_name.clone();
        if let Some(idx) = self
            .state
            .design_studio
            .doc
            .layers
            .iter()
            .rposition(|n| n.name == practice_name)
        {
            self.state.design_studio.doc.layers[idx].visible = true;
            self.state.design_studio.doc.layers[idx].locked = false;
            let id = self.state.design_studio.doc.layers[idx].id.clone();
            self.state.design_studio.set_single_selection(Some(id));
        } else {
            let node = DesignNode::new(
                practice_name,
                NodeKind::Raster {
                    bitmap: TiledBitmap::new(),
                },
            );
            let id = node.id.clone();
            self.state.design_studio.doc.layers.push(node);
            self.state.design_studio.set_single_selection(Some(id));
        }
    }

    pub(super) fn handle_coach_toggle_demo(&mut self) -> Task<Message> {
        let demo_name = self.state.design_studio.coach.demo_layer_name.clone();
        self.state.design_studio.reveal_anim = None;
        if let Some(idx) = self
            .state
            .design_studio
            .doc
            .layers
            .iter()
            .rposition(|n| n.name == demo_name)
        {
            let next_vis = !self.state.design_studio.doc.layers[idx].visible;
            self.state.design_studio.doc.layers[idx].visible = next_vis;
            if next_vis {
                self.state.design_studio.doc.layers[idx].opacity = 1.0;
                self.state.design_studio.coach.phase = "show_demo".into();
                self.state.design_studio.notice = Some("已显示 AI 示范层".into());
            } else {
                self.state.design_studio.coach.phase = "practice".into();
                self.ensure_practice_layer_selected();
                self.state.design_studio.notice =
                    Some("已收起示范层并选中「学员练习层」，现在由你亲手试画！".into());
            }
            self.state.design_studio.dirty = true;
            self.state.design_studio.mark_changed(false);
        } else {
            self.state.design_studio.notice = Some("当前画布尚未生成「AI 示范层」".into());
        }
        Task::none()
    }

    pub(super) fn handle_coach_toggle_ghost(&mut self) -> Task<Message> {
        let demo_name = self.state.design_studio.coach.demo_layer_name.clone();
        self.state.design_studio.reveal_anim = None;
        if let Some(idx) = self
            .state
            .design_studio
            .doc
            .layers
            .iter()
            .rposition(|n| n.name == demo_name)
        {
            let is_ghost = self.state.design_studio.doc.layers[idx].visible
                && self.state.design_studio.doc.layers[idx].opacity <= 0.35;
            if is_ghost {
                self.state.design_studio.doc.layers[idx].visible = false;
                self.state.design_studio.doc.layers[idx].opacity = 1.0;
                self.state.design_studio.notice = Some("已关闭淡影描红，进入纯自由手绘".into());
            } else {
                self.state.design_studio.doc.layers[idx].visible = true;
                self.state.design_studio.doc.layers[idx].opacity = 0.18;
                self.state.design_studio.doc.layers[idx].locked = true;
                self.ensure_practice_layer_selected();
                self.state.design_studio.notice =
                    Some("已开启 18% 淡影描红参考，请在「学员练习层」临摹练习".into());
            }
            self.state.design_studio.dirty = true;
            self.state.design_studio.mark_changed(false);
        }
        Task::none()
    }

    pub(super) fn handle_coach_toggle_critique(&mut self) -> Task<Message> {
        let critique_name = self.state.design_studio.coach.critique_layer_name.clone();
        if let Some(idx) = self
            .state
            .design_studio
            .doc
            .layers
            .iter()
            .rposition(|n| n.name == critique_name)
        {
            let next_vis = !self.state.design_studio.doc.layers[idx].visible;
            self.state.design_studio.doc.layers[idx].visible = next_vis;
            self.state.design_studio.dirty = true;
            self.state.design_studio.mark_changed(false);
            self.state.design_studio.notice = Some(if next_vis {
                "已显示 AI 红笔批注层".into()
            } else {
                "已隐藏红笔批注，可继续修改练习".into()
            });
        } else {
            self.state.design_studio.notice = Some("当前暂无 AI 红笔批注层".into());
        }
        Task::none()
    }

    pub(super) fn handle_coach_start_quick_lesson(&mut self) -> Task<Message> {
        self.state.design_studio.coach.active = true;
        if self.state.design_studio.coach.step_title.trim().is_empty() {
            self.state.design_studio.coach.step_title = "等待设定课程主题".into();
            self.state.design_studio.coach.instruction =
                "在右侧 AI 聊天输入想练的内容（或拖入素描教学 PDF），AI 将手把手示范并批改。".into();
        }
        self.state.code_chat.open = true;
        Task::none()
    }

    pub(super) fn handle_coach_submit_homework(&mut self) -> Task<Message> {
        let saved = self.flush_dirty_design_canvas_sync();
        let file_label = saved
            .as_deref()
            .unwrap_or("当前画布");
        let step = if self.state.design_studio.coach.step_title.trim().is_empty() {
            "当前练习步骤".to_owned()
        } else {
            self.state.design_studio.coach.step_title.clone()
        };
        let prompt = format!(
            "我画完这一步了（{step}），最新画布已保存到 `{file_label}`。请用 `design__export_png` + `analyze_images`（如是矢量曲线也请 `design__inspect` 检查锚点）认真检查我画的「学员练习层」，对照「AI 示范层」或教学要求告诉我具体差在哪，并在「AI 红笔批注层」圈出需要修改的位置，调用 `design__coach_step(action: \"critique\")` 给我反馈。"
        );
        self.state.code_chat.open = true;
        self.state.set_code_chat_draft(prompt);
        self.send_composer(PermissionTarget::CodeChat)
    }

    pub(super) fn spawn_coach_step_reload(
        resolved: PathBuf,
        display: String,
        params: &serde_json::Value,
    ) -> Task<Message> {
        let action = params["action"].as_str().unwrap_or("practice").to_owned();
        let step_title = params["step_title"]
            .as_str()
            .unwrap_or("AI 绘画私教")
            .to_owned();
        let instruction = params["instruction"].as_str().unwrap_or("").to_owned();
        let demo_layer_name = params["demo_layer_name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("AI 示范层")
            .to_owned();
        let practice_layer_name = params["practice_layer_name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("学员练习层")
            .to_owned();
        let critique_layer_name = params["critique_layer_name"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("AI 红笔批注层")
            .to_owned();
        let recommended_tool = params["recommended_tool"]
            .as_str()
            .and_then(parse_coach_tool);
        let recommended_preset = params["recommended_preset"]
            .as_str()
            .and_then(BrushPresetId::from_name);
        let recommended_color = params["recommended_color"]
            .as_str()
            .and_then(Rgba8::from_hex);
        let recommended_radius = params["recommended_radius"]
            .as_f64()
            .map(|v| (v as f32).clamp(1.0, 96.0));

        Task::future(async move {
            let path_str = resolved.to_string_lossy().into_owned();
            tokio::task::spawn_blocking(move || load_design_doc_sync(path_str))
                .await
                .ok()
                .flatten()
        })
        .then(move |loaded| match loaded {
            Some(doc) => Task::done(Message::Design(DesignMessage::CoachSynced {
                path: display.clone(),
                doc,
                action: action.clone(),
                step_title: step_title.clone(),
                instruction: instruction.clone(),
                demo_layer_name: demo_layer_name.clone(),
                practice_layer_name: practice_layer_name.clone(),
                critique_layer_name: critique_layer_name.clone(),
                recommended_tool,
                recommended_preset,
                recommended_color,
                recommended_radius,
            })),
            None => Task::none(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_coach_synced(
        &mut self,
        path: String,
        mut doc: DesignDocument,
        action: String,
        step_title: String,
        instruction: String,
        demo_layer_name: String,
        practice_layer_name: String,
        critique_layer_name: String,
        recommended_tool: Option<DesignTool>,
        recommended_preset: Option<BrushPresetId>,
        recommended_color: Option<Rgba8>,
        recommended_radius: Option<f32>,
    ) -> Task<Message> {
        self.state.active_dock = ActiveDock::Design;
        doc.share_identical_tiles_from(&self.state.design_studio.doc);
        self.state.design_studio.push_undo();
        self.state.design_studio.current_path = Some(path.clone());
        self.state.design_studio.doc = doc;
        self.state.design_studio.dirty = false;
        self.state.design_studio.error = None;
        self.state.design_studio.pen_draft.clear();

        let coach = &mut self.state.design_studio.coach;
        coach.active = true;
        coach.phase = action.clone();
        coach.step_title = step_title.clone();
        coach.instruction = instruction.clone();
        coach.demo_layer_name = demo_layer_name.clone();
        coach.practice_layer_name = practice_layer_name.clone();
        coach.critique_layer_name = critique_layer_name.clone();

        if let Some(t) = recommended_tool {
            self.state.design_studio.tool = t;
        }
        if let Some(preset) = recommended_preset {
            self.state.design_studio.apply_brush_preset(preset);
        }
        if let Some(c) = recommended_color {
            self.state.design_studio.brush_color = c;
            self.state.design_studio.active_fill = c;
            self.state.design_studio.hsv = crate::state::rgb_to_hsv(c);
        }
        if let Some(r) = recommended_radius {
            self.state.design_studio.brush_radius = r;
            self.state.design_studio.brush.radius = r;
        }

        let target_layer_name = match action.as_str() {
            "practice" | "next_step" => &practice_layer_name,
            "critique" => &critique_layer_name,
            _ => &demo_layer_name,
        };
        if let Some(node) = self
            .state
            .design_studio
            .doc
            .layers
            .iter()
            .rev()
            .find(|n| &n.name == target_layer_name)
        {
            self.state.design_studio.set_single_selection(Some(node.id.clone()));
        }

        if action == "practice" {
            self.state.design_studio.reveal_anim = None;
        } else if self.state.design_studio.doc.layers.len() > 1 && action == "critique" {
            let total = self.state.design_studio.doc.layers.len();
            self.state.design_studio.reveal_anim =
                DesignRevealAnim::start(total.saturating_sub(1), total, false);
        }

        self.state.design_studio.ensure_valid_selection();
        self.state.design_studio.mark_changed(true);
        let name = workspace_basename(&path);
        let note = match action.as_str() {
            "practice" => format!("轮到你画了：{step_title}（已选中「{practice_layer_name}」）"),
            "critique" => format!("AI 红笔批改已就绪：{step_title}"),
            _ => format!("私教示范：{step_title} · {name}"),
        };
        self.state.design_studio.notice = Some(note.clone());
        self.notify_toast(note, false)
    }

    pub(super) fn load_brush_library_task(&self) -> Task<Message> {
        let dir = design_brushes_dir();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || rust_design::load_brushes_from_dir(&dir))
                    .await
                    .unwrap_or_default()
            },
            |brushes| Message::Design(DesignMessage::BrushLibraryLoaded(brushes)),
        )
    }

    pub(super) fn handle_import_brush_pack(&self) -> Task<Message> {
        let dir = design_brushes_dir();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<(usize, Vec<rust_design::ImportedBrush>), String> {
                    let picked = pick_local_files_dialog();
                    if picked.is_empty() {
                        return Ok((0, rust_design::load_brushes_from_dir(&dir)));
                    }
                    std::fs::create_dir_all(&dir)
                        .map_err(|e| format!("创建笔刷目录失败：{e}"))?;
                    let mut imported_count = 0usize;
                    for raw in picked {
                        let src = PathBuf::from(strip_verbatim_prefix(&raw));
                        let ext = src
                            .extension()
                            .and_then(|e| e.to_str())
                            .map(|e| e.to_ascii_lowercase())
                            .unwrap_or_default();
                        if !matches!(ext.as_str(), "bundle" | "kpp" | "gbr" | "gih" | "abr") {
                            continue;
                        }
                        let parsed = rust_design::load_brush_file(&src)
                            .map_err(|e| format!("解析笔刷文件失败：{e:#}"))?;
                        if let Some(fname) = src.file_name() {
                            let dst = dir.join(fname);
                            if src != dst {
                                std::fs::copy(&src, &dst)
                                    .map_err(|e| format!("安装笔刷文件失败：{e}"))?;
                            }
                        }
                        imported_count += parsed.len();
                    }
                    let all = rust_design::load_brushes_from_dir(&dir);
                    Ok((imported_count, all))
                })
                .await
                .unwrap_or_else(|e| Err(format!("导入笔刷异常：{e}")))
            },
            |res| Message::Design(DesignMessage::BrushPackImported(res)),
        )
    }

    pub(super) fn handle_select_imported_brush(&mut self, id: String) -> Task<Message> {
        if let Some(imp) = self
            .state
            .design_studio
            .imported_brushes
            .iter()
            .find(|b| b.id == id)
            .cloned()
        {
            self.state.design_studio.active_imported_brush_id = Some(imp.id.clone());
            self.state.design_studio.brush = imp.settings;
            self.state.design_studio.brush_radius = imp.settings.radius;
            self.state.design_studio.brush_hardness = imp.settings.hardness;
            self.state.design_studio.tool = if imp.is_eraser {
                DesignTool::Eraser
            } else {
                DesignTool::Brush
            };
            self.state.design_studio.notice = Some(format!("已切换笔刷：{}", imp.name));
        }
        Task::none()
    }
}

fn parse_coach_tool(raw: &str) -> Option<DesignTool> {
    parse_design_tool_name(raw)
}

pub(super) fn parse_design_tool_name(raw: &str) -> Option<DesignTool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "select" => Some(DesignTool::Select),
        "direct_select" | "anchor" => Some(DesignTool::DirectSelect),
        "crop" => Some(DesignTool::Crop),
        "pen" => Some(DesignTool::Pen),
        "pencil" => Some(DesignTool::Pencil),
        "rect" => Some(DesignTool::Rect),
        "ellipse" => Some(DesignTool::Ellipse),
        "line" => Some(DesignTool::Line),
        "text" => Some(DesignTool::Text),
        "brush" => Some(DesignTool::Brush),
        "eraser" => Some(DesignTool::Eraser),
        "hand" => Some(DesignTool::Hand),
        _ => None,
    }
}

pub(super) fn parse_design_inspector_tab(raw: &str) -> Option<crate::state::DesignInspectorTab> {
    use crate::state::DesignInspectorTab;
    match raw.trim().to_ascii_lowercase().as_str() {
        "properties" | "props" => Some(DesignInspectorTab::Properties),
        "handoff" | "inspect" | "proto" | "lanhu" => Some(DesignInspectorTab::Handoff),
        "brushes" | "brush" => Some(DesignInspectorTab::Brushes),
        "region" | "region_fill" | "shading" => Some(DesignInspectorTab::RegionFill),
        "svg" | "source" => Some(DesignInspectorTab::SvgSource),
        _ => None,
    }
}

pub(super) fn parse_design_focus_target(
    params: &serde_json::Value,
) -> Option<crate::state::DesignFocusTarget> {
    if let Some(arr) = params["focus_rect"].as_array()
        && arr.len() == 4
    {
        let x = arr[0].as_f64()? as f32;
        let y = arr[1].as_f64()? as f32;
        let w = arr[2].as_f64()? as f32;
        let h = arr[3].as_f64()? as f32;
        if w > 1.0 && h > 1.0 {
            return Some(crate::state::DesignFocusTarget::Rect([x, y, w, h]));
        }
    }
    if let Some(arr) = params["center"].as_array()
        && arr.len() >= 2
    {
        let x = arr[0].as_f64()? as f32;
        let y = arr[1].as_f64()? as f32;
        return Some(crate::state::DesignFocusTarget::Point([x, y]));
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub(super) fn apply_design_focus_options_ext(
    st: &mut crate::state::DesignStudioState,
    layer_id: Option<String>,
    tool: Option<DesignTool>,
    zoom: Option<f32>,
    focus_target: Option<crate::state::DesignFocusTarget>,
    inspector_tab: Option<crate::state::DesignInspectorTab>,
    show_left_panel: Option<bool>,
    show_inspector: Option<bool>,
) {
    if let Some(id) = layer_id
        && st.doc.find_node(&id).is_some()
    {
        st.set_single_selection(Some(id));
    }
    if let Some(t) = tool {
        st.tool = t;
    }
    if let Some(z) = zoom {
        st.zoom = z.clamp(0.25, 4.0);
    }
    match focus_target {
        Some(crate::state::DesignFocusTarget::Rect([rx, ry, rw, rh])) if rw > 1.0 && rh > 1.0 => {
            st.focus_doc_center = Some([rx + rw * 0.5, ry + rh * 0.5]);
            st.pan = [0.0, 0.0];
            if zoom.is_none() {
                let aw = st.doc.artboard.width.max(1.0);
                let ah = st.doc.artboard.height.max(1.0);
                st.zoom = ((aw / rw).min(ah / rh) * 0.72).clamp(0.5, 4.0);
            }
        }
        Some(crate::state::DesignFocusTarget::Point([cx, cy])) => {
            st.focus_doc_center = Some([cx, cy]);
            st.pan = [0.0, 0.0];
        }
        _ => {
            if zoom.is_some_and(|z| z <= 1.05) {
                st.focus_doc_center = None;
                st.pan = [0.0, 0.0];
            }
        }
    }
    if let Some(tab) = inspector_tab {
        st.inspector_tab = tab;
    }
    if let Some(v) = show_left_panel {
        st.show_left_panel = v;
    }
    if let Some(v) = show_inspector {
        st.show_inspector = v;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_ai_design_reload_ext(
    resolved: PathBuf,
    display: String,
    layer_id: Option<String>,
    tool: Option<DesignTool>,
    zoom: Option<f32>,
    focus_target: Option<crate::state::DesignFocusTarget>,
    inspector_tab: Option<crate::state::DesignInspectorTab>,
    show_left_panel: Option<bool>,
    show_inspector: Option<bool>,
    source_tool: String,
    message: Option<String>,
) -> Task<Message> {
    Task::future(async move {
        let path_str = resolved.to_string_lossy().into_owned();
        tokio::task::spawn_blocking(move || load_design_doc_sync(path_str))
            .await
            .ok()
            .flatten()
    })
    .then(move |loaded| match loaded {
        Some(doc) => Task::done(Message::Design(DesignMessage::AiSyncedReload {
            path: display.clone(),
            doc,
            layer_id: layer_id.clone(),
            tool,
            zoom,
            focus_target,
            inspector_tab,
            show_left_panel,
            show_inspector,
            source_tool: source_tool.clone(),
            message: message.clone(),
        })),
        None => Task::none(),
    })
}

fn resolve_design_file_path(ws: &str, raw: &str) -> PathBuf {
    let clean = strip_verbatim_prefix(raw);
    let p = Path::new(&clean);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    if !ws.trim().is_empty() {
        let in_ws = Path::new(ws).join(p);
        if in_ws.is_file() {
            return in_ws;
        }
        let in_chat = chat_assets_dir().join(p);
        if in_chat.is_file() {
            return in_chat;
        }
        return in_ws;
    }
    let in_chat = chat_assets_dir().join(p);
    if in_chat.is_file() {
        in_chat
    } else {
        p.to_path_buf()
    }
}
