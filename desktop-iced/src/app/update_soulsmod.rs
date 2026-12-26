//! Update handlers for Smithbox-grade SoulsMod Studio (魂游 Mod 工坊).

use crate::QuickAgentApp;
use crate::state::*;
use iced::Task;
use serde_json::{Map, Value, json};

const ROW_PAGE_SIZE: usize = 80;

impl QuickAgentApp {
    pub(crate) fn update_soulsmod(&mut self, msg: SoulsModMessage) -> Task<Message> {
        match msg {
            SoulsModMessage::Enter => {
                self.state.active_dock = ActiveDock::SoulsMod;
                self.state.last_office_dock = Some(ActiveDock::SoulsMod);
                self.state.studio_home_slot = None;
                self.update_soulsmod(SoulsModMessage::RefreshState)
            }
            SoulsModMessage::RefreshState => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.busy = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_get_state().map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::StateLoaded(r)),
                )
            }
            SoulsModMessage::StateLoaded(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(snap) => {
                        self.state.soulsmod_studio.last_error = None;
                        let focus_table = snap["focus_table"].as_str().map(ToOwned::to_owned);
                        let focus_row = snap["focus_row_id"].as_i64();
                        self.state.soulsmod_studio.sync_fields_from_snapshot(&snap);
                        self.state.soulsmod_studio.snapshot = Some(snap);

                        // Auto-sync into AI's focused table & row so live AI edits are immediately visible!
                        let mut follow = Vec::new();
                        if let Some(ft) = focus_table {
                            let need_table = self.state.soulsmod_studio.selected_table.as_deref() != Some(ft.as_str())
                                || self.state.soulsmod_studio.row_list.is_empty();
                            if need_table {
                                self.state.soulsmod_studio.selected_table = Some(ft.clone());
                                self.state.soulsmod_studio.row_offset = 0;
                                follow.push(self.fetch_param_rows());
                            }
                            if let Some(rid) = focus_row {
                                self.state.soulsmod_studio.selected_row_id = Some(rid);
                                follow.push(self.fetch_param_row_detail(ft, rid));
                            }
                        }
                        if !follow.is_empty() {
                            return Task::batch(follow);
                        }
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::ActionPoll(res) => {
                self.state.soulsmod_studio.action_polling = false;
                let Ok(val) = res else {
                    return Task::none();
                };
                if let Some(seq) = val["latest_seq"].as_u64() {
                    if seq > self.state.soulsmod_studio.action_seq {
                        self.state.soulsmod_studio.action_seq = seq;
                    }
                }
                let mut should_refresh = false;
                let mut should_focus = false;
                if let Some(actions) = val["actions"].as_array() {
                    for act in actions {
                        let seq = act["seq"].as_u64().unwrap_or(0);
                        if seq > self.state.soulsmod_studio.action_seq {
                            self.state.soulsmod_studio.action_seq = seq;
                        }
                        should_refresh = true;
                        let focus = act["params"]["focus"]
                            .as_bool()
                            .or_else(|| act["payload"]["focus"].as_bool())
                            .unwrap_or(false);
                        if focus {
                            should_focus = true;
                        }
                    }
                }
                if should_focus {
                    self.state.active_dock = ActiveDock::SoulsMod;
                    self.state.last_office_dock = Some(ActiveDock::SoulsMod);
                    self.state.studio_home_slot = None;
                }
                if should_refresh {
                    self.update_soulsmod(SoulsModMessage::RefreshState)
                } else {
                    Task::none()
                }
            }
            SoulsModMessage::SetTab(tab) => {
                self.state.soulsmod_studio.active_tab = tab;
                Task::none()
            }
            SoulsModMessage::ToggleConfigStrip => {
                self.state.soulsmod_studio.show_config_strip =
                    !self.state.soulsmod_studio.show_config_strip;
                Task::none()
            }
            SoulsModMessage::SetRadarFilter(f) => {
                self.state.soulsmod_studio.radar_filter = f;
                Task::none()
            }
            SoulsModMessage::FieldChanged(field, val) => {
                let st = &mut self.state.soulsmod_studio;
                match field {
                    SoulsModField::VanillaDir => st.vanilla_dir = val,
                    SoulsModField::ModADir => st.mod_a_dir = val,
                    SoulsModField::ModBDir => st.mod_b_dir = val,
                    SoulsModField::OutputDir => st.output_dir = val,
                    SoulsModField::ToolsDir => st.tools_dir = val,
                    SoulsModField::RadarQuery => st.radar_query = val,
                    SoulsModField::ParamQuery => st.param_query = val,
                    SoulsModField::RowQuery => {
                        st.row_query = val;
                        st.row_offset = 0;
                        return self.fetch_param_rows();
                    }
                    SoulsModField::FieldQuery => st.field_query = val,
                    SoulsModField::EditRowName => st.edit_row_name = val,
                    SoulsModField::CloneNewId => st.clone_new_id = val,
                    SoulsModField::CsvPath => st.csv_path = val,
                    SoulsModField::HksQuery => st.hks_query = val,
                    SoulsModField::ContainerPath => st.container_path = val,
                    SoulsModField::ContainerQuery => st.container_query = val,
                }
                Task::none()
            }
            SoulsModMessage::ConfigureAndScan => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.status_text = "正在解析 regulation.bin、BND4 容器与 HKS 内存槽位…".into();
                let cfg_payload = json!({
                    "action": "configure",
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                    "mod_b_dir": st.mod_b_dir,
                    "output_dir": st.output_dir,
                    "tools_dir": st.tools_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(cfg_payload)
                                .and_then(|_| client.soulsmod_action(json!({ "action": "scan" })))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::StateLoaded(r)),
                )
            }
            // === Smithbox 3-Column Param Editor ===
            SoulsModMessage::SetParamSource(src) => {
                self.state.soulsmod_studio.param_source = src;
                self.state.soulsmod_studio.row_offset = 0;
                self.fetch_param_rows()
            }
            SoulsModMessage::ToggleOnlyDiffTables => {
                self.state.soulsmod_studio.param_only_diff_tables =
                    !self.state.soulsmod_studio.param_only_diff_tables;
                Task::none()
            }
            SoulsModMessage::InspectTable(table_name) => {
                self.state.soulsmod_studio.active_tab = "params".into();
                self.state.soulsmod_studio.selected_table = Some(table_name);
                self.state.soulsmod_studio.row_offset = 0;
                self.state.soulsmod_studio.selected_row_id = None;
                self.state.soulsmod_studio.row_detail = None;
                self.fetch_param_rows()
            }
            SoulsModMessage::RowListLoaded(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        self.state.soulsmod_studio.row_list_total =
                            v["total_matched"].as_u64().unwrap_or(0) as usize;
                        self.state.soulsmod_studio.row_list =
                            v["rows"].as_array().cloned().unwrap_or_default();
                        if let Some(p) = v["active_regulation_path"].as_str() {
                            self.state.soulsmod_studio.active_regulation_path = Some(p.to_owned());
                        }
                        // Auto-select first row if none selected
                        if self.state.soulsmod_studio.selected_row_id.is_none() {
                            if let (Some(tname), Some(first_id)) = (
                                self.state.soulsmod_studio.selected_table.clone(),
                                self.state.soulsmod_studio.row_list.first().and_then(|r| r["id"].as_i64()),
                            ) {
                                self.state.soulsmod_studio.selected_row_id = Some(first_id);
                                return self.fetch_param_row_detail(tname, first_id);
                            }
                        }
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::SetRowFilter(f) => {
                self.state.soulsmod_studio.row_filter = f;
                self.state.soulsmod_studio.row_offset = 0;
                self.fetch_param_rows()
            }
            SoulsModMessage::RowPageDelta(delta) => {
                let cur = self.state.soulsmod_studio.row_offset as isize;
                let max_off = self
                    .state
                    .soulsmod_studio
                    .row_list_total
                    .saturating_sub(1) as isize;
                let next = (cur + delta * ROW_PAGE_SIZE as isize).clamp(0, max_off) as usize;
                self.state.soulsmod_studio.row_offset = next;
                self.fetch_param_rows()
            }
            SoulsModMessage::SelectRow(row_id) => {
                self.state.soulsmod_studio.selected_row_id = Some(row_id);
                if let Some(tname) = self.state.soulsmod_studio.selected_table.clone() {
                    self.fetch_param_row_detail(tname, row_id)
                } else {
                    Task::none()
                }
            }
            SoulsModMessage::RowDetailLoaded(res) => {
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        self.state.soulsmod_studio.load_row_detail(v);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::ToggleFieldNonZero => {
                self.state.soulsmod_studio.field_only_nonzero =
                    !self.state.soulsmod_studio.field_only_nonzero;
                Task::none()
            }
            SoulsModMessage::ToggleFieldOnlyDiff => {
                self.state.soulsmod_studio.field_only_diff =
                    !self.state.soulsmod_studio.field_only_diff;
                Task::none()
            }
            SoulsModMessage::FieldEditChanged(fname, val) => {
                self.state.soulsmod_studio.field_edits.insert(fname, val);
                Task::none()
            }
            SoulsModMessage::ApplyRowEdits => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let Some(row_id) = self.state.soulsmod_studio.selected_row_id else {
                    return Task::none();
                };
                let mut changed = Map::new();
                for (k, v) in &self.state.soulsmod_studio.field_edits {
                    if self.state.soulsmod_studio.field_originals.get(k) != Some(v) {
                        changed.insert(k.clone(), Value::String(v.clone()));
                    }
                }
                let new_name = self.state.soulsmod_studio.edit_row_name.clone();
                self.run_param_mutation(json!({
                    "action": "param_edit_row",
                    "table": table,
                    "row_id": row_id,
                    "new_name": new_name,
                    "fields": changed,
                }))
            }
            SoulsModMessage::CloneRow => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let Ok(new_id) = self.state.soulsmod_studio.clone_new_id.trim().parse::<i64>() else {
                    self.state.soulsmod_studio.last_error = Some("请在「新行 ID」输入框填写整数 ID".into());
                    return Task::none();
                };
                let src_id = self.state.soulsmod_studio.selected_row_id;
                self.state.soulsmod_studio.selected_row_id = Some(new_id);
                self.run_param_mutation(json!({
                    "action": "param_clone_row",
                    "table": table,
                    "source_row_id": src_id,
                    "new_row_id": new_id,
                }))
            }
            SoulsModMessage::DeleteRow => {
                let (Some(table), Some(row_id)) = (
                    self.state.soulsmod_studio.selected_table.clone(),
                    self.state.soulsmod_studio.selected_row_id,
                ) else {
                    return Task::none();
                };
                self.state.soulsmod_studio.selected_row_id = None;
                self.state.soulsmod_studio.row_detail = None;
                self.run_param_mutation(json!({
                    "action": "param_delete_row",
                    "table": table,
                    "row_id": row_id,
                }))
            }
            SoulsModMessage::ApplySideRow(side) => {
                let (Some(table), Some(row_id)) = (
                    self.state.soulsmod_studio.selected_table.clone(),
                    self.state.soulsmod_studio.selected_row_id,
                ) else {
                    return Task::none();
                };
                self.run_param_mutation(json!({
                    "action": "param_apply_side",
                    "table": table,
                    "row_id": row_id,
                    "side": side,
                }))
            }
            SoulsModMessage::ApplySideField(side, field) => {
                let (Some(table), Some(row_id)) = (
                    self.state.soulsmod_studio.selected_table.clone(),
                    self.state.soulsmod_studio.selected_row_id,
                ) else {
                    return Task::none();
                };
                self.run_param_mutation(json!({
                    "action": "param_apply_side",
                    "table": table,
                    "row_id": row_id,
                    "side": side,
                    "field": field,
                }))
            }
            SoulsModMessage::SaveRegulation => {
                self.run_param_mutation(json!({ "action": "param_save" }))
            }
            SoulsModMessage::ExportTableCsv => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let p = self.state.soulsmod_studio.csv_path.trim().to_owned();
                self.run_param_mutation(json!({
                    "action": "param_export_csv",
                    "table": table,
                    "path": if p.is_empty() { Value::Null } else { json!(p) },
                }))
            }
            SoulsModMessage::ImportTableCsv => {
                let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
                    return Task::none();
                };
                let p = self.state.soulsmod_studio.csv_path.trim().to_owned();
                self.run_param_mutation(json!({
                    "action": "param_import_csv",
                    "table": table,
                    "path": if p.is_empty() { Value::Null } else { json!(p) },
                }))
            }
            SoulsModMessage::ParamMutationDone(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        if let Some(p) = v["path"].as_str() {
                            self.state.soulsmod_studio.csv_path = p.to_owned();
                        }
                        let mut tasks = vec![self.update_soulsmod(SoulsModMessage::RefreshState)];
                        if let Some(tname) = self.state.soulsmod_studio.selected_table.clone() {
                            tasks.push(self.fetch_param_rows());
                            if let Some(rid) = self.state.soulsmod_studio.selected_row_id {
                                tasks.push(self.fetch_param_row_detail(tname, rid));
                            }
                        }
                        return Task::batch(tasks);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            // === Tab 3: HKS Studio ===
            SoulsModMessage::RunHksAudit => {
                let (Some(pa), Some(pb)) = (
                    find_hks_file(&self.state.soulsmod_studio.mod_a_dir),
                    find_hks_file(&self.state.soulsmod_studio.mod_b_dir),
                ) else {
                    self.state.soulsmod_studio.last_error = Some("未在 Mod A 与 Mod B 目录中同时找到 c0000.hks".into());
                    return Task::none();
                };
                let pv = find_hks_file(&self.state.soulsmod_studio.vanilla_dir);
                self.run_param_mutation(json!({
                    "action": "hks_audit",
                    "mod_a_hks": pa,
                    "mod_b_hks": pb,
                    "vanilla_hks": pv,
                    "prefer": "a",
                }))
            }
            SoulsModMessage::InspectHksFunction(fn_name) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.selected_hks_fn = Some(fn_name.clone());
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({
                                    "action": "hks_inspect_function",
                                    "function_name": fn_name,
                                }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::HksFnLoaded(r)),
                )
            }
            SoulsModMessage::HksFnLoaded(res) => {
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.hks_fn_detail = Some(v);
                        self.state.soulsmod_studio.last_error = None;
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::ApplyHksSide(side) => {
                let (Some(fn_name), Some(detail)) = (
                    self.state.soulsmod_studio.selected_hks_fn.clone(),
                    self.state.soulsmod_studio.hks_fn_detail.as_ref(),
                ) else {
                    return Task::none();
                };
                let body_key = if side == "b" { "mod_b_body" } else { "mod_a_body" };
                let Some(body) = detail[body_key].as_str().map(ToOwned::to_owned) else {
                    self.state.soulsmod_studio.last_error = Some("所选侧不含该函数实现".into());
                    return Task::none();
                };
                self.run_param_mutation(json!({
                    "action": "hks_merge_function",
                    "function_name": fn_name,
                    "new_body": body,
                }))
            }
            SoulsModMessage::GenerateWeaponList => {
                let Some(reg_path) = self
                    .state
                    .soulsmod_studio
                    .active_regulation_path
                    .clone()
                    .or_else(|| find_configured_regulation(&self.state.soulsmod_studio))
                else {
                    self.state.soulsmod_studio.last_error = Some("未找到 regulation.bin".into());
                    return Task::none();
                };
                let out_lua = if self.state.soulsmod_studio.output_dir.trim().is_empty() {
                    Value::Null
                } else {
                    json!(format!(
                        "{}/mod/WeaponIDList.lua",
                        self.state.soulsmod_studio.output_dir.trim().trim_end_matches(['/', '\\'])
                    ))
                };
                self.run_param_mutation(json!({
                    "action": "generate_weapon_list_lua",
                    "regulation_path": reg_path,
                    "write_to": out_lua,
                }))
            }
            // === Tab 4: BND4 Container Explorer & FLVER2 → Studio3D Bridge ===
            SoulsModMessage::BrowseContainer(path) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.active_tab = "containers".into();
                self.state.soulsmod_studio.container_path = path.clone();
                self.state.soulsmod_studio.busy = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({
                                    "action": "container_io",
                                    "op": "inspect",
                                    "container_path": path,
                                }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::ContainerLoaded(r)),
                )
            }
            SoulsModMessage::ContainerLoaded(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.container_detail = Some(v);
                        self.state.soulsmod_studio.last_error = None;
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::UnpackContainer(path) => {
                let stem = std::path::Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("container")
                    .replace('.', "_");
                let base = if self.state.soulsmod_studio.output_dir.trim().is_empty() {
                    std::env::temp_dir()
                        .join("quickagent-soulsmod-unpack")
                        .to_string_lossy()
                        .replace('\\', "/")
                } else {
                    format!(
                        "{}/unpacked",
                        self.state.soulsmod_studio.output_dir.trim().trim_end_matches(['/', '\\'])
                    )
                };
                self.run_param_mutation(json!({
                    "action": "container_io",
                    "op": "unpack",
                    "container_path": path,
                    "out_dir": format!("{base}/{stem}"),
                }))
            }
            SoulsModMessage::SendFlverToStudio3D(container_path, entry_idx) => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.busy = true;
                self.state.soulsmod_studio.last_error = None;
                self.state.soulsmod_studio.status_text = "正在纯 Rust 解析 FLVER2 网格并送入 Studio3D…".into();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({
                                    "action": "flver_export_obj",
                                    "container_path": container_path,
                                    "entry_index": entry_idx,
                                }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::FlverExported(r)),
                )
            }
            SoulsModMessage::FlverExported(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        if let Some(obj_path) = v["output_obj_path"].as_str().map(ToOwned::to_owned) {
                            let verts = v["vertex_count"].as_u64().unwrap_or(0);
                            let tris = v["triangle_count"].as_u64().unwrap_or(0);
                            self.state.soulsmod_studio.last_exported_obj = Some(obj_path.clone());
                            self.state.soulsmod_studio.status_text = format!(
                                "FLVER2 已送入 Studio3D（{verts} 顶点 · {tris} 面）"
                            );
                            // Switch straight into Studio3D and load the extracted Elden Ring OBJ!
                            self.state.active_dock = ActiveDock::Studio3D;
                            self.state.last_office_dock = Some(ActiveDock::Studio3D);
                            self.state.studio_home_slot = None;
                            let state = &mut self.state.studio3d;
                            state.import_asset_request = state.import_asset_request.wrapping_add(1);
                            let request = state.import_asset_request;
                            let doc_gen = state.document_generation;
                            return self.update_studio3d(Studio3DMessage::ImportAssetPath {
                                request,
                                doc_gen,
                                path: Some(obj_path),
                            });
                        }
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::BuildPack => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                self.state.soulsmod_studio.busy = true;
                self.state.soulsmod_studio.last_error = None;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client
                                .soulsmod_action(json!({ "action": "build_pack", "prefer": "a" }))
                                .map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::PackBuilt(r)),
                )
            }
            SoulsModMessage::PackBuilt(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        let out = v["output_mod_dir"].as_str().unwrap_or("");
                        self.state.soulsmod_studio.status_text =
                            format!("ModEngine 整合包已生成：{out}");
                        self.state.soulsmod_studio.active_tab = "containers".into();
                        return self.update_soulsmod(SoulsModMessage::RefreshState);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
            SoulsModMessage::RunDiagnose => {
                let Some(client) = self.state.client.clone() else {
                    return Task::none();
                };
                let st = &mut self.state.soulsmod_studio;
                st.busy = true;
                st.last_error = None;
                st.active_tab = "diagnose".into();
                st.status_text = "正在执行 6 维整合包体检（容器/Oodle/Havok/DLL/HKS/ME3崩溃日志）…".into();
                let payload = json!({
                    "action": "diagnose_pack",
                    "pack_dir": st.output_dir,
                    "vanilla_dir": st.vanilla_dir,
                    "mod_a_dir": st.mod_a_dir,
                });
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            client.soulsmod_action(payload).map_err(|e| e.to_string())
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    |r| Message::SoulsMod(SoulsModMessage::DiagnoseDone(r)),
                )
            }
            SoulsModMessage::DiagnoseDone(res) => {
                self.state.soulsmod_studio.busy = false;
                match res {
                    Ok(v) => {
                        self.state.soulsmod_studio.last_error = None;
                        let errs = v["error_count"].as_u64().unwrap_or(0);
                        let warns = v["warning_count"].as_u64().unwrap_or(0);
                        let oks = v["passed_count"].as_u64().unwrap_or(0);
                        self.state.soulsmod_studio.status_text =
                            format!("深度体检完成：{errs} 阻断 · {warns} 警告 · {oks} 通过");
                        self.state.soulsmod_studio.last_diagnosis = Some(v);
                        self.state.soulsmod_studio.active_tab = "diagnose".into();
                        return self.update_soulsmod(SoulsModMessage::RefreshState);
                    }
                    Err(e) => {
                        self.state.soulsmod_studio.last_error = Some(e);
                    }
                }
                Task::none()
            }
        }
    }

    fn fetch_param_rows(&mut self) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let Some(table) = self.state.soulsmod_studio.selected_table.clone() else {
            return Task::none();
        };
        let source = self.state.soulsmod_studio.param_source.clone();
        let query = self.state.soulsmod_studio.row_query.clone();
        let filter = self.state.soulsmod_studio.row_filter.clone();
        let offset = self.state.soulsmod_studio.row_offset;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client
                        .soulsmod_action(json!({
                            "action": "param_list_rows",
                            "table": table,
                            "source": source,
                            "query": query,
                            "filter": filter,
                            "offset": offset,
                            "limit": ROW_PAGE_SIZE,
                        }))
                        .map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| Message::SoulsMod(SoulsModMessage::RowListLoaded(r)),
        )
    }

    fn fetch_param_row_detail(&mut self, table: String, row_id: i64) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let source = self.state.soulsmod_studio.param_source.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client
                        .soulsmod_action(json!({
                            "action": "param_get_row",
                            "table": table,
                            "row_id": row_id,
                            "source": source,
                        }))
                        .map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| Message::SoulsMod(SoulsModMessage::RowDetailLoaded(r)),
        )
    }

    fn run_param_mutation(&mut self, payload: Value) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        self.state.soulsmod_studio.busy = true;
        self.state.soulsmod_studio.last_error = None;
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    client.soulsmod_action(payload).map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            |r| Message::SoulsMod(SoulsModMessage::ParamMutationDone(r)),
        )
    }
}

fn find_configured_regulation(st: &SoulsModStudioState) -> Option<String> {
    for raw in [&st.output_dir, &st.mod_a_dir, &st.mod_b_dir, &st.vanilla_dir] {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let base = std::path::Path::new(trimmed);
        for candidate in [base.join("mod").join("regulation.bin"), base.join("regulation.bin")] {
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    None
}

fn find_hks_file(dir: &str) -> Option<String> {
    let trimmed = dir.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = std::path::Path::new(trimmed);
    for cand in [
        base.join("mod").join("action").join("script").join("c0000.hks"),
        base.join("action").join("script").join("c0000.hks"),
    ] {
        if cand.is_file() {
            return Some(cand.to_string_lossy().replace('\\', "/"));
        }
    }
    None
}
