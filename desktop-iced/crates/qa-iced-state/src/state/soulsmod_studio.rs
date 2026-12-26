//! State and messages for the native Smithbox-grade SoulsMod Studio (魂游 Mod 工坊).

use std::collections::BTreeMap;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoulsModField {
    VanillaDir,
    ModADir,
    ModBDir,
    OutputDir,
    ToolsDir,
    RadarQuery,
    ParamQuery,
    RowQuery,
    FieldQuery,
    EditRowName,
    CloneNewId,
    CsvPath,
    HksQuery,
    ContainerPath,
    ContainerQuery,
}

#[derive(Debug, Clone)]
pub enum SoulsModMessage {
    Enter,
    RefreshState,
    StateLoaded(Result<Value, String>),
    ActionPoll(Result<Value, String>),
    SetTab(String),
    ToggleConfigStrip,
    FieldChanged(SoulsModField, String),
    ConfigureAndScan,
    BuildPack,
    PackBuilt(Result<Value, String>),
    // Tab 1: Radar filters
    SetRadarFilter(String),
    // Tab 2: Smithbox 3-column Param Editor
    SetParamSource(String),
    ToggleOnlyDiffTables,
    InspectTable(String),
    RowListLoaded(Result<Value, String>),
    SetRowFilter(String),
    RowPageDelta(isize),
    SelectRow(i64),
    RowDetailLoaded(Result<Value, String>),
    ToggleFieldNonZero,
    ToggleFieldOnlyDiff,
    FieldEditChanged(String, String),
    ApplyRowEdits,
    CloneRow,
    DeleteRow,
    ApplySideRow(String),
    ApplySideField(String, String),
    SaveRegulation,
    ExportTableCsv,
    ImportTableCsv,
    ParamMutationDone(Result<Value, String>),
    // Tab 3: HKS Studio & Diff
    RunHksAudit,
    InspectHksFunction(String),
    HksFnLoaded(Result<Value, String>),
    ApplyHksSide(String),
    GenerateWeaponList,
    // Tab 4: BND4 Containers & Studio3D FLVER2 Bridge
    BrowseContainer(String),
    ContainerLoaded(Result<Value, String>),
    UnpackContainer(String),
    SendFlverToStudio3D(String, Option<usize>),
    FlverExported(Result<Value, String>),
    // Tab 5: Pre-Flight & Crash Diagnostics
    RunDiagnose,
    DiagnoseDone(Result<Value, String>),
}

#[derive(Debug, Clone)]
pub struct SoulsModStudioState {
    pub active_tab: String, // "radar" | "params" | "hks" | "containers"
    pub show_config_strip: bool,
    pub vanilla_dir: String,
    pub mod_a_dir: String,
    pub mod_b_dir: String,
    pub output_dir: String,
    pub tools_dir: String,
    // Tab 1: Radar
    pub radar_query: String,
    pub radar_filter: String, // "all" | "conflict" | "models" | "behavior" | "hks"
    // Tab 2: Smithbox 3-column Param Editor
    pub param_query: String,
    pub param_only_diff_tables: bool,
    pub param_source: String, // "active" | "a" | "b" | "vanilla"
    pub selected_table: Option<String>,
    pub row_query: String,
    pub row_filter: String, // "all" | "diff" | "conflict"
    pub row_offset: usize,
    pub row_list_total: usize,
    pub row_list: Vec<Value>,
    pub selected_row_id: Option<i64>,
    pub row_detail: Option<Value>,
    pub field_query: String,
    pub field_only_nonzero: bool,
    pub field_only_diff: bool,
    pub edit_row_name: String,
    pub field_edits: BTreeMap<String, String>,
    pub field_originals: BTreeMap<String, String>,
    pub clone_new_id: String,
    pub csv_path: String,
    pub dirty_tables: Vec<String>,
    pub active_regulation_path: Option<String>,
    // Tab 3: HKS
    pub hks_query: String,
    pub selected_hks_fn: Option<String>,
    pub hks_fn_detail: Option<Value>,
    // Tab 4: Containers & Studio3D
    pub container_path: String,
    pub container_query: String,
    pub container_detail: Option<Value>,
    pub last_exported_obj: Option<String>,
    // Tab 5: Pre-Flight & Crash Diagnostics
    pub last_diagnosis: Option<Value>,
    // Shared
    pub snapshot: Option<Value>,
    pub activity_log: Vec<String>,
    pub busy: bool,
    pub status_text: String,
    pub last_error: Option<String>,
    pub action_seq: u64,
    pub action_polling: bool,
}

impl Default for SoulsModStudioState {
    fn default() -> Self {
        Self {
            active_tab: "radar".into(),
            show_config_strip: true,
            vanilla_dir: String::new(),
            mod_a_dir: String::new(),
            mod_b_dir: String::new(),
            output_dir: String::new(),
            tools_dir: String::new(),
            radar_query: String::new(),
            radar_filter: "all".into(),
            param_query: String::new(),
            param_only_diff_tables: false,
            param_source: "active".into(),
            selected_table: None,
            row_query: String::new(),
            row_filter: "all".into(),
            row_offset: 0,
            row_list_total: 0,
            row_list: Vec::new(),
            selected_row_id: None,
            row_detail: None,
            field_query: String::new(),
            field_only_nonzero: false,
            field_only_diff: false,
            edit_row_name: String::new(),
            field_edits: BTreeMap::new(),
            field_originals: BTreeMap::new(),
            clone_new_id: String::new(),
            csv_path: String::new(),
            dirty_tables: Vec::new(),
            active_regulation_path: None,
            hks_query: String::new(),
            selected_hks_fn: None,
            hks_fn_detail: None,
            container_path: String::new(),
            container_query: String::new(),
            container_detail: None,
            last_exported_obj: None,
            last_diagnosis: None,
            snapshot: None,
            activity_log: Vec::new(),
            busy: false,
            status_text: "填入 Mod A / Mod B 路径后点击「扫描资产与信号」，可手动按 Smithbox 方式编辑参数、导入导出 CSV 或提取模型进 Studio3D。".into(),
            last_error: None,
            action_seq: 0,
            action_polling: false,
        }
    }
}

impl SoulsModStudioState {
    pub fn has_pending_row_edits(&self) -> bool {
        if let Some(ref rd) = self.row_detail {
            if rd["row_name"].as_str().unwrap_or("") != self.edit_row_name {
                return true;
            }
        }
        self.field_edits
            .iter()
            .any(|(k, v)| self.field_originals.get(k).map(|o| o != v).unwrap_or(false))
    }

    pub fn load_row_detail(&mut self, detail: Value) {
        self.edit_row_name = detail["row_name"].as_str().unwrap_or("").to_owned();
        self.field_edits.clear();
        self.field_originals.clear();
        if let Some(fields) = detail["fields"].as_array() {
            for f in fields {
                if let (Some(nm), Some(vs)) = (f["name"].as_str(), f["value_str"].as_str()) {
                    self.field_edits.insert(nm.to_owned(), vs.to_owned());
                    self.field_originals.insert(nm.to_owned(), vs.to_owned());
                }
            }
        }
        self.row_detail = Some(detail);
    }

    pub fn sync_fields_from_snapshot(&mut self, snap: &Value) {
        if let Some(cfg) = snap.get("config") {
            if self.mod_a_dir.is_empty() {
                if let Some(s) = cfg["mod_a_dir"].as_str() {
                    self.mod_a_dir = s.to_owned();
                }
            }
            if self.mod_b_dir.is_empty() {
                if let Some(s) = cfg["mod_b_dir"].as_str() {
                    self.mod_b_dir = s.to_owned();
                }
            }
            if self.vanilla_dir.is_empty() {
                if let Some(s) = cfg["vanilla_dir"].as_str() {
                    self.vanilla_dir = s.to_owned();
                }
            }
            if self.output_dir.is_empty() {
                if let Some(s) = cfg["output_dir"].as_str() {
                    self.output_dir = s.to_owned();
                }
            }
        }
        if let Some(msg) = snap["last_message"].as_str() {
            if !msg.is_empty() {
                self.status_text = msg.to_owned();
            }
        }
        if let Some(tab) = snap["active_tab"].as_str() {
            if !tab.is_empty() {
                self.active_tab = if tab == "pipeline" {
                    "containers".into()
                } else {
                    tab.to_owned()
                };
            }
        }
        if let Some(arr) = snap["dirty_tables"].as_array() {
            self.dirty_tables = arr
                .iter()
                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                .collect();
        }
        self.active_regulation_path = snap["active_regulation_path"].as_str().map(ToOwned::to_owned);
        self.last_exported_obj = snap["last_exported_obj"].as_str().map(ToOwned::to_owned);
        if let Some(diag) = snap.get("last_diagnosis").filter(|v| !v.is_null()) {
            self.last_diagnosis = Some(diag.clone());
        }
        if let Some(logs) = snap["activity_log"].as_array() {
            self.activity_log = logs
                .iter()
                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                .collect();
        }
    }

    pub fn running_summary(&self) -> Option<String> {
        let snap = self.snapshot.as_ref()?;
        let scan = snap.get("scan").filter(|v| !v.is_null())?;
        let assets = scan["total_assets"].as_u64().unwrap_or(0);
        let conflicts = scan["conflict_assets"].as_u64().unwrap_or(0);
        Some(format!("{assets} 资产 · {conflicts} 冲突"))
    }
}
