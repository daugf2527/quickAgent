//! Thread-safe global SoulsMod Studio workspace singleton shared between
//! backend AI tools (`soulsmod__*`), HTTP routes, and `desktop-iced` Mod Studio UI.
//! Maintains in-memory cached `RegulationFile` + `ParamDefLayout` instances for instant
//! Smithbox-grade 3-column param editing, 3-way field diffing, CSV I/O, HKS inspection,
//! container browsing, and FLVER2 → Studio3D mesh extraction.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{OnceLock, RwLock},
};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    dcx::{clean_path_display, discover_toolchain},
    diagnose::{DiagnoseReport, diagnose_mod_pack},
    flver::extract_flver_to_obj,
    hks_audit::{audit_and_merge_hks, parse_hks, replace_hks_function},
    pipeline::{
        ModProjectConfig, RegistryScanResult, build_modengine_pack, repack_container_from_dir,
        scan_mod_registry, unpack_container_to_dir,
    },
    regulation::{
        ParamDefLayout, ParamRow, RegulationFile, export_table_csv, generate_weapon_id_list_lua,
        import_table_csv, load_paramdef, merge_regulations,
    },
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SoulsModSnapshot {
    pub revision: u64,
    pub active_tab: String, // "radar" | "params" | "hks" | "containers"
    pub config: ModProjectConfig,
    pub scan: Option<RegistryScanResult>,
    pub last_message: String,
    pub last_pack_output: Option<String>,
    pub merged_hks_preview_lines: usize,
    pub active_regulation_path: Option<String>,
    pub dirty_tables: Vec<String>,
    pub focus_table: Option<String>,
    pub focus_row_id: Option<i64>,
    pub activity_log: Vec<String>,
    pub last_exported_obj: Option<String>,
    pub last_diagnosis: Option<DiagnoseReport>,
}

#[derive(Default)]
struct InnerState {
    revision: u64,
    active_tab: String,
    config: ModProjectConfig,
    scan: Option<RegistryScanResult>,
    last_message: String,
    last_pack_output: Option<String>,
    merged_hks_buffer: Option<String>,
    hks_mod_a_path: Option<String>,
    hks_mod_b_path: Option<String>,
    // Cached in-memory regulations for instant Smithbox-style editing & 3-way compare
    active_reg_path: Option<String>,
    active_reg: Option<RegulationFile>,
    reg_a_path: Option<String>,
    reg_a: Option<RegulationFile>,
    reg_b_path: Option<String>,
    reg_b: Option<RegulationFile>,
    reg_v_path: Option<String>,
    reg_v: Option<RegulationFile>,
    paramdef_cache: BTreeMap<String, Option<ParamDefLayout>>,
    dirty_tables: BTreeSet<String>,
    focus_table: Option<String>,
    focus_row_id: Option<i64>,
    activity_log: Vec<String>,
    last_exported_obj: Option<String>,
    last_diagnosis: Option<DiagnoseReport>,
}

impl InnerState {
    fn log_activity(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        let ts = chrono::Local::now().format("%H:%M:%S");
        self.activity_log.push(format!("[{ts}] {s}"));
        if self.activity_log.len() > 40 {
            let drain = self.activity_log.len() - 40;
            self.activity_log.drain(0..drain);
        }
        self.last_message = s;
    }
}

pub struct SoulsModWorkspace {
    inner: RwLock<InnerState>,
}

static GLOBAL_WS: OnceLock<SoulsModWorkspace> = OnceLock::new();

pub fn global_workspace() -> &'static SoulsModWorkspace {
    GLOBAL_WS.get_or_init(|| {
        let tc = discover_toolchain(&[]);
        let vanilla_dir = tc.elden_ring_game_dir.clone();
        SoulsModWorkspace {
            inner: RwLock::new(InnerState {
                revision: 1,
                active_tab: "radar".into(),
                config: ModProjectConfig {
                    vanilla_dir,
                    mod_a_label: "Mod A (主包/法魂)".into(),
                    mod_b_label: "Mod B (弹刀/功能包)".into(),
                    toolchain: tc,
                    ..Default::default()
                },
                last_message:
                    "就绪：已自动探测本机法环原版与工具链，填入 Mod A / Mod B 即可扫描、可视化编辑参数或提取 3D 模型到 Studio3D。"
                        .into(),
                ..Default::default()
            }),
        }
    })
}

fn find_regulation_in_dir(dir: Option<&str>) -> Option<PathBuf> {
    let raw = dir?.trim();
    if raw.is_empty() {
        return None;
    }
    let base = Path::new(raw);
    if base.is_file() {
        return Some(base.to_path_buf());
    }
    for cand in [base.join("mod").join("regulation.bin"), base.join("regulation.bin")] {
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

fn find_hks_in_dir(dir: Option<&str>) -> Option<PathBuf> {
    let raw = dir?.trim();
    if raw.is_empty() {
        return None;
    }
    let base = Path::new(raw);
    for cand in [
        base.join("mod").join("action").join("script").join("c0000.hks"),
        base.join("action").join("script").join("c0000.hks"),
    ] {
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

impl SoulsModWorkspace {
    pub fn snapshot(&self) -> SoulsModSnapshot {
        let g = self.inner.read().unwrap();
        self.snapshot_locked(&g)
    }

    fn ensure_regulations_loaded(&self) -> Result<()> {
        let (cfg, need_a, need_b, need_v, need_act) = {
            let g = self.inner.read().unwrap();
            let pa = find_regulation_in_dir(g.config.mod_a_dir.as_deref())
                .map(|p| clean_path_display(&p));
            let pb = find_regulation_in_dir(g.config.mod_b_dir.as_deref())
                .map(|p| clean_path_display(&p));
            let pv = find_regulation_in_dir(g.config.vanilla_dir.as_deref())
                .map(|p| clean_path_display(&p));
            let pact = find_regulation_in_dir(g.config.output_dir.as_deref())
                .map(|p| clean_path_display(&p))
                .or_else(|| pa.clone())
                .or_else(|| pb.clone());
            (
                g.config.clone(),
                pa.filter(|p| g.reg_a_path.as_deref() != Some(p.as_str())),
                pb.filter(|p| g.reg_b_path.as_deref() != Some(p.as_str())),
                pv.filter(|p| g.reg_v_path.as_deref() != Some(p.as_str())),
                pact.filter(|p| g.active_reg.is_none() && g.active_reg_path.as_deref() != Some(p.as_str())),
            )
        };
        let loaded_a = need_a
            .as_ref()
            .and_then(|p| RegulationFile::load(Path::new(p), &cfg.toolchain).ok().map(|r| (p.clone(), r)));
        let loaded_b = need_b
            .as_ref()
            .and_then(|p| RegulationFile::load(Path::new(p), &cfg.toolchain).ok().map(|r| (p.clone(), r)));
        let loaded_v = need_v
            .as_ref()
            .and_then(|p| RegulationFile::load(Path::new(p), &cfg.toolchain).ok().map(|r| (p.clone(), r)));
        let loaded_act = need_act
            .as_ref()
            .and_then(|p| {
                if loaded_a.as_ref().map(|(pa, _)| pa == p).unwrap_or(false) {
                    loaded_a.as_ref().map(|(pa, r)| (pa.clone(), r.clone()))
                } else {
                    RegulationFile::load(Path::new(p), &cfg.toolchain).ok().map(|r| (p.clone(), r))
                }
            });

        let mut g = self.inner.write().unwrap();
        if let Some((p, r)) = loaded_a {
            g.reg_a_path = Some(p);
            g.reg_a = Some(r);
        }
        if let Some((p, r)) = loaded_b {
            g.reg_b_path = Some(p);
            g.reg_b = Some(r);
        }
        if let Some((p, r)) = loaded_v {
            g.reg_v_path = Some(p);
            g.reg_v = Some(r);
        }
        if let Some((p, r)) = loaded_act {
            g.active_reg_path = Some(p);
            g.active_reg = Some(r);
        } else if g.active_reg.is_none() {
            if let Some(ra) = g.reg_a.clone() {
                g.active_reg_path = g.reg_a_path.clone();
                g.active_reg = Some(ra);
            } else if let Some(rb) = g.reg_b.clone() {
                g.active_reg_path = g.reg_b_path.clone();
                g.active_reg = Some(rb);
            }
        }
        Ok(())
    }

    fn get_cached_paramdef(&self, param_type: &str) -> Option<ParamDefLayout> {
        {
            let g = self.inner.read().unwrap();
            if let Some(cached) = g.paramdef_cache.get(param_type) {
                return cached.clone();
            }
        }
        let pdx = { self.inner.read().unwrap().config.toolchain.paramdex_path.clone() };
        let loaded = pdx.as_deref().and_then(|p| load_paramdef(p, param_type));
        let mut g = self.inner.write().unwrap();
        g.paramdef_cache.insert(param_type.to_owned(), loaded.clone());
        loaded
    }

    pub fn apply_action(&self, payload: Value) -> Result<Value> {
        let action = payload["action"].as_str().unwrap_or("get_state");
        match action {
            "get_state" => Ok(serde_json::to_value(self.snapshot())?),
            "set_tab" => {
                let tab = payload["tab"].as_str().unwrap_or("radar").to_owned();
                let mut g = self.inner.write().unwrap();
                g.active_tab = tab;
                g.revision += 1;
                Ok(serde_json::to_value(self.snapshot_locked(&g))?)
            }
            "configure" => {
                let mut g = self.inner.write().unwrap();
                if let Some(v) = payload["vanilla_dir"].as_str() {
                    g.config.vanilla_dir = (!v.trim().is_empty()).then(|| clean_path_display(Path::new(v)));
                }
                if let Some(v) = payload["mod_a_dir"].as_str() {
                    g.config.mod_a_dir = (!v.trim().is_empty()).then(|| clean_path_display(Path::new(v)));
                }
                if let Some(v) = payload["mod_b_dir"].as_str() {
                    g.config.mod_b_dir = (!v.trim().is_empty()).then(|| clean_path_display(Path::new(v)));
                }
                if let Some(v) = payload["output_dir"].as_str() {
                    g.config.output_dir = (!v.trim().is_empty()).then(|| clean_path_display(Path::new(v)));
                }
                if let Some(v) = payload["mod_a_label"].as_str() {
                    if !v.trim().is_empty() {
                        g.config.mod_a_label = v.trim().to_owned();
                    }
                }
                if let Some(v) = payload["mod_b_label"].as_str() {
                    if !v.trim().is_empty() {
                        g.config.mod_b_label = v.trim().to_owned();
                    }
                }
                let mut extra = Vec::new();
                for opt in [&g.config.vanilla_dir, &g.config.mod_a_dir, &g.config.mod_b_dir] {
                    if let Some(s) = opt {
                        let p = PathBuf::from(s);
                        if let Some(parent) = p.parent() {
                            extra.push(parent.to_path_buf());
                        }
                        extra.push(p);
                    }
                }
                if let Some(tools_dir) = payload["tools_dir"].as_str() {
                    if !tools_dir.trim().is_empty() {
                        extra.push(PathBuf::from(tools_dir));
                    }
                }
                g.config.toolchain = discover_toolchain(&extra);
                if let Some(v) = payload["oo2core_dll"].as_str().filter(|s| !s.trim().is_empty()) {
                    g.config.toolchain.oo2core_dll = Some(clean_path_display(Path::new(v)));
                }
                if let Some(v) = payload["libzstd_dll"].as_str().filter(|s| !s.trim().is_empty()) {
                    g.config.toolchain.libzstd_dll = Some(clean_path_display(Path::new(v)));
                }
                if let Some(v) = payload["paramdex_path"].as_str().filter(|s| !s.trim().is_empty()) {
                    g.config.toolchain.paramdex_path = Some(clean_path_display(Path::new(v)));
                }
                // Invalidate cached regulations when directories change
                g.active_reg = None;
                g.active_reg_path = None;
                g.reg_a = None;
                g.reg_a_path = None;
                g.reg_b = None;
                g.reg_b_path = None;
                g.reg_v = None;
                g.reg_v_path = None;
                g.dirty_tables.clear();
                g.log_activity("已更新 Mod 路径与底层工具链探测");
                g.revision += 1;
                Ok(serde_json::to_value(self.snapshot_locked(&g))?)
            }
            "scan" => {
                let cfg = { self.inner.read().unwrap().config.clone() };
                let result = scan_mod_registry(&cfg)?;
                let _ = self.ensure_regulations_loaded();
                let mut g = self.inner.write().unwrap();
                let summary = format!(
                    "扫描完成：{} 个资产（{} 处冲突），regulation 表 {}/{} 个",
                    result.total_assets,
                    result.conflict_assets,
                    result.regulation_a_tables.len(),
                    result.regulation_b_tables.len()
                );
                g.scan = Some(result);
                g.log_activity(summary);
                g.revision += 1;
                Ok(serde_json::to_value(self.snapshot_locked(&g))?)
            }
            "inspect_regulation" => {
                let cfg = { self.inner.read().unwrap().config.clone() };
                let path_str = payload["path"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `path` to regulation.bin"))?;
                let reg = RegulationFile::load(Path::new(path_str), &cfg.toolchain)?;
                if let Some(table_name) = payload["table"].as_str() {
                    let table = reg
                        .tables
                        .get(table_name)
                        .ok_or_else(|| anyhow!("PARAM table `{table_name}` not found"))?;
                    let layout = self.get_cached_paramdef(&table.param_type);
                    let limit = payload["limit"].as_u64().unwrap_or(20).min(100) as usize;
                    let filter_id = payload["row_id"].as_i64();
                    let filter_name = payload["name_contains"]
                        .as_str()
                        .map(|s| s.to_ascii_lowercase());
                    let mut rows_out = Vec::new();
                    for row in table.rows.values() {
                        if let Some(fid) = filter_id {
                            if row.id != fid {
                                continue;
                            }
                        }
                        if let Some(ref sub) = filter_name {
                            if !row.name.to_ascii_lowercase().contains(sub) {
                                continue;
                            }
                        }
                        let fields = layout
                            .as_ref()
                            .map(|l| Value::Object(l.decode_row(row, 64)))
                            .unwrap_or_else(|| json!({ "_raw_len": row.data.len() }));
                        rows_out.push(json!({
                            "id": row.id,
                            "name": row.name,
                            "fields": fields,
                        }));
                        if rows_out.len() >= limit {
                            break;
                        }
                    }
                    {
                        let mut g = self.inner.write().unwrap();
                        g.active_tab = "params".into();
                        g.focus_table = Some(table_name.to_owned());
                        if let Some(fid) = filter_id {
                            g.focus_row_id = Some(fid);
                        }
                        g.revision += 1;
                    }
                    Ok(json!({
                        "path": clean_path_display(Path::new(path_str)),
                        "table": table.summary(),
                        "paramdex_loaded": layout.is_some(),
                        "rows": rows_out,
                    }))
                } else {
                    Ok(json!({
                        "path": clean_path_display(Path::new(path_str)),
                        "codec": format!("{:?}", reg.codec),
                        "table_count": reg.tables.len(),
                        "tables": reg.table_summaries(),
                    }))
                }
            }
            "param_list_rows" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let source = payload["source"].as_str().unwrap_or("active");
                let query = payload["query"].as_str().unwrap_or("").trim().to_ascii_lowercase();
                let filter = payload["filter"].as_str().unwrap_or("all");
                let offset = payload["offset"].as_u64().unwrap_or(0) as usize;
                let limit = payload["limit"].as_u64().unwrap_or(80).clamp(1, 300) as usize;

                let g = self.inner.read().unwrap();
                let reg = match source {
                    "a" => g.reg_a.as_ref().or(g.active_reg.as_ref()),
                    "b" => g.reg_b.as_ref(),
                    "vanilla" => g.reg_v.as_ref(),
                    _ => g.active_reg.as_ref().or(g.reg_a.as_ref()),
                }
                .ok_or_else(|| anyhow!("未加载对应的 regulation.bin（请先配置目录并扫描）"))?;
                let table = reg
                    .tables
                    .get(table_name)
                    .ok_or_else(|| anyhow!("参数表 `{table_name}` 不存在"))?;
                let ta = g.reg_a.as_ref().and_then(|r| r.tables.get(table_name));
                let tb = g.reg_b.as_ref().and_then(|r| r.tables.get(table_name));
                let tv = g.reg_v.as_ref().and_then(|r| r.tables.get(table_name));

                let mut matched = Vec::new();
                for (&id, row) in &table.rows {
                    if !query.is_empty() {
                        let id_s = id.to_string();
                        if !id_s.contains(&query) && !row.name.to_ascii_lowercase().contains(&query) {
                            continue;
                        }
                    }
                    let status = classify_row_status(id, ta, tb, tv);
                    if filter == "diff" && status == "same" {
                        continue;
                    }
                    if filter == "conflict" && status != "conflict" {
                        continue;
                    }
                    matched.push((id, row.name.clone(), status));
                }
                let total_matched = matched.len();
                let page: Vec<Value> = matched
                    .into_iter()
                    .skip(offset)
                    .take(limit)
                    .map(|(id, name, status)| json!({ "id": id, "name": name, "status": status }))
                    .collect();
                let dirty = g.dirty_tables.contains(table_name);
                let summary = table.summary();
                let active_path = g.active_reg_path.clone();
                drop(g);

                Ok(json!({
                    "table": summary,
                    "source": source,
                    "active_regulation_path": active_path,
                    "dirty": dirty,
                    "total_matched": total_matched,
                    "offset": offset,
                    "limit": limit,
                    "rows": page,
                }))
            }
            "param_get_row" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let row_id = payload["row_id"]
                    .as_i64()
                    .ok_or_else(|| anyhow!("missing `row_id`"))?;
                let source = payload["source"].as_str().unwrap_or("active");

                let (param_type, row_opt, ra_opt, rb_opt, rv_opt, dirty) = {
                    let g = self.inner.read().unwrap();
                    let reg = match source {
                        "a" => g.reg_a.as_ref().or(g.active_reg.as_ref()),
                        "b" => g.reg_b.as_ref(),
                        "vanilla" => g.reg_v.as_ref(),
                        _ => g.active_reg.as_ref().or(g.reg_a.as_ref()),
                    }
                    .ok_or_else(|| anyhow!("未加载 regulation.bin"))?;
                    let table = reg
                        .tables
                        .get(table_name)
                        .ok_or_else(|| anyhow!("参数表 `{table_name}` 不存在"))?;
                    let row = table.rows.get(&row_id).cloned();
                    let ra = g.reg_a.as_ref().and_then(|r| r.tables.get(table_name)).and_then(|t| t.rows.get(&row_id)).cloned();
                    let rb = g.reg_b.as_ref().and_then(|r| r.tables.get(table_name)).and_then(|t| t.rows.get(&row_id)).cloned();
                    let rv = g.reg_v.as_ref().and_then(|r| r.tables.get(table_name)).and_then(|t| t.rows.get(&row_id)).cloned();
                    (table.param_type.clone(), row, ra, rb, rv, g.dirty_tables.contains(table_name))
                };

                let row = row_opt.ok_or_else(|| anyhow!("表 `{table_name}` 中不存在行 ID {row_id}"))?;
                let layout = self.get_cached_paramdef(&param_type);

                let fields_json: Vec<Value> = if let Some(ref lay) = layout {
                    let cur_fields = lay.decode_row_full(&row);
                    let map_a: BTreeMap<String, String> = ra_opt
                        .as_ref()
                        .map(|r| lay.decode_row_full(r).into_iter().map(|f| (f.name, f.value_str)).collect())
                        .unwrap_or_default();
                    let map_b: BTreeMap<String, String> = rb_opt
                        .as_ref()
                        .map(|r| lay.decode_row_full(r).into_iter().map(|f| (f.name, f.value_str)).collect())
                        .unwrap_or_default();
                    let map_v: BTreeMap<String, String> = rv_opt
                        .as_ref()
                        .map(|r| lay.decode_row_full(r).into_iter().map(|f| (f.name, f.value_str)).collect())
                        .unwrap_or_default();
                    cur_fields
                        .into_iter()
                        .map(|f| {
                            let va = map_a.get(&f.name).cloned();
                            let vb = map_b.get(&f.name).cloned();
                            let vv = map_v.get(&f.name).cloned();
                            let differs_ab = va.is_some() && vb.is_some() && va != vb;
                            let differs_v = vv.as_ref().map(|v| v != &f.value_str).unwrap_or(false);
                            json!({
                                "name": f.name,
                                "field_type": f.field_type,
                                "byte_offset": f.byte_offset,
                                "value_str": f.value_str,
                                "is_zero": f.is_zero,
                                "val_a": va,
                                "val_b": vb,
                                "val_v": vv,
                                "differs_ab": differs_ab,
                                "differs_v": differs_v,
                            })
                        })
                        .collect()
                } else {
                    Vec::new()
                };

                Ok(json!({
                    "table": table_name,
                    "param_type": param_type,
                    "row_id": row.id,
                    "row_name": row.name,
                    "row_size": row.data.len(),
                    "paramdex_loaded": layout.is_some(),
                    "has_a": ra_opt.is_some(),
                    "has_b": rb_opt.is_some(),
                    "dirty": dirty,
                    "fields": fields_json,
                }))
            }
            "param_edit_row" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let row_id = payload["row_id"]
                    .as_i64()
                    .ok_or_else(|| anyhow!("missing `row_id`"))?;
                let new_name = payload["new_name"].as_str().map(ToOwned::to_owned);
                let edits: Map<String, Value> = payload
                    .get("fields")
                    .and_then(|v| v.as_object())
                    .cloned()
                    .unwrap_or_default();

                let param_type = {
                    let g = self.inner.read().unwrap();
                    let reg = g.active_reg.as_ref().ok_or_else(|| anyhow!("未加载 active regulation.bin"))?;
                    reg.tables
                        .get(table_name)
                        .ok_or_else(|| anyhow!("参数表 `{table_name}` 不存在"))?
                        .param_type
                        .clone()
                };
                let layout = self
                    .get_cached_paramdef(&param_type)
                    .ok_or_else(|| anyhow!("未找到 Paramdex 定义 `{param_type}`，无法按字段写入"))?;

                let applied = {
                    let mut g = self.inner.write().unwrap();
                    let reg = g.active_reg.as_mut().ok_or_else(|| anyhow!("未加载 active regulation.bin"))?;
                    let table = reg
                        .tables
                        .get_mut(table_name)
                        .ok_or_else(|| anyhow!("参数表 `{table_name}` 不存在"))?;
                    let row = table
                        .rows
                        .get_mut(&row_id)
                        .ok_or_else(|| anyhow!("行 ID {row_id} 不存在"))?;
                    if let Some(nm) = new_name {
                        row.name = nm;
                    }
                    let n = layout.apply_field_edits(row, &edits)?;
                    g.dirty_tables.insert(table_name.to_owned());
                    g.active_tab = "params".into();
                    g.focus_table = Some(table_name.to_owned());
                    g.focus_row_id = Some(row_id);
                    g.log_activity(format!("已编辑 {table_name}[{row_id}]（更新 {n} 个字段，待保存写回）"));
                    g.revision += 1;
                    n
                };

                Ok(json!({
                    "ok": true,
                    "table": table_name,
                    "row_id": row_id,
                    "applied_fields": applied,
                }))
            }
            "param_clone_row" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let new_row_id = payload["new_row_id"]
                    .as_i64()
                    .ok_or_else(|| anyhow!("missing `new_row_id`"))?;
                let source_row_id = payload["source_row_id"].as_i64();
                let new_name = payload["new_name"].as_str().map(ToOwned::to_owned);

                let mut g = self.inner.write().unwrap();
                let reg = g.active_reg.as_mut().ok_or_else(|| anyhow!("未加载 regulation.bin"))?;
                let table = reg
                    .tables
                    .get_mut(table_name)
                    .ok_or_else(|| anyhow!("参数表 `{table_name}` 不存在"))?;
                if table.rows.contains_key(&new_row_id) {
                    bail!("行 ID {new_row_id} 已存在于 `{table_name}` 中");
                }
                let cloned = if let Some(sid) = source_row_id {
                    let src = table
                        .rows
                        .get(&sid)
                        .ok_or_else(|| anyhow!("源行 ID {sid} 不存在"))?;
                    ParamRow {
                        id: new_row_id,
                        name: new_name.unwrap_or_else(|| format!("{} (Copy)", src.name)),
                        data: src.data.clone(),
                    }
                } else {
                    ParamRow {
                        id: new_row_id,
                        name: new_name.unwrap_or_else(|| format!("Row_{new_row_id}")),
                        data: vec![0u8; table.row_size],
                    }
                };
                table.rows.insert(new_row_id, cloned);
                g.dirty_tables.insert(table_name.to_owned());
                g.active_tab = "params".into();
                g.focus_table = Some(table_name.to_owned());
                g.focus_row_id = Some(new_row_id);
                g.log_activity(format!("已在 {table_name} 新建/复制行 ID {new_row_id}"));
                g.revision += 1;
                Ok(json!({ "ok": true, "table": table_name, "row_id": new_row_id }))
            }
            "param_delete_row" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let row_id = payload["row_id"]
                    .as_i64()
                    .ok_or_else(|| anyhow!("missing `row_id`"))?;
                let mut g = self.inner.write().unwrap();
                let reg = g.active_reg.as_mut().ok_or_else(|| anyhow!("未加载 regulation.bin"))?;
                let table = reg
                    .tables
                    .get_mut(table_name)
                    .ok_or_else(|| anyhow!("参数表 `{table_name}` 不存在"))?;
                if table.rows.remove(&row_id).is_none() {
                    bail!("行 ID {row_id} 不存在");
                }
                g.dirty_tables.insert(table_name.to_owned());
                g.log_activity(format!("已从 {table_name} 删除行 ID {row_id}"));
                g.revision += 1;
                Ok(json!({ "ok": true, "table": table_name, "deleted_row_id": row_id }))
            }
            "param_apply_side" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let row_id = payload["row_id"]
                    .as_i64()
                    .ok_or_else(|| anyhow!("missing `row_id`"))?;
                let side = payload["side"].as_str().unwrap_or("a");
                let field_only = payload["field"].as_str().map(ToOwned::to_owned);

                let (param_type, src_row) = {
                    let g = self.inner.read().unwrap();
                    let src_reg = if side.eq_ignore_ascii_case("b") {
                        g.reg_b.as_ref()
                    } else {
                        g.reg_a.as_ref()
                    }
                    .ok_or_else(|| anyhow!("未加载 Mod {} 的 regulation.bin", side.to_uppercase()))?;
                    let st = src_reg
                        .tables
                        .get(table_name)
                        .ok_or_else(|| anyhow!("Mod {} 中没有表 `{table_name}`", side.to_uppercase()))?;
                    let sr = st
                        .rows
                        .get(&row_id)
                        .cloned()
                        .ok_or_else(|| anyhow!("Mod {} 表 `{table_name}` 中没有行 {row_id}", side.to_uppercase()))?;
                    (st.param_type.clone(), sr)
                };

                if let Some(fname) = field_only {
                    let layout = self
                        .get_cached_paramdef(&param_type)
                        .ok_or_else(|| anyhow!("Paramdex `{param_type}` 未加载"))?;
                    let src_val = layout
                        .decode_row_full(&src_row)
                        .into_iter()
                        .find(|f| f.name == fname)
                        .ok_or_else(|| anyhow!("字段 `{fname}` 未找到"))?
                        .value;
                    let mut edits = Map::new();
                    edits.insert(fname.clone(), src_val);
                    let mut g = self.inner.write().unwrap();
                    let reg = g.active_reg.as_mut().ok_or_else(|| anyhow!("未加载 active regulation.bin"))?;
                    let row = reg
                        .tables
                        .get_mut(table_name)
                        .and_then(|t| t.rows.get_mut(&row_id))
                        .ok_or_else(|| anyhow!("目标行 {table_name}[{row_id}] 不存在"))?;
                    layout.apply_field_edits(row, &edits)?;
                    g.dirty_tables.insert(table_name.to_owned());
                    g.log_activity(format!("已将 Mod {} 的 {table_name}[{row_id}].{fname} 应用到工作区", side.to_uppercase()));
                    g.revision += 1;
                } else {
                    let mut g = self.inner.write().unwrap();
                    let reg = g.active_reg.as_mut().ok_or_else(|| anyhow!("未加载 active regulation.bin"))?;
                    let table = reg
                        .tables
                        .get_mut(table_name)
                        .ok_or_else(|| anyhow!("目标表 `{table_name}` 不存在"))?;
                    table.rows.insert(row_id, src_row);
                    g.dirty_tables.insert(table_name.to_owned());
                    g.log_activity(format!("已整行采用 Mod {} 的 {table_name}[{row_id}]", side.to_uppercase()));
                    g.revision += 1;
                }
                Ok(json!({ "ok": true, "table": table_name, "row_id": row_id, "side": side }))
            }
            "param_save" => {
                self.ensure_regulations_loaded()?;
                let (reg_clone, tc, out_path) = {
                    let g = self.inner.read().unwrap();
                    let mut reg = g
                        .active_reg
                        .clone()
                        .ok_or_else(|| anyhow!("当前无已加载的 regulation.bin"))?;
                    reg.dirty_tables.extend(g.dirty_tables.iter().cloned());
                    let dst = payload["write_to"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(PathBuf::from)
                        .or_else(|| {
                            g.config
                                .output_dir
                                .as_deref()
                                .map(|d| Path::new(d).join("mod").join("regulation.bin"))
                        })
                        .or_else(|| g.active_reg_path.as_deref().map(PathBuf::from))
                        .ok_or_else(|| anyhow!("请先填写输出目录或提供 write_to 路径"))?;
                    (reg, g.config.toolchain.clone(), dst)
                };
                reg_clone.save(&out_path, &tc)?;
                let clean = clean_path_display(&out_path);
                let mut g = self.inner.write().unwrap();
                let count = g.dirty_tables.len();
                g.dirty_tables.clear();
                g.active_reg_path = Some(clean.clone());
                g.log_activity(format!("已加密保存 regulation.bin（{count} 张修改表）→ {clean}"));
                g.revision += 1;
                Ok(json!({ "ok": true, "written_to": clean, "saved_tables": count }))
            }
            "param_export_csv" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let (table, out_path) = {
                    let g = self.inner.read().unwrap();
                    let reg = g.active_reg.as_ref().ok_or_else(|| anyhow!("未加载 regulation.bin"))?;
                    let t = reg
                        .tables
                        .get(table_name)
                        .cloned()
                        .ok_or_else(|| anyhow!("表 `{table_name}` 不存在"))?;
                    let dst = payload["path"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(PathBuf::from)
                        .unwrap_or_else(|| {
                            let base = g
                                .config
                                .output_dir
                                .as_deref()
                                .map(PathBuf::from)
                                .unwrap_or_else(|| PathBuf::from("."));
                            base.join("csv").join(format!("{table_name}.csv"))
                        });
                    (t, dst)
                };
                let layout = self
                    .get_cached_paramdef(&table.param_type)
                    .ok_or_else(|| anyhow!("Paramdex `{}` 未找到", table.param_type))?;
                let csv = export_table_csv(&table, &layout, None);
                if let Some(parent) = out_path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&out_path, csv)?;
                let clean = clean_path_display(&out_path);
                let mut g = self.inner.write().unwrap();
                g.log_activity(format!("已导出 {table_name} CSV（{} 行）→ {clean}", table.rows.len()));
                g.revision += 1;
                Ok(json!({ "ok": true, "table": table_name, "row_count": table.rows.len(), "path": clean }))
            }
            "param_import_csv" => {
                self.ensure_regulations_loaded()?;
                let table_name = payload["table"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `table`"))?;
                let csv_path = payload["path"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| {
                        let g = self.inner.read().unwrap();
                        let base = g
                            .config
                            .output_dir
                            .as_deref()
                            .map(PathBuf::from)
                            .unwrap_or_else(|| PathBuf::from("."));
                        base.join("csv").join(format!("{table_name}.csv"))
                    });
                let csv_text = std::fs::read_to_string(&csv_path)
                    .with_context(|| format!("读取 CSV 失败: {}", csv_path.display()))?;
                let param_type = {
                    let g = self.inner.read().unwrap();
                    g.active_reg
                        .as_ref()
                        .and_then(|r| r.tables.get(table_name))
                        .ok_or_else(|| anyhow!("表 `{table_name}` 不存在"))?
                        .param_type
                        .clone()
                };
                let layout = self
                    .get_cached_paramdef(&param_type)
                    .ok_or_else(|| anyhow!("Paramdex `{param_type}` 未找到"))?;
                let (updated, inserted) = {
                    let mut g = self.inner.write().unwrap();
                    let reg = g.active_reg.as_mut().ok_or_else(|| anyhow!("未加载 regulation.bin"))?;
                    let table = reg
                        .tables
                        .get_mut(table_name)
                        .ok_or_else(|| anyhow!("表 `{table_name}` 不存在"))?;
                    let res = import_table_csv(table, &layout, &csv_text)?;
                    g.dirty_tables.insert(table_name.to_owned());
                    g.log_activity(format!(
                        "已导入 {table_name} CSV：更新 {} 行，新增 {} 行（待保存）",
                        res.0, res.1
                    ));
                    g.revision += 1;
                    res
                };
                Ok(json!({
                    "ok": true,
                    "table": table_name,
                    "updated_rows": updated,
                    "inserted_rows": inserted,
                    "path": clean_path_display(&csv_path),
                }))
            }
            "param_diff_merge" => {
                let cfg = { self.inner.read().unwrap().config.clone() };
                let path_a = payload["mod_a_regulation"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `mod_a_regulation`"))?;
                let path_b = payload["mod_b_regulation"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `mod_b_regulation`"))?;
                let ra = RegulationFile::load(Path::new(path_a), &cfg.toolchain)?;
                let rb = RegulationFile::load(Path::new(path_b), &cfg.toolchain)?;
                let rv = payload["vanilla_regulation"]
                    .as_str()
                    .and_then(|p| RegulationFile::load(Path::new(p), &cfg.toolchain).ok());
                let prefer = payload["prefer"].as_str().unwrap_or("a");
                let remaps: BTreeMap<String, BTreeMap<i64, i64>> = payload
                    .get("id_remaps")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let (merged, report) = merge_regulations(
                    rv.as_ref(),
                    &ra,
                    &rb,
                    prefer,
                    &remaps,
                    cfg.toolchain.paramdex_path.as_deref(),
                );
                let mut written = None;
                if let Some(out_path) = payload["write_to"].as_str() {
                    if !out_path.trim().is_empty() {
                        merged.save(Path::new(out_path), &cfg.toolchain)?;
                        written = Some(clean_path_display(Path::new(out_path)));
                    }
                }
                {
                    let mut g = self.inner.write().unwrap();
                    g.active_reg = Some(merged);
                    g.active_reg_path = written.clone().or_else(|| Some(clean_path_display(Path::new(path_a))));
                    g.reg_a = Some(ra);
                    g.reg_a_path = Some(clean_path_display(Path::new(path_a)));
                    g.reg_b = Some(rb);
                    g.reg_b_path = Some(clean_path_display(Path::new(path_b)));
                    if let Some(v) = rv {
                        g.reg_v = Some(v);
                        g.reg_v_path = payload["vanilla_regulation"].as_str().map(|p| clean_path_display(Path::new(p)));
                    }
                    g.dirty_tables.clear();
                    g.active_tab = "params".into();
                    g.log_activity(format!(
                        "regulation.bin 三路合并完成：自动合并 {} 行，{} 处冲突",
                        report.auto_merged_rows, report.conflict_rows
                    ));
                    g.revision += 1;
                }
                Ok(json!({
                    "written_to": written,
                    "report": report,
                }))
            }
            "hks_audit" => {
                let path_a = payload["mod_a_hks"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `mod_a_hks`"))?;
                let path_b = payload["mod_b_hks"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `mod_b_hks`"))?;
                let sa = std::fs::read_to_string(path_a)
                    .with_context(|| format!("failed to read {path_a}"))?;
                let sb = std::fs::read_to_string(path_b)
                    .with_context(|| format!("failed to read {path_b}"))?;
                let sv = payload["vanilla_hks"]
                    .as_str()
                    .and_then(|p| std::fs::read_to_string(p).ok());
                let prefer = payload["prefer"].as_str().unwrap_or("a");

                let (merged_hks, report) = audit_and_merge_hks(sv.as_deref(), &sa, &sb, prefer, None);
                let mut inspected_fn = None;
                if let Some(fn_name) = payload["inspect_function"].as_str() {
                    let pa = parse_hks(&sa);
                    let pb = parse_hks(&sb);
                    inspected_fn = Some(json!({
                        "function_name": fn_name,
                        "mod_a_body": pa.functions.get(fn_name).map(|f| &f.body),
                        "mod_b_body": pb.functions.get(fn_name).map(|f| &f.body),
                    }));
                }

                let mut g = self.inner.write().unwrap();
                g.merged_hks_buffer = Some(merged_hks);
                g.hks_mod_a_path = Some(clean_path_display(Path::new(path_a)));
                g.hks_mod_b_path = Some(clean_path_display(Path::new(path_b)));
                g.active_tab = "hks".into();
                g.log_activity(format!(
                    "HKS 审计完成：{} 个冲突函数，{} 处内存槽位撞值，{} 条红线预警",
                    report.conflicting_functions.len(),
                    report.memory_slot_clashes.len(),
                    report.redline_warnings.len()
                ));
                g.revision += 1;
                Ok(json!({
                    "report": report,
                    "inspected_function": inspected_fn,
                }))
            }
            "hks_inspect_function" => {
                let fn_name = payload["function_name"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `function_name`"))?;
                let (pa_path, pb_path, merged_buf) = {
                    let g = self.inner.read().unwrap();
                    let pa = g
                        .hks_mod_a_path
                        .clone()
                        .or_else(|| find_hks_in_dir(g.config.mod_a_dir.as_deref()).map(|p| clean_path_display(&p)));
                    let pb = g
                        .hks_mod_b_path
                        .clone()
                        .or_else(|| find_hks_in_dir(g.config.mod_b_dir.as_deref()).map(|p| clean_path_display(&p)));
                    (pa, pb, g.merged_hks_buffer.clone())
                };
                let sa = pa_path
                    .as_deref()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .unwrap_or_default();
                let sb = pb_path
                    .as_deref()
                    .and_then(|p| std::fs::read_to_string(p).ok())
                    .unwrap_or_default();
                let pa = parse_hks(&sa);
                let pb = parse_hks(&sb);
                let pm = merged_buf.as_deref().map(parse_hks);
                Ok(json!({
                    "function_name": fn_name,
                    "mod_a_body": pa.functions.get(fn_name).map(|f| &f.body),
                    "mod_b_body": pb.functions.get(fn_name).map(|f| &f.body),
                    "merged_body": pm.as_ref().and_then(|m| m.functions.get(fn_name)).map(|f| &f.body),
                }))
            }
            "hks_merge_function" => {
                let fn_name = payload["function_name"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `function_name`"))?;
                let new_body = payload["new_body"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `new_body`"))?;
                let mut g = self.inner.write().unwrap();
                let current = if let Some(path) = payload["target_hks"].as_str() {
                    std::fs::read_to_string(path)?
                } else if let Some(buf) = g.merged_hks_buffer.clone() {
                    buf
                } else if let Some(pa) = find_hks_in_dir(g.config.mod_a_dir.as_deref()) {
                    std::fs::read_to_string(pa)?
                } else {
                    bail!("No merged HKS buffer active; run `hks_audit` or pass `target_hks`");
                };
                let updated = replace_hks_function(&current, fn_name, new_body)?;
                if let Some(write_to) = payload["write_to"].as_str() {
                    if let Some(parent) = Path::new(write_to).parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(write_to, &updated)?;
                }
                g.merged_hks_buffer = Some(updated);
                g.log_activity(format!("已通过 Lua 平衡校验并更新函数 `{fn_name}`"));
                g.revision += 1;
                Ok(json!({
                    "ok": true,
                    "function_name": fn_name,
                    "buffer_lines": g.merged_hks_buffer.as_ref().map(|s| s.lines().count()).unwrap_or(0),
                }))
            }
            "container_io" => {
                let cfg = { self.inner.read().unwrap().config.clone() };
                let op = payload["op"].as_str().unwrap_or("inspect");
                match op {
                    "unpack" => {
                        let src = payload["container_path"]
                            .as_str()
                            .ok_or_else(|| anyhow!("missing `container_path`"))?;
                        let out_dir = payload["out_dir"]
                            .as_str()
                            .ok_or_else(|| anyhow!("missing `out_dir`"))?;
                        let r = unpack_container_to_dir(Path::new(src), Path::new(out_dir), &cfg.toolchain)?;
                        let mut g = self.inner.write().unwrap();
                        g.log_activity(format!("已解包容器 {} → {}", Path::new(src).file_name().and_then(|s| s.to_str()).unwrap_or(src), out_dir));
                        g.revision += 1;
                        Ok(r)
                    }
                    "repack" => {
                        let tmpl = payload["template_container"]
                            .as_str()
                            .ok_or_else(|| anyhow!("missing `template_container`"))?;
                        let in_dir = payload["in_dir"]
                            .as_str()
                            .ok_or_else(|| anyhow!("missing `in_dir`"))?;
                        let out_c = payload["out_container"]
                            .as_str()
                            .ok_or_else(|| anyhow!("missing `out_container`"))?;
                        let r = repack_container_from_dir(
                            Path::new(tmpl),
                            Path::new(in_dir),
                            Path::new(out_c),
                            &cfg.toolchain,
                        )?;
                        let mut g = self.inner.write().unwrap();
                        g.log_activity(format!("已重封包容器 → {out_c}"));
                        g.revision += 1;
                        Ok(r)
                    }
                    _ => {
                        let src = payload["container_path"]
                            .as_str()
                            .ok_or_else(|| anyhow!("missing `container_path`"))?;
                        let m = crate::pipeline::inspect_container_file(
                            src,
                            "direct",
                            Path::new(src),
                            &cfg.toolchain,
                        )?;
                        Ok(serde_json::to_value(m)?)
                    }
                }
            }
            "flver_export_obj" => {
                let cfg = { self.inner.read().unwrap().config.clone() };
                let src = payload["container_path"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `container_path`"))?;
                let entry_idx = payload["entry_index"].as_u64().map(|n| n as usize);
                let out_obj = if let Some(p) = payload["out_obj_path"].as_str().filter(|s| !s.trim().is_empty()) {
                    PathBuf::from(p)
                } else {
                    let base = cfg
                        .output_dir
                        .as_deref()
                        .map(PathBuf::from)
                        .unwrap_or_else(|| std::env::temp_dir().join("quickagent-soulsmod"));
                    let stem = Path::new(src)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("model")
                        .split('.')
                        .next()
                        .unwrap_or("model");
                    base.join("studio3d_exports").join(format!("{stem}.obj"))
                };
                let report = extract_flver_to_obj(Path::new(src), entry_idx, &out_obj, &cfg.toolchain)?;
                let mut g = self.inner.write().unwrap();
                g.last_exported_obj = Some(report.output_obj_path.clone());
                g.log_activity(format!(
                    "已提取 FLVER2 模型（{} 顶点 · {} 面）→ Studio3D",
                    report.vertex_count, report.triangle_count
                ));
                g.revision += 1;
                Ok(serde_json::to_value(report)?)
            }
            "generate_weapon_list_lua" => {
                let cfg = { self.inner.read().unwrap().config.clone() };
                let reg_path = payload["regulation_path"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `regulation_path`"))?;
                let pdx = cfg
                    .toolchain
                    .paramdex_path
                    .as_deref()
                    .ok_or_else(|| anyhow!("Paramdex path not found; configure tools_dir or paramdex_path"))?;
                let reg = RegulationFile::load(Path::new(reg_path), &cfg.toolchain)?;
                let (lua_src, count) = generate_weapon_id_list_lua(&reg, pdx)?;
                let mut written_to = None;
                if let Some(out_p) = payload["write_to"].as_str() {
                    if !out_p.trim().is_empty() {
                        let p = Path::new(out_p);
                        if let Some(parent) = p.parent() {
                            std::fs::create_dir_all(parent)?;
                        }
                        std::fs::write(p, &lua_src)?;
                        written_to = Some(clean_path_display(p));
                    }
                }
                let mut g = self.inner.write().unwrap();
                g.log_activity(format!("已从 EquipParamWeapon 自动生成 {count} 条 WeaponIDList.lua 记录"));
                g.revision += 1;
                Ok(json!({
                    "ok": true,
                    "weapon_count": count,
                    "written_to": written_to,
                    "sample_lines": lua_src.lines().take(12).collect::<Vec<_>>(),
                }))
            }
            "build_pack" => {
                let (cfg, hks_buf) = {
                    let g = self.inner.read().unwrap();
                    (g.config.clone(), g.merged_hks_buffer.clone())
                };
                let prefer = payload["prefer"].as_str().unwrap_or("a");
                let remaps: BTreeMap<String, BTreeMap<i64, i64>> = payload
                    .get("id_remaps")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let res = build_modengine_pack(&cfg, prefer, &remaps, hks_buf.as_deref())?;
                let mut g = self.inner.write().unwrap();
                g.last_pack_output = res["output_mod_dir"].as_str().map(ToOwned::to_owned);
                g.active_tab = "containers".into();
                let out_str = g.last_pack_output.clone().unwrap_or_default();
                g.log_activity(format!("整合包已生成：{out_str}"));
                g.revision += 1;
                Ok(res)
            }
            "diagnose_pack" => {
                let (cfg, target_dir) = {
                    let g = self.inner.read().unwrap();
                    let raw = payload["pack_dir"]
                        .as_str()
                        .filter(|s| !s.trim().is_empty())
                        .map(PathBuf::from)
                        .or_else(|| g.config.output_dir.as_deref().map(PathBuf::from))
                        .or_else(|| g.config.mod_a_dir.as_deref().map(PathBuf::from))
                        .ok_or_else(|| anyhow!("请先配置输出整合目录或提供 pack_dir 路径"))?;
                    (g.config.clone(), raw)
                };
                let vanilla_pb = payload["vanilla_dir"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .or_else(|| cfg.vanilla_dir.as_deref().map(PathBuf::from));
                let mod_a_pb = payload["mod_a_dir"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(PathBuf::from)
                    .or_else(|| cfg.mod_a_dir.as_deref().map(PathBuf::from));
                let report = diagnose_mod_pack(
                    &target_dir,
                    vanilla_pb.as_deref(),
                    mod_a_pb.as_deref(),
                    &cfg.toolchain,
                );
                let val = serde_json::to_value(&report)?;
                let mut g = self.inner.write().unwrap();
                let summary = format!(
                    "深度体检完成：{} 项阻断 · {} 项警告 · {} 项通过（状态：{}）",
                    report.error_count, report.warning_count, report.passed_count, report.overall_status
                );
                g.last_diagnosis = Some(report);
                g.active_tab = "diagnose".into();
                g.log_activity(summary);
                g.revision += 1;
                Ok(val)
            }
            other => Err(anyhow!("Unknown soulsmod action: {other}")),
        }
    }

    fn snapshot_locked(&self, g: &InnerState) -> SoulsModSnapshot {
        SoulsModSnapshot {
            revision: g.revision,
            active_tab: g.active_tab.clone(),
            config: g.config.clone(),
            scan: g.scan.clone(),
            last_message: g.last_message.clone(),
            last_pack_output: g.last_pack_output.clone(),
            merged_hks_preview_lines: g
                .merged_hks_buffer
                .as_ref()
                .map(|s| s.lines().count())
                .unwrap_or(0),
            active_regulation_path: g.active_reg_path.clone(),
            dirty_tables: g.dirty_tables.iter().cloned().collect(),
            focus_table: g.focus_table.clone(),
            focus_row_id: g.focus_row_id,
            activity_log: g.activity_log.clone(),
            last_exported_obj: g.last_exported_obj.clone(),
            last_diagnosis: g.last_diagnosis.clone(),
        }
    }
}

fn classify_row_status(
    id: i64,
    ta: Option<&crate::regulation::ParamTable>,
    tb: Option<&crate::regulation::ParamTable>,
    tv: Option<&crate::regulation::ParamTable>,
) -> &'static str {
    let ra = ta.and_then(|t| t.rows.get(&id));
    let rb = tb.and_then(|t| t.rows.get(&id));
    let rv = tv.and_then(|t| t.rows.get(&id));
    match (rv, ra, rb) {
        (None, Some(_), None) => "only_a",
        (None, None, Some(_)) => "only_b",
        (None, Some(a), Some(b)) => {
            if a.data == b.data {
                "same"
            } else {
                "conflict"
            }
        }
        (Some(v), Some(a), Some(b)) => {
            let ac = a.data != v.data;
            let bc = b.data != v.data;
            if ac && bc && a.data != b.data {
                "conflict"
            } else if ac && !bc {
                "mod_a"
            } else if !ac && bc {
                "mod_b"
            } else {
                "same"
            }
        }
        (Some(v), Some(a), None) => {
            if a.data != v.data { "mod_a" } else { "same" }
        }
        (Some(v), None, Some(b)) => {
            if b.data != v.data { "mod_b" } else { "same" }
        }
        _ => "same",
    }
}
