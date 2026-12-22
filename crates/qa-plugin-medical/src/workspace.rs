use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

use anyhow::{Result, anyhow, bail};
use image::RgbaImage;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::dicom_io::{self, DecodedSlice, LoadedSeries, clean_path_display};
use crate::measure;
use crate::model::*;
use crate::phantom;
use crate::render;

const DISCLAIMER: &str = "辅助阅片模式 · AI 仅辅助调窗、定位、测量与结构化记录，临床诊断请由专业医生最终把关";

#[derive(Debug, Clone)]
struct UndoFrame {
    annotations: Vec<Annotation>,
    viewports: Vec<ViewportState>,
    layout: LayoutMode,
    active_viewport: usize,
}

struct WorkspaceInner {
    revision: u64,
    loaded_root: Option<String>,
    studies: Vec<StudySummary>,
    series_map: HashMap<String, LoadedSeries>,
    series_order: Vec<String>,
    layout: LayoutMode,
    active_viewport: usize,
    sync_scroll: bool,
    mask_identity: bool,
    crosshair_norm: [f64; 3],
    viewports: Vec<ViewportState>,
    annotations: Vec<Annotation>,
    last_probe: Option<ProbeResult>,
    undo_stack: Vec<UndoFrame>,
    redo_stack: Vec<UndoFrame>,
}

impl Default for WorkspaceInner {
    fn default() -> Self {
        Self {
            revision: 1,
            loaded_root: None,
            studies: Vec::new(),
            series_map: HashMap::new(),
            series_order: Vec::new(),
            layout: LayoutMode::Single,
            active_viewport: 0,
            sync_scroll: true,
            mask_identity: false,
            crosshair_norm: [0.5, 0.5, 0.5],
            viewports: (0..4).map(ViewportState::empty).collect(),
            annotations: Vec::new(),
            last_probe: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }
}

pub struct MedicalWorkspace {
    inner: RwLock<WorkspaceInner>,
}

static GLOBAL: OnceLock<MedicalWorkspace> = OnceLock::new();

pub fn global_workspace() -> &'static MedicalWorkspace {
    GLOBAL.get_or_init(MedicalWorkspace::new)
}

impl MedicalWorkspace {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(WorkspaceInner::default()),
        }
    }

    pub fn snapshot(&self) -> WorkspaceSnapshot {
        let g = self.inner.read().expect("medical workspace lock poisoned");
        g.snapshot()
    }

    pub fn open_path(&self, path: &Path) -> Result<WorkspaceSnapshot> {
        let collection = dicom_io::load_path(path)?;
        let mut g = self.inner.write().expect("medical workspace lock poisoned");
        g.loaded_root = Some(clean_path_display(path));
        g.studies = collection.studies;
        g.series_map = collection.series_map;
        g.series_order = collection.series_order;
        g.annotations.clear();
        g.last_probe = None;
        g.undo_stack.clear();
        g.redo_stack.clear();
        g.active_viewport = 0;

        // Auto-populate viewports: if >= 2 series exist, default to 1x2 comparison if currently Single?
        // Keep Single for 1 series, SideBySide for >= 2 series so longitudinal comparison shines immediately.
        g.layout = if g.series_order.len() >= 2 {
            LayoutMode::SideBySide
        } else {
            LayoutMode::Single
        };

        for idx in 0..4 {
            g.viewports[idx] = ViewportState::empty(idx);
            if let Some(sid) = g.series_order.get(idx).cloned() {
                g.bind_series_to_viewport(idx, &sid);
            }
        }
        g.bump();
        Ok(g.snapshot())
    }

    pub fn load_demo_phantom(&self, base_dir: &Path) -> Result<WorkspaceSnapshot> {
        let demo_dir = base_dir.join("demo_chest_ct_phantom");
        let marker = demo_dir.join("series_01_chest_ct_current").join("slice_001.dcm");
        if !marker.exists() {
            phantom::generate_demo_chest_ct(&demo_dir)?;
        }
        let _ = self.open_path(&demo_dir)?;
        // Jump straight to the nodule plane (slice 12 / 0-based index 11) in Lung window!
        let _ = self.apply_action(json!({
            "action": "goto_slice",
            "viewport": 0,
            "slice": 12
        }));
        let _ = self.apply_action(json!({
            "action": "set_window",
            "viewport": 0,
            "preset": "lung",
            "apply_all": true
        }));
        Ok(self.snapshot())
    }

    /// Unified state mutation & query dispatch shared by both HTTP UI routes and AI tools.
    pub fn apply_action(&self, args: Value) -> Result<Value> {
        let action = args["action"]
            .as_str()
            .ok_or_else(|| anyhow!("missing required `action` field"))?;

        match action {
            "get_state" => Ok(serde_json::to_value(self.snapshot())?),
            "open_study" => {
                let raw = args["path"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `path`"))?;
                let snap = self.open_path(Path::new(raw))?;
                Ok(serde_json::to_value(snap)?)
            }
            "load_demo" => {
                let dir = args["cache_dir"]
                    .as_str()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| std::env::temp_dir().join("quickagent_medical_demo"));
                let snap = self.load_demo_phantom(&dir)?;
                Ok(serde_json::to_value(snap)?)
            }
            "set_layout" => {
                let raw = args["layout"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `layout` (1x1 | 1x2 | 2x1 | 2x2)"))?;
                let mode = LayoutMode::parse(raw)
                    .ok_or_else(|| anyhow!("unsupported layout `{raw}`; use 1x1, 1x2, 2x1, or 2x2"))?;
                let mut g = self.inner.write().expect("lock");
                g.push_undo();
                g.layout = mode;
                let max_vp = mode.viewport_count();
                if g.active_viewport >= max_vp {
                    g.active_viewport = 0;
                }
                // Fill newly visible empty viewports if series are available
                for i in 0..max_vp {
                    if g.viewports[i].series_id.is_none() {
                        if let Some(sid) = g.series_order.get(i).or_else(|| g.series_order.first()).cloned() {
                            g.bind_series_to_viewport(i, &sid);
                        }
                    }
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "select_viewport" => {
                let idx = args["viewport"]
                    .as_u64()
                    .ok_or_else(|| anyhow!("missing `viewport` index (0..3)"))? as usize;
                let mut g = self.inner.write().expect("lock");
                if idx >= g.layout.viewport_count() {
                    bail!("viewport {idx} out of range for layout {}", g.layout.label());
                }
                g.active_viewport = idx;
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "load_series" => {
                let sid = args["series_id"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `series_id`"))?;
                let mut g = self.inner.write().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                if !g.series_map.contains_key(sid) {
                    bail!("series `{sid}` not found");
                }
                g.push_undo();
                g.bind_series_to_viewport(vp_idx, sid);
                g.active_viewport = vp_idx;
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "goto_slice" => {
                let mut g = self.inner.write().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                let target_idx = {
                    let vp = &g.viewports[vp_idx];
                    if vp.slice_count == 0 {
                        bail!("viewport {vp_idx} has no loaded series");
                    }
                    if let Some(delta) = args["delta"].as_i64() {
                        let next = (vp.slice_index as i64 + delta)
                            .clamp(0, (vp.slice_count - 1) as i64) as usize;
                        next
                    } else if let Some(one_based) = args["slice"].as_u64() {
                        (one_based.saturating_sub(1) as usize).min(vp.slice_count - 1)
                    } else if let Some(z_mm) = args["z_mm"].as_f64() {
                        let sid = vp.series_id.clone().unwrap_or_default();
                        g.series_map
                            .get(&sid)
                            .map(|s| nearest_slice_for_z(s, z_mm))
                            .unwrap_or(vp.slice_index)
                    } else {
                        bail!("provide `slice` (1-based), `delta` (+/-), or `z_mm`");
                    }
                };
                g.set_viewport_slice(vp_idx, target_idx);
                // Keep 3D crosshair in sync when scrolling an orthogonal MPR plane
                let moved_mode = g.viewports[vp_idx].view_mode;
                let moved_cnt = g.viewports[vp_idx].slice_count;
                if moved_cnt > 1 {
                    let frac = g.viewports[vp_idx].slice_index as f64 / (moved_cnt - 1) as f64;
                    match moved_mode {
                        ViewMode::Axial => g.crosshair_norm[2] = frac,
                        ViewMode::Coronal => g.crosshair_norm[1] = frac,
                        ViewMode::Sagittal => g.crosshair_norm[0] = frac,
                        ViewMode::Volume3d => {}
                    }
                }
                if g.sync_scroll && !args["no_sync"].as_bool().unwrap_or(false) {
                    let ref_z = g.viewports[vp_idx].current_slice_z_mm;
                    let ref_ratio = {
                        let vp = &g.viewports[vp_idx];
                        if vp.slice_count > 1 {
                            vp.slice_index as f64 / (vp.slice_count - 1) as f64
                        } else {
                            0.0
                        }
                    };
                    let visible = g.layout.viewport_count();
                    for other in 0..visible {
                        if other == vp_idx || g.viewports[other].view_mode != moved_mode {
                            continue;
                        }
                        if let Some(osid) = g.viewports[other].series_id.clone() {
                            if let Some(series) = g.series_map.get(&osid) {
                                let synced = if moved_mode == ViewMode::Axial {
                                    if let Some(z) = ref_z {
                                        nearest_slice_for_z(series, z)
                                    } else if series.slices.len() > 1 {
                                        ((series.slices.len() - 1) as f64 * ref_ratio).round() as usize
                                    } else {
                                        0
                                    }
                                } else {
                                    let ocnt = g.viewports[other].slice_count;
                                    if ocnt > 1 {
                                        ((ocnt - 1) as f64 * ref_ratio).round() as usize
                                    } else {
                                        0
                                    }
                                };
                                g.set_viewport_slice(other, synced);
                            }
                        }
                    }
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "set_mpr" => {
                let mut g = self.inner.write().expect("lock");
                if args["quad_mpr_3d"].as_bool().unwrap_or(false) {
                    let sid = args["series_id"]
                        .as_str()
                        .map(String::from)
                        .or_else(|| g.viewports[g.active_viewport].series_id.clone())
                        .or_else(|| g.series_order.first().cloned())
                        .ok_or_else(|| anyhow!("no loaded series for Quad MPR+3D"))?;
                    if !g.series_map.contains_key(&sid) {
                        bail!("series `{sid}` not found");
                    }
                    g.push_undo();
                    g.layout = LayoutMode::Grid2x2;
                    let modes = [
                        ViewMode::Axial,
                        ViewMode::Coronal,
                        ViewMode::Sagittal,
                        ViewMode::Volume3d,
                    ];
                    let active_wc = g.viewports[g.active_viewport].window_center;
                    let active_ww = g.viewports[g.active_viewport].window_width;
                    let active_preset = g.viewports[g.active_viewport].window_preset.clone();
                    for (i, mode) in modes.into_iter().enumerate() {
                        g.bind_series_to_viewport(i, &sid);
                        g.set_viewport_mode(i, mode);
                        g.viewports[i].window_center = active_wc;
                        g.viewports[i].window_width = active_ww;
                        g.viewports[i].window_preset = active_preset.clone();
                        g.viewports[i].show_crosshair = mode != ViewMode::Volume3d;
                    }
                    g.sync_crosshair_slices();
                    g.active_viewport = 3; // highlight 3D viewport ready for orbit/presets
                    g.bump();
                    return Ok(serde_json::to_value(g.snapshot())?);
                }

                let vp_idx = resolve_vp(&g, &args)?;
                if let Some(raw_mode) = args["view_mode"].as_str() {
                    let mode = ViewMode::parse(raw_mode)
                        .ok_or_else(|| anyhow!("unsupported view_mode `{raw_mode}` (axial|coronal|sagittal|volume3d)"))?;
                    g.push_undo();
                    g.set_viewport_mode(vp_idx, mode);
                }
                if let Some(ch) = args["show_crosshair"].as_bool() {
                    let apply_all = args["apply_all"].as_bool().unwrap_or(true);
                    if apply_all {
                        for vp in &mut g.viewports {
                            vp.show_crosshair = ch && vp.view_mode != ViewMode::Volume3d;
                        }
                    } else {
                        g.viewports[vp_idx].show_crosshair = ch;
                    }
                }
                if let Some(arr) = args["crosshair_norm"].as_array()
                    && arr.len() >= 3
                    && let (Some(nx), Some(ny), Some(nz)) =
                        (arr[0].as_f64(), arr[1].as_f64(), arr[2].as_f64())
                {
                    g.crosshair_norm = [
                        nx.clamp(0.0, 1.0),
                        ny.clamp(0.0, 1.0),
                        nz.clamp(0.0, 1.0),
                    ];
                    g.sync_crosshair_slices();
                }
                if let (Some(nx), Some(ny)) = (args["click_norm_x"].as_f64(), args["click_norm_y"].as_f64()) {
                    let nx = nx.clamp(0.0, 1.0);
                    let ny = ny.clamp(0.0, 1.0);
                    match g.viewports[vp_idx].view_mode {
                        ViewMode::Axial => {
                            g.crosshair_norm[0] = nx;
                            g.crosshair_norm[1] = ny;
                        }
                        ViewMode::Coronal => {
                            g.crosshair_norm[0] = nx;
                            g.crosshair_norm[2] = (1.0 - ny).clamp(0.0, 1.0);
                        }
                        ViewMode::Sagittal => {
                            g.crosshair_norm[1] = nx;
                            g.crosshair_norm[2] = (1.0 - ny).clamp(0.0, 1.0);
                        }
                        ViewMode::Volume3d => {}
                    }
                    g.sync_crosshair_slices();
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "set_slab" => {
                let mut g = self.inner.write().expect("lock");
                let apply_all = args["apply_all"].as_bool().unwrap_or(false);
                let indices: Vec<usize> = if apply_all {
                    (0..g.layout.viewport_count()).collect()
                } else {
                    vec![resolve_vp(&g, &args)?]
                };
                for vp_idx in indices {
                    if let Some(raw) = args["slab_mode"].as_str() {
                        let mode = SlabMode::parse(raw)
                            .ok_or_else(|| anyhow!("unsupported slab_mode `{raw}` (off|mip|minip|average)"))?;
                        g.viewports[vp_idx].slab_mode = mode;
                    }
                    if let Some(th) = args["slab_thickness_mm"].as_f64() {
                        g.viewports[vp_idx].slab_thickness_mm = th.clamp(1.0, 100.0);
                    }
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "set_3d" => {
                let mut g = self.inner.write().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                if g.viewports[vp_idx].view_mode != ViewMode::Volume3d
                    && args["enable_3d"].as_bool().unwrap_or(true)
                {
                    g.set_viewport_mode(vp_idx, ViewMode::Volume3d);
                }
                let vp = &mut g.viewports[vp_idx];
                if args["reset"].as_bool().unwrap_or(false) {
                    vp.vr_yaw_deg = 25.0;
                    vp.vr_pitch_deg = -12.0;
                    vp.vr_clip = 0.0;
                    vp.vr_clip_axis = "y".into();
                    vp.zoom = 1.0;
                    vp.pan_x = 0.0;
                    vp.pan_y = 0.0;
                }
                if let Some(raw) = args["preset"].as_str() {
                    let preset = Volume3dPreset::parse(raw).ok_or_else(|| {
                        anyhow!("unsupported 3D preset `{raw}` (bone|thorax|vessels|airways|soft_tissue|skin)")
                    })?;
                    vp.vr_preset = preset;
                }
                if let Some(yaw) = args["yaw_deg"].as_f64() {
                    vp.vr_yaw_deg = yaw.rem_euclid(360.0);
                }
                if let Some(dyaw) = args["delta_yaw"].as_f64() {
                    vp.vr_yaw_deg = (vp.vr_yaw_deg + dyaw).rem_euclid(360.0);
                }
                if let Some(pitch) = args["pitch_deg"].as_f64() {
                    vp.vr_pitch_deg = pitch.clamp(-85.0, 85.0);
                }
                if let Some(dpitch) = args["delta_pitch"].as_f64() {
                    vp.vr_pitch_deg = (vp.vr_pitch_deg + dpitch).clamp(-85.0, 85.0);
                }
                if let Some(clip) = args["clip"].as_f64() {
                    vp.vr_clip = clip.clamp(0.0, 0.90);
                }
                if let Some(dclip) = args["delta_clip"].as_f64() {
                    vp.vr_clip = (vp.vr_clip + dclip).clamp(0.0, 0.90);
                }
                if let Some(axis) = args["clip_axis"].as_str() {
                    let a = axis.trim().to_ascii_lowercase();
                    if matches!(a.as_str(), "x" | "y" | "z") {
                        vp.vr_clip_axis = a;
                    }
                }
                if let Some(z) = args["zoom"].as_f64() {
                    vp.zoom = z.clamp(0.35, 8.0);
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "set_window" => {
                let mut g = self.inner.write().expect("lock");
                let apply_all = args["apply_all"].as_bool().unwrap_or(false);
                let indices: Vec<usize> = if apply_all {
                    (0..g.layout.viewport_count()).collect()
                } else {
                    vec![resolve_vp(&g, &args)?]
                };
                for vp_idx in indices {
                    if let Some(preset_name) = args["preset"].as_str() {
                        let lower = preset_name.trim().to_ascii_lowercase();
                        if lower == "default" || lower == "reset" {
                            if let Some(slice) = g.current_slice(vp_idx).cloned() {
                                let vp = &mut g.viewports[vp_idx];
                                vp.window_center = slice.default_wc;
                                vp.window_width = slice.default_ww;
                                vp.window_preset = "default".into();
                            }
                        } else if lower == "auto" {
                            if let Some(slice) = g.current_slice(vp_idx).cloned() {
                                let (wc, ww) = measure::auto_window(&slice);
                                let vp = &mut g.viewports[vp_idx];
                                vp.window_center = wc;
                                vp.window_width = ww;
                                vp.window_preset = "auto".into();
                            }
                        } else if let Some(spec) = lookup_window_preset(preset_name) {
                            let vp = &mut g.viewports[vp_idx];
                            vp.window_center = spec.center;
                            vp.window_width = spec.width;
                            vp.window_preset = spec.id.to_string();
                        } else {
                            bail!("unknown window preset `{preset_name}`");
                        }
                    } else {
                        let vp = &mut g.viewports[vp_idx];
                        if let Some(wc) = args["window_center"].as_f64() {
                            vp.window_center = wc;
                        }
                        if let Some(ww) = args["window_width"].as_f64() {
                            vp.window_width = ww.max(1.0);
                        }
                        if let Some(dwc) = args["delta_center"].as_f64() {
                            vp.window_center += dwc;
                        }
                        if let Some(dww) = args["delta_width"].as_f64() {
                            vp.window_width = (vp.window_width + dww).max(1.0);
                        }
                        vp.window_preset = "custom".into();
                    }
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "set_lut" => {
                let raw = args["lut"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `lut` (grayscale|hot_iron|pet|rainbow|cool_blue|bone_warm)"))?;
                let lut = LutKind::parse(raw)
                    .ok_or_else(|| anyhow!("unknown LUT `{raw}`"))?;
                let mut g = self.inner.write().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                g.viewports[vp_idx].lut = lut;
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "set_transform" => {
                let mut g = self.inner.write().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                let vp = &mut g.viewports[vp_idx];
                if args["reset"].as_bool().unwrap_or(false) {
                    vp.zoom = 1.0;
                    vp.pan_x = 0.0;
                    vp.pan_y = 0.0;
                    vp.rotate_deg = 0;
                    vp.flip_h = false;
                    vp.flip_v = false;
                    vp.invert = false;
                }
                if let Some(z) = args["zoom"].as_f64() {
                    vp.zoom = z.clamp(0.25, 16.0);
                }
                if let Some(zf) = args["zoom_factor"].as_f64() {
                    vp.zoom = (vp.zoom * zf).clamp(0.25, 16.0);
                }
                if let Some(px) = args["pan_x"].as_f64() {
                    vp.pan_x = px.clamp(-2.0, 2.0);
                }
                if let Some(py) = args["pan_y"].as_f64() {
                    vp.pan_y = py.clamp(-2.0, 2.0);
                }
                if let Some(deg) = args["rotate_deg"].as_i64() {
                    vp.rotate_deg = ((deg as i32 % 360) + 360) % 360;
                }
                if let Some(ddeg) = args["rotate_delta"].as_i64() {
                    vp.rotate_deg = (((vp.rotate_deg + ddeg as i32) % 360) + 360) % 360;
                }
                if let Some(fh) = args["flip_h"].as_bool() {
                    vp.flip_h = fh;
                }
                if args["toggle_flip_h"].as_bool().unwrap_or(false) {
                    vp.flip_h = !vp.flip_h;
                }
                if let Some(fv) = args["flip_v"].as_bool() {
                    vp.flip_v = fv;
                }
                if args["toggle_flip_v"].as_bool().unwrap_or(false) {
                    vp.flip_v = !vp.flip_v;
                }
                if let Some(inv) = args["invert"].as_bool() {
                    vp.invert = inv;
                }
                if args["toggle_invert"].as_bool().unwrap_or(false) {
                    vp.invert = !vp.invert;
                }
                if let Some(ov) = args["show_overlay"].as_bool() {
                    vp.show_overlay = ov;
                }
                if let Some(ann) = args["show_annotations"].as_bool() {
                    vp.show_annotations = ann;
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "set_options" => {
                let mut g = self.inner.write().expect("lock");
                if let Some(sync) = args["sync_scroll"].as_bool() {
                    g.sync_scroll = sync;
                }
                if let Some(mask) = args["mask_identity"].as_bool() {
                    g.mask_identity = mask;
                    g.refresh_patient_labels();
                }
                if let Some(ov) = args["show_overlay"].as_bool() {
                    for vp in &mut g.viewports {
                        vp.show_overlay = ov;
                    }
                }
                if let Some(sa) = args["show_annotations"].as_bool() {
                    for vp in &mut g.viewports {
                        vp.show_annotations = sa;
                    }
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "probe_hu" => {
                let mut g = self.inner.write().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                let x = args["x"].as_f64().ok_or_else(|| anyhow!("missing `x` pixel coordinate"))?;
                let y = args["y"].as_f64().ok_or_else(|| anyhow!("missing `y` pixel coordinate"))?;
                let sid = g.viewports[vp_idx]
                    .series_id
                    .clone()
                    .ok_or_else(|| anyhow!("viewport {vp_idx} has no loaded series"))?;
                let sidx = g.viewports[vp_idx].slice_index;
                let slice = g
                    .current_slice(vp_idx)
                    .ok_or_else(|| anyhow!("slice not available"))?;
                let res = measure::probe_slice(slice, &sid, sidx, x.max(0.0).round() as u32, y.max(0.0).round() as u32);
                g.last_probe = Some(res.clone());
                g.bump();
                Ok(serde_json::to_value(res)?)
            }
            "measure" | "annotate" => {
                let mut g = self.inner.write().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                let kind_raw = args["kind"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `kind` (ruler|recist|angle|cobb|roi_ellipse|roi_rect|roi_polygon|arrow|text|probe)"))?;
                let kind = AnnotationKind::parse(kind_raw)
                    .ok_or_else(|| anyhow!("unsupported annotation kind `{kind_raw}`"))?;
                let pts = parse_points(&args["points"])?;
                let label = args["label"].as_str().unwrap_or("").trim().to_string();
                let color = args["color"]
                    .as_str()
                    .unwrap_or_else(|| default_color_for_kind(kind))
                    .to_string();
                let created_by = args["created_by"].as_str().unwrap_or("ai").to_string();

                let sid = g.viewports[vp_idx]
                    .series_id
                    .clone()
                    .ok_or_else(|| anyhow!("viewport {vp_idx} has no loaded series"))?;
                let sidx = g.viewports[vp_idx].slice_index;
                let slice = g
                    .current_slice(vp_idx)
                    .cloned()
                    .ok_or_else(|| anyhow!("slice not available"))?;

                let mut length_mm = None;
                let mut secondary_length_mm = None;
                let mut angle_deg = None;
                let mut roi_stats = None;
                let mut hu_value = None;

                match kind {
                    AnnotationKind::Ruler => {
                        if pts.len() < 2 {
                            bail!("ruler requires 2 points [[x1,y1],[x2,y2]]");
                        }
                        length_mm = Some(measure::round2(measure::distance_mm(pts[0], pts[1], slice.pixel_spacing)));
                    }
                    AnnotationKind::Recist => {
                        if pts.len() < 2 {
                            bail!("recist requires 2 or 4 points");
                        }
                        length_mm = Some(measure::round2(measure::distance_mm(pts[0], pts[1], slice.pixel_spacing)));
                        if pts.len() >= 4 {
                            secondary_length_mm = Some(measure::round2(measure::distance_mm(
                                pts[2],
                                pts[3],
                                slice.pixel_spacing,
                            )));
                        }
                    }
                    AnnotationKind::Angle => {
                        if pts.len() < 3 {
                            bail!("angle requires 3 points [p1, vertex, p2]");
                        }
                        angle_deg = Some(measure::round2(measure::angle_deg(
                            pts[0],
                            pts[1],
                            pts[2],
                            slice.pixel_spacing,
                        )));
                    }
                    AnnotationKind::Cobb => {
                        if pts.len() < 4 {
                            bail!("cobb angle requires 4 points [a1, a2, b1, b2]");
                        }
                        angle_deg = Some(measure::round2(measure::cobb_angle_deg(
                            pts[0],
                            pts[1],
                            pts[2],
                            pts[3],
                            slice.pixel_spacing,
                        )));
                    }
                    AnnotationKind::RoiEllipse => {
                        if pts.len() < 2 {
                            bail!("roi_ellipse requires 2 bounding corners [[x1,y1],[x2,y2]]");
                        }
                        roi_stats = Some(measure::roi_ellipse_stats(&slice, pts[0], pts[1]));
                    }
                    AnnotationKind::RoiRect => {
                        if pts.len() < 2 {
                            bail!("roi_rect requires 2 bounding corners [[x1,y1],[x2,y2]]");
                        }
                        roi_stats = Some(measure::roi_rect_stats(&slice, pts[0], pts[1]));
                    }
                    AnnotationKind::RoiPolygon => {
                        if pts.len() < 3 {
                            bail!("roi_polygon requires at least 3 points");
                        }
                        roi_stats = Some(measure::roi_polygon_stats(&slice, &pts));
                    }
                    AnnotationKind::Probe => {
                        if pts.is_empty() {
                            bail!("probe requires 1 point [[x,y]]");
                        }
                        let pr = measure::probe_slice(
                            &slice,
                            &sid,
                            sidx,
                            pts[0][0].max(0.0).round() as u32,
                            pts[0][1].max(0.0).round() as u32,
                        );
                        hu_value = Some(pr.hu);
                        g.last_probe = Some(pr);
                    }
                    AnnotationKind::Arrow => {
                        if pts.len() < 2 {
                            bail!("arrow requires 2 points [tail, tip]");
                        }
                    }
                    AnnotationKind::Text => {
                        if pts.is_empty() {
                            bail!("text annotation requires 1 point [[x,y]]");
                        }
                    }
                }

                let ann = Annotation {
                    id: format!("ann-{}", &Uuid::new_v4().to_string()[..8]),
                    series_id: sid,
                    slice_index: sidx,
                    kind,
                    label,
                    points: pts,
                    color,
                    length_mm,
                    secondary_length_mm,
                    angle_deg,
                    roi_stats,
                    hu_value,
                    created_by,
                };
                g.push_undo();
                g.annotations.push(ann.clone());
                g.bump();
                Ok(json!({
                    "annotation": ann,
                    "revision": g.revision,
                    "total_annotations": g.annotations.len(),
                }))
            }
            "remove_annotation" => {
                let mut g = self.inner.write().expect("lock");
                if args["clear_all"].as_bool().unwrap_or(false) {
                    g.push_undo();
                    g.annotations.clear();
                    g.bump();
                    return Ok(serde_json::to_value(g.snapshot())?);
                }
                let id = args["id"].as_str().ok_or_else(|| anyhow!("missing annotation `id`"))?;
                let before = g.annotations.len();
                g.push_undo();
                g.annotations.retain(|a| a.id != id);
                if g.annotations.len() == before {
                    g.undo_stack.pop();
                    bail!("annotation `{id}` not found");
                }
                g.bump();
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "undo" => {
                let mut g = self.inner.write().expect("lock");
                if let Some(prev) = g.undo_stack.pop() {
                    let curr = g.capture_undo_frame();
                    g.redo_stack.push(curr);
                    g.annotations = prev.annotations;
                    g.viewports = prev.viewports;
                    g.layout = prev.layout;
                    g.active_viewport = prev.active_viewport;
                    g.bump();
                }
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "redo" => {
                let mut g = self.inner.write().expect("lock");
                if let Some(next) = g.redo_stack.pop() {
                    let curr = g.capture_undo_frame();
                    g.undo_stack.push(curr);
                    g.annotations = next.annotations;
                    g.viewports = next.viewports;
                    g.layout = next.layout;
                    g.active_viewport = next.active_viewport;
                    g.bump();
                }
                Ok(serde_json::to_value(g.snapshot())?)
            }
            "inspect_tags" => {
                let g = self.inner.read().expect("lock");
                let vp_idx = resolve_vp(&g, &args)?;
                let filter = args["filter"].as_str();
                let slice = g
                    .current_slice(vp_idx)
                    .ok_or_else(|| anyhow!("viewport {vp_idx} has no loaded slice"))?;
                let tags = dicom_io::inspect_tags(&slice.file_path, filter, g.mask_identity)?;
                Ok(json!({
                    "viewport": vp_idx,
                    "file": clean_path_display(&slice.file_path),
                    "masked": g.mask_identity,
                    "count": tags.len(),
                    "tags": tags,
                }))
            }
            "anonymize_export" => {
                let out_raw = args["output_dir"]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing `output_dir`"))?;
                let alias = args["patient_alias"].as_str().unwrap_or("ANON-PATIENT");
                let format = args["format"].as_str().unwrap_or("dicom");
                let out_dir = PathBuf::from(out_raw);
                fs::create_dir_all(&out_dir)?;

                let g = self.inner.read().expect("lock");
                if format.eq_ignore_ascii_case("png") {
                    let vp_idx = resolve_vp(&g, &args)?;
                    let png = self.render_viewport_png_locked(&g, vp_idx, 768, 768, false)?;
                    let out_file = out_dir.join(format!("{alias}_vp{vp_idx}_redacted.png"));
                    fs::write(&out_file, png)?;
                    return Ok(json!({
                        "format": "png",
                        "exported_files": [clean_path_display(&out_file)],
                        "patient_alias": alias,
                    }));
                }

                let series_id = args["series_id"]
                    .as_str()
                    .map(String::from)
                    .or_else(|| g.viewports[g.active_viewport].series_id.clone())
                    .ok_or_else(|| anyhow!("no series selected to export"))?;
                let series = g
                    .series_map
                    .get(&series_id)
                    .ok_or_else(|| anyhow!("series `{series_id}` not found"))?;
                let mut exported = Vec::new();
                for (i, slice) in series.slices.iter().enumerate() {
                    let dst = out_dir.join(format!("{alias}_{series_id}_{:04}.dcm", i + 1));
                    dicom_io::anonymize_dicom_file(&slice.file_path, &dst, alias)?;
                    exported.push(clean_path_display(&dst));
                }
                Ok(json!({
                    "format": "dicom",
                    "series_id": series_id,
                    "patient_alias": alias,
                    "count": exported.len(),
                    "exported_files": exported,
                }))
            }
            other => bail!("unknown medical action `{other}`"),
        }
    }

    /// Render a single viewport to PNG bytes.
    pub fn render_viewport_png(
        &self,
        viewport_index: usize,
        width: u32,
        height: u32,
        burn_hud: bool,
    ) -> Result<Vec<u8>> {
        let g = self.inner.read().expect("lock");
        self.render_viewport_png_locked(&g, viewport_index, width, height, burn_hud)
    }

    fn render_viewport_png_locked(
        &self,
        g: &WorkspaceInner,
        viewport_index: usize,
        width: u32,
        height: u32,
        burn_hud: bool,
    ) -> Result<Vec<u8>> {
        let vp = g
            .viewports
            .get(viewport_index)
            .ok_or_else(|| anyhow!("invalid viewport index {viewport_index}"))?;
        let sid = vp
            .series_id
            .as_deref()
            .ok_or_else(|| anyhow!("viewport {viewport_index} has no loaded series"))?;
        let series = g
            .series_map
            .get(sid)
            .ok_or_else(|| anyhow!("series `{sid}` not found"))?;
        let img = self.render_viewport_rgba_locked(g, series, vp, width, height, burn_hud)?;
        render::encode_png(&img)
    }

    fn render_viewport_rgba_locked(
        &self,
        g: &WorkspaceInner,
        series: &LoadedSeries,
        vp: &ViewportState,
        width: u32,
        height: u32,
        burn_hud: bool,
    ) -> Result<RgbaImage> {
        let sid = series.series_id.as_str();
        if vp.view_mode == ViewMode::Volume3d {
            let vol = series
                .volume()
                .ok_or_else(|| anyhow!("failed to build 3D volume for `{sid}`"))?;
            return Ok(vol.render_volume_3d_rgba(vp, width, height));
        }
        if vp.view_mode != ViewMode::Axial || vp.slab_mode != SlabMode::Off || vp.show_crosshair {
            let vol = series
                .volume()
                .ok_or_else(|| anyhow!("failed to build MPR volume for `{sid}`"))?;
            return Ok(vol.render_mpr_rgba(vp, g.crosshair_norm, width, height));
        }
        let slice = series
            .slices
            .get(vp.slice_index)
            .ok_or_else(|| anyhow!("slice index out of range"))?;
        let anns: Vec<Annotation> = g
            .annotations
            .iter()
            .filter(|a| a.series_id == sid && a.slice_index == vp.slice_index)
            .cloned()
            .collect();
        Ok(render::render_slice_rgba(slice, vp, &anns, width, height, burn_hud))
    }

    /// Render a thumbnail for a series (middle slice).
    pub fn render_series_thumbnail_png(&self, series_id: &str, size: u32) -> Result<Vec<u8>> {
        let g = self.inner.read().expect("lock");
        let series = g
            .series_map
            .get(series_id)
            .ok_or_else(|| anyhow!("series `{series_id}` not found"))?;
        let mid = series.slices.len() / 2;
        let slice = series
            .slices
            .get(mid)
            .ok_or_else(|| anyhow!("series `{series_id}` is empty"))?;
        let mut vp = ViewportState::empty(0);
        vp.window_center = slice.default_wc;
        vp.window_width = slice.default_ww;
        vp.show_overlay = false;
        vp.show_annotations = false;
        let img = render::render_slice_rgba(slice, &vp, &[], size, size, false);
        render::encode_png(&img)
    }

    /// Render a diagnostic capture for AI inspection:
    /// - `mode = "viewport"` (default): single active viewport with HUD + annotations
    /// - `mode = "layout"`: composite of all visible viewports in current layout
    /// - `mode = "slices"`: evenly sampled or explicit slice list contact sheet
    /// - `mode = "windows"`: multi-window comparison (lung / mediastinum / bone / current) of active slice
    pub fn render_ai_capture_png(
        &self,
        mode: &str,
        viewport_index: Option<usize>,
        slices_arg: Option<&[usize]>,
        tile_size: u32,
    ) -> Result<(Vec<u8>, u32, u32, String)> {
        let g = self.inner.read().expect("lock");
        let vp_idx = viewport_index.unwrap_or(g.active_viewport).min(3);
        let tile_size = tile_size.clamp(192, 768);

        let (img, summary) = match mode.trim().to_ascii_lowercase().as_str() {
            "layout" => {
                let count = g.layout.viewport_count();
                let mut tiles = Vec::new();
                for i in 0..count {
                    let vp = &g.viewports[i];
                    if let Some(sid) = vp.series_id.as_deref()
                        && let Some(series) = g.series_map.get(sid)
                        && let Ok(tile) =
                            self.render_viewport_rgba_locked(&g, series, vp, tile_size, tile_size, true)
                    {
                        tiles.push((format!("VP{} {}", i + 1, vp.view_mode.label()), tile));
                    }
                }
                let cols_grid = match g.layout {
                    LayoutMode::Single | LayoutMode::Stacked => 1,
                    LayoutMode::SideBySide | LayoutMode::Grid2x2 => 2,
                };
                let composed = render::compose_montage(&tiles, cols_grid);
                (composed, format!("layout {} ({} viewports)", g.layout.label(), tiles.len()))
            }
            "windows" => {
                let vp = &g.viewports[vp_idx];
                let slice = g
                    .current_slice(vp_idx)
                    .ok_or_else(|| anyhow!("viewport {vp_idx} has no loaded slice"))?;
                let presets = [
                    ("LUNG (-600/1500)", -600.0, 1500.0),
                    ("MEDIASTINUM (50/350)", 50.0, 350.0),
                    ("BONE (300/2000)", 300.0, 2000.0),
                    ("CURRENT", vp.window_center, vp.window_width),
                ];
                let mut tiles = Vec::new();
                for (name, wc, ww) in presets {
                    let mut tmp_vp = vp.clone();
                    tmp_vp.window_center = wc;
                    tmp_vp.window_width = ww;
                    tmp_vp.show_overlay = false;
                    let tile = render::render_slice_rgba(slice, &tmp_vp, &[], tile_size, tile_size, false);
                    tiles.push((name.to_string(), tile));
                }
                let composed = render::compose_montage(&tiles, 2);
                (composed, format!("4-window comparison on slice {}", vp.slice_index + 1))
            }
            "slices" => {
                let vp = &g.viewports[vp_idx];
                let sid = vp
                    .series_id
                    .as_deref()
                    .ok_or_else(|| anyhow!("viewport {vp_idx} has no loaded series"))?;
                let series = g
                    .series_map
                    .get(sid)
                    .ok_or_else(|| anyhow!("series `{sid}` not found"))?;
                let total = series.slices.len();
                let picked: Vec<usize> = if let Some(explicit) = slices_arg.filter(|s| !s.is_empty()) {
                    explicit
                        .iter()
                        .map(|&s| s.saturating_sub(1).min(total.saturating_sub(1)))
                        .take(9)
                        .collect()
                } else {
                    let n = total.min(6);
                    (0..n)
                        .map(|i| {
                            if n <= 1 {
                                0
                            } else {
                                (i * (total - 1)) / (n - 1)
                            }
                        })
                        .collect()
                };
                let mut tiles = Vec::new();
                for sidx in &picked {
                    let slice = &series.slices[*sidx];
                    let mut tmp_vp = vp.clone();
                    tmp_vp.slice_index = *sidx;
                    tmp_vp.show_overlay = false;
                    let anns: Vec<Annotation> = g
                        .annotations
                        .iter()
                        .filter(|a| a.series_id == sid && a.slice_index == *sidx)
                        .cloned()
                        .collect();
                    let tile = render::render_slice_rgba(slice, &tmp_vp, &anns, tile_size, tile_size, false);
                    let z_label = slice
                        .z_position()
                        .map(|z| format!("S{} Z:{z:.0}", sidx + 1))
                        .unwrap_or_else(|| format!("S{}", sidx + 1));
                    tiles.push((z_label, tile));
                }
                let cols_grid = if tiles.len() <= 4 { 2 } else { 3 };
                let composed = render::compose_montage(&tiles, cols_grid);
                (composed, format!("slice montage ({} slices from {sid})", tiles.len()))
            }
            _ => {
                let vp = &g.viewports[vp_idx];
                let sid = vp
                    .series_id
                    .as_deref()
                    .ok_or_else(|| anyhow!("viewport {vp_idx} has no loaded series"))?;
                let series = g
                    .series_map
                    .get(sid)
                    .ok_or_else(|| anyhow!("series `{sid}` not found"))?;
                let dim = tile_size.max(512);
                let rendered = self.render_viewport_rgba_locked(&g, series, vp, dim, dim, true)?;
                (
                    rendered,
                    format!(
                        "viewport {} ({} {} slice {}/{} W:{:.0} L:{:.0})",
                        vp_idx,
                        sid,
                        vp.view_mode.label(),
                        vp.slice_index + 1,
                        vp.slice_count,
                        vp.window_width,
                        vp.window_center
                    ),
                )
            }
        };

        let w = img.width();
        let h = img.height();
        let png = render::encode_png(&img)?;
        Ok((png, w, h, summary))
    }

    pub fn inspect_series_tags(
        &self,
        series_id: &str,
        slice_index: usize,
        filter: Option<&str>,
    ) -> Result<Vec<DicomTagEntry>> {
        let g = self.inner.read().expect("lock");
        let series = g
            .series_map
            .get(series_id)
            .ok_or_else(|| anyhow!("series `{series_id}` not found"))?;
        let slice = series
            .slices
            .get(slice_index.min(series.slices.len().saturating_sub(1)))
            .ok_or_else(|| anyhow!("series `{series_id}` is empty"))?;
        dicom_io::inspect_tags(&slice.file_path, filter, g.mask_identity)
    }
}

impl WorkspaceInner {
    fn bump(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn capture_undo_frame(&self) -> UndoFrame {
        UndoFrame {
            annotations: self.annotations.clone(),
            viewports: self.viewports.clone(),
            layout: self.layout,
            active_viewport: self.active_viewport,
        }
    }

    fn push_undo(&mut self) {
        let frame = self.capture_undo_frame();
        self.undo_stack.push(frame);
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    fn current_slice(&self, vp_idx: usize) -> Option<&DecodedSlice> {
        let vp = self.viewports.get(vp_idx)?;
        let sid = vp.series_id.as_deref()?;
        let series = self.series_map.get(sid)?;
        series.slices.get(vp.slice_index)
    }

    fn bind_series_to_viewport(&mut self, vp_idx: usize, series_id: &str) {
        let Some(series) = self.series_map.get(series_id) else {
            return;
        };
        let mid = series.slices.len() / 2;
        let first = &series.slices[mid];
        let patient_display = if self.mask_identity {
            "ANON-PATIENT".to_string()
        } else if first.patient_id.is_empty() {
            first.patient_name.clone()
        } else {
            format!("{} ({})", first.patient_name, first.patient_id)
        };
        self.viewports[vp_idx] = ViewportState {
            index: vp_idx,
            series_id: Some(series_id.to_string()),
            view_mode: ViewMode::Axial,
            slab_mode: SlabMode::Off,
            slab_thickness_mm: 10.0,
            vr_preset: Volume3dPreset::Bone,
            vr_yaw_deg: 25.0,
            vr_pitch_deg: -12.0,
            vr_clip: 0.0,
            vr_clip_axis: "y".into(),
            show_crosshair: false,
            slice_index: mid,
            slice_count: series.slices.len(),
            window_center: first.default_wc,
            window_width: first.default_ww,
            window_preset: "default".into(),
            lut: LutKind::Grayscale,
            invert: false,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            rotate_deg: 0,
            flip_h: false,
            flip_v: false,
            show_overlay: true,
            show_annotations: true,
            current_slice_z_mm: first.z_position(),
            rows: first.rows,
            cols: first.cols,
            pixel_spacing: first.pixel_spacing,
            modality: first.modality.clone(),
            series_description: series.description.clone(),
            patient_display,
            study_date: first.study_date.clone(),
        };
    }

    fn set_viewport_mode(&mut self, vp_idx: usize, mode: ViewMode) {
        let Some(sid) = self.viewports[vp_idx].series_id.clone() else {
            self.viewports[vp_idx].view_mode = mode;
            return;
        };
        let Some(series) = self.series_map.get(&sid) else {
            self.viewports[vp_idx].view_mode = mode;
            return;
        };
        let first = series.slices.first();
        let count = match mode {
            ViewMode::Axial | ViewMode::Volume3d => series.slices.len(),
            ViewMode::Coronal => first.map(|s| s.rows as usize).unwrap_or(1),
            ViewMode::Sagittal => first.map(|s| s.cols as usize).unwrap_or(1),
        };
        let frac = match mode {
            ViewMode::Axial | ViewMode::Volume3d => self.crosshair_norm[2],
            ViewMode::Coronal => self.crosshair_norm[1],
            ViewMode::Sagittal => self.crosshair_norm[0],
        };
        let target_idx = if count > 1 {
            ((count - 1) as f64 * frac).round() as usize
        } else {
            0
        };
        let vp = &mut self.viewports[vp_idx];
        vp.view_mode = mode;
        vp.slice_count = count;
        vp.slice_index = target_idx.min(count.saturating_sub(1));
        if mode == ViewMode::Volume3d {
            vp.show_crosshair = false;
        }
    }

    fn sync_crosshair_slices(&mut self) {
        let ch = self.crosshair_norm;
        for vp_idx in 0..4 {
            let mode = self.viewports[vp_idx].view_mode;
            let cnt = self.viewports[vp_idx].slice_count;
            if cnt <= 1 || mode == ViewMode::Volume3d {
                continue;
            }
            let frac = match mode {
                ViewMode::Axial => ch[2],
                ViewMode::Coronal => ch[1],
                ViewMode::Sagittal => ch[0],
                ViewMode::Volume3d => 0.5,
            };
            let target = ((cnt - 1) as f64 * frac).round() as usize;
            self.set_viewport_slice(vp_idx, target);
        }
    }

    fn set_viewport_slice(&mut self, vp_idx: usize, slice_idx: usize) {
        let Some(sid) = self.viewports[vp_idx].series_id.clone() else {
            return;
        };
        let Some(series) = self.series_map.get(&sid) else {
            return;
        };
        if series.slices.is_empty() {
            return;
        }
        let mode = self.viewports[vp_idx].view_mode;
        let max_cnt = match mode {
            ViewMode::Axial | ViewMode::Volume3d => series.slices.len(),
            ViewMode::Coronal => series.slices[0].rows as usize,
            ViewMode::Sagittal => series.slices[0].cols as usize,
        };
        let clamped = slice_idx.min(max_cnt.saturating_sub(1));
        let vp = &mut self.viewports[vp_idx];
        vp.slice_count = max_cnt;
        vp.slice_index = clamped;
        if mode == ViewMode::Axial {
            let slice = &series.slices[clamped];
            vp.current_slice_z_mm = slice.z_position();
            vp.rows = slice.rows;
            vp.cols = slice.cols;
            vp.pixel_spacing = slice.pixel_spacing;
        }
    }

    fn refresh_patient_labels(&mut self) {
        let mask = self.mask_identity;
        for vp in &mut self.viewports {
            if let Some(ref sid) = vp.series_id {
                if let Some(series) = self.series_map.get(sid) {
                    if let Some(first) = series.slices.first() {
                        vp.patient_display = if mask {
                            "ANON-PATIENT".to_string()
                        } else if first.patient_id.is_empty() {
                            first.patient_name.clone()
                        } else {
                            format!("{} ({})", first.patient_name, first.patient_id)
                        };
                    }
                }
            }
        }
    }

    fn snapshot(&self) -> WorkspaceSnapshot {
        let studies = if self.mask_identity {
            self.studies
                .iter()
                .map(|s| StudySummary {
                    patient_name: "ANON-PATIENT".into(),
                    patient_id: "ANON".into(),
                    patient_birth_date: "****".into(),
                    institution: "[MASKED]".into(),
                    ..s.clone()
                })
                .collect()
        } else {
            self.studies.clone()
        };
        WorkspaceSnapshot {
            revision: self.revision,
            loaded_root: self.loaded_root.clone(),
            studies,
            layout: self.layout,
            active_viewport: self.active_viewport,
            sync_scroll: self.sync_scroll,
            mask_identity: self.mask_identity,
            crosshair_norm: self.crosshair_norm,
            viewports: self.viewports.clone(),
            annotations: self.annotations.clone(),
            last_probe: self.last_probe.clone(),
            can_undo: !self.undo_stack.is_empty(),
            can_redo: !self.redo_stack.is_empty(),
            disclaimer: DISCLAIMER.to_string(),
        }
    }
}

fn resolve_vp(g: &WorkspaceInner, args: &Value) -> Result<usize> {
    let idx = args["viewport"]
        .as_u64()
        .map(|v| v as usize)
        .unwrap_or(g.active_viewport);
    if idx >= 4 {
        bail!("viewport index {idx} out of range (0..3)");
    }
    Ok(idx)
}

fn nearest_slice_for_z(series: &LoadedSeries, target_z: f64) -> usize {
    let mut best_idx = 0usize;
    let mut best_dist = f64::INFINITY;
    for (idx, slice) in series.slices.iter().enumerate() {
        if let Some(z) = slice.z_position() {
            let d = (z - target_z).abs();
            if d < best_dist {
                best_dist = d;
                best_idx = idx;
            }
        }
    }
    best_idx
}

fn parse_points(val: &Value) -> Result<Vec<[f64; 2]>> {
    let arr = val
        .as_array()
        .ok_or_else(|| anyhow!("missing `points` array of [x, y] pairs"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(pair) = item.as_array() {
            if pair.len() >= 2 {
                if let (Some(x), Some(y)) = (pair[0].as_f64(), pair[1].as_f64()) {
                    out.push([x, y]);
                    continue;
                }
            }
        }
        if let (Some(x), Some(y)) = (item["x"].as_f64(), item["y"].as_f64()) {
            out.push([x, y]);
            continue;
        }
        bail!("invalid point entry in `points`; expected [x, y] or {{x, y}}");
    }
    Ok(out)
}

fn default_color_for_kind(kind: AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Ruler | AnnotationKind::Recist => "#34d399",
        AnnotationKind::Angle | AnnotationKind::Cobb => "#38bdf8",
        AnnotationKind::RoiEllipse | AnnotationKind::RoiRect | AnnotationKind::RoiPolygon => "#facc15",
        AnnotationKind::Arrow | AnnotationKind::Text => "#fb923c",
        AnnotationKind::Probe => "#a78bfa",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn phantom_dicom_roundtrip_measure_and_anonymize() {
        let tmp = tempdir().unwrap();
        let ws = MedicalWorkspace::new();
        let snap = ws.load_demo_phantom(tmp.path()).unwrap();
        assert_eq!(snap.studies.len(), 1);
        assert_eq!(snap.studies[0].series.len(), 2);
        assert_eq!(snap.layout, LayoutMode::SideBySide);
        assert_eq!(snap.viewports[0].slice_count, 24);
        assert_eq!(snap.viewports[0].slice_index, 11); // 1-based slice 12
        assert_eq!(snap.viewports[0].window_preset, "lung");

        // Probe nodule core (x=88, y=112) vs lung parenchyma (x=65, y=125) vs spine (x=128, y=176)
        let p_nodule = ws
            .apply_action(json!({"action": "probe_hu", "viewport": 0, "x": 88, "y": 112}))
            .unwrap();
        let p_lung = ws
            .apply_action(json!({"action": "probe_hu", "viewport": 0, "x": 65, "y": 125}))
            .unwrap();
        let p_spine = ws
            .apply_action(json!({"action": "probe_hu", "viewport": 0, "x": 128, "y": 176}))
            .unwrap();
        assert!(p_nodule["hu"].as_f64().unwrap() > -50.0, "nodule HU={p_nodule}");
        assert!(p_lung["hu"].as_f64().unwrap() < -650.0, "lung HU={p_lung}");
        assert!(p_spine["hu"].as_f64().unwrap() > 200.0, "spine HU={p_spine}");

        // Measure RECIST + ROI ellipse on the pulmonary nodule
        let recist = ws
            .apply_action(json!({
                "action": "measure",
                "viewport": 0,
                "kind": "recist",
                "label": "RUL nodule",
                "points": [[83.5, 112.0], [92.5, 112.0], [88.0, 108.0], [88.0, 116.0]]
            }))
            .unwrap();
        let l1 = recist["annotation"]["length_mm"].as_f64().unwrap();
        assert!((l1 - 12.15).abs() < 0.2, "expected ~12.15mm, got {l1}");

        let roi = ws
            .apply_action(json!({
                "action": "measure",
                "viewport": 0,
                "kind": "roi_ellipse",
                "points": [[84.0, 108.0], [92.0, 116.0]]
            }))
            .unwrap();
        assert!(roi["annotation"]["roi_stats"]["pixel_count"].as_u64().unwrap() > 20);
        assert!(roi["annotation"]["roi_stats"]["area_mm2"].as_f64().unwrap() > 30.0);

        // Render viewport PNG & 4-window montage PNG
        let vp_png = ws.render_viewport_png(0, 512, 512, true).unwrap();
        assert!(vp_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let (mon_png, mw, mh, _) = ws.render_ai_capture_png("windows", Some(0), None, 256).unwrap();
        assert!(mon_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(mw > 500 && mh > 500);

        // Anonymize export and verify PHI stripped
        let anon_dir = tmp.path().join("anon_out");
        let exp = ws
            .apply_action(json!({
                "action": "anonymize_export",
                "series_id": "S01",
                "output_dir": anon_dir.to_string_lossy(),
                "patient_alias": "CASE-007"
            }))
            .unwrap();
        assert_eq!(exp["count"].as_u64().unwrap(), 24);
        let first_anon = anon_dir.join("CASE-007_S01_0001.dcm");
        let tags = dicom_io::inspect_tags(&first_anon, Some("Patient"), false).unwrap();
        assert!(tags.iter().any(|t| t.keyword == "PatientName" && t.value == "CASE-007"));
        assert!(!tags.iter().any(|t| t.value.contains("CHEST_PHANTOM")));
    }

    #[test]
    fn clean_path_strips_windows_verbatim_prefix() {
        let p = Path::new(r"\\?\C:\Medical\CT\slice01.dcm");
        assert_eq!(clean_path_display(p), "C:/Medical/CT/slice01.dcm");
        let unc = Path::new(r"\\?\UNC\pacs\share\study");
        assert_eq!(clean_path_display(unc), "//pacs/share/study");
    }

    #[test]
    fn quad_mpr_slab_and_3d_volume_rendering_work() {
        let tmp = tempdir().unwrap();
        let ws = MedicalWorkspace::new();
        ws.load_demo_phantom(tmp.path()).unwrap();

        let quad = ws
            .apply_action(json!({ "action": "set_mpr", "quad_mpr_3d": true }))
            .unwrap();
        assert_eq!(quad["layout"], "grid2x2");
        assert_eq!(quad["viewports"][0]["view_mode"], "axial");
        assert_eq!(quad["viewports"][1]["view_mode"], "coronal");
        assert_eq!(quad["viewports"][2]["view_mode"], "sagittal");
        assert_eq!(quad["viewports"][3]["view_mode"], "volume3d");

        // Enable 12mm MIP slab on Coronal
        ws.apply_action(json!({
            "action": "set_slab",
            "viewport": 1,
            "slab_mode": "mip",
            "slab_thickness_mm": 12.0
        }))
        .unwrap();

        // Render Coronal MIP, Sagittal, 3D Bone, and 3D Airways + Clip
        let cor_png = ws.render_viewport_png(1, 256, 256, false).unwrap();
        let sag_png = ws.render_viewport_png(2, 256, 256, false).unwrap();
        let bone_png = ws.render_viewport_png(3, 256, 256, false).unwrap();
        assert!(cor_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(sag_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(bone_png.starts_with(b"\x89PNG\r\n\x1a\n"));

        ws.apply_action(json!({
            "action": "set_3d",
            "viewport": 3,
            "preset": "airways",
            "yaw_deg": 40.0,
            "pitch_deg": -15.0,
            "clip": 0.25
        }))
        .unwrap();
        let air_png = ws.render_viewport_png(3, 256, 256, false).unwrap();
        assert!(air_png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_ne!(bone_png, air_png, "Airways + rotated clip must differ from Bone 3D render");

        // Full 4-up AI capture montage
        let (mon, mw, mh, _) = ws.render_ai_capture_png("layout", None, None, 256).unwrap();
        assert!(mon.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(mw > 500 && mh > 500);
    }
}
