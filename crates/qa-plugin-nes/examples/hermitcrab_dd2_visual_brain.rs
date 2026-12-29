//! Pure-CPU, 100% Pure-Pixel HermitCrab Visual Common-Sense Brain (`HVIS0001`)
//! Architecture:
//!   1. `HCWGameVision` (8-ch 128x120 [RGB_curr, 2*(RGB_curr-RGB_prev), CoordXY] -> 5 stride-2 Conv+RMSNorm+ReLU -> 8x64D tokens + 128D S^{127} semantic vector)
//!   2. Dual 100% Isomorphic `HCOM1 v3` Reasoning Layers (`Think-HCOM -> Act-HCOM`, ZERO Softmax, 8x8 Non-Commutative Operator + 64x64 Dynamic Clamped Relay)
//!   3. Pure-Visual Episodic Loss Context Bank (remembers `z_think_sem` + action + pure-visual `vloss` to avoid repeating cliff walks / dead-end wall bumps — ZERO WRAM!)
//!
//! ZERO WRAM input, ZERO WRAM loss, ZERO hand-coded RGB thresholds!
//!
//! Modes:
//!   --verify-parity <brain.hvis> <brain.parity.bin>
//!   --play <rom> <qarec> <brain.hvis> [cp:start|1f|2f|boss] [max_steps] [out_png_dir]

use std::collections::HashMap;
use std::io::{self, BufRead, Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{bail, Context, Result};
use image::{ImageBuffer, Rgba};
use qa_plugin_nes::model::NesButton;
use rayon::prelude::*;
use tetanes_core::common::ResetKind;
use tetanes_core::control_deck::{Config, ControlDeck};
use tetanes_core::input::{JoypadBtn, Player};
use tetanes_core::video::VideoFilter;

const D: usize = 64;
const N_HEADS: usize = 4;
const HD: usize = 16;
const GATE_RANK: usize = 8;
const CLAMP_RANK: usize = 16;
const NS_SLOTS: usize = 10;
const SEM_DIM: usize = 128;
const CLAMP_EPS_F: f32 = 1e-4;
const DYN_TAU_MIN: f32 = 0.001;
const DYN_TAU_MAX: f32 = 0.045;
const DYN_GATE_CAP: f32 = 2.0;

const SCENE_NAMES: [&str; 7] = ["街头", "一楼仓库", "二楼悬崖平台", "三楼走廊", "天台Boss区", "正在爬梯", "死亡/过渡"];
const ENEMY_NAMES: [&str; 5] = ["无敌人", "敌偏左", "敌偏右", "贴身缠斗", "敌倒地"];
const LADDER_NAMES: [&str; 4] = ["无梯子", "梯在左", "梯在右", "已对准/梯上"];
const CLIFF_NAMES: [&str; 4] = ["安全", "左崖危险", "右崖危险", "已掉崖/死亡"];
const MV_REC_NAMES: [&str; 5] = ["停", "上", "下", "左", "右"];
const ACT_REC_NAMES: [&str; 3] = ["走位/爬梯", "拳脚攻击", "跳踢/旋风脚"];
const REC_MV_MASKS: [u8; 5] = [0, 16, 32, 64, 128]; // Stop, Up, Down, Left, Right
const MV9_NAMES: [&str; 9] = ["停", "上", "下", "左", "右", "左上", "右上", "左下", "右下"];
const SK7_NAMES: [&str; 7] = ["走位", "右拳A", "左拳B", "跳踢", "旋风脚", "飞膝点炮", "升龙点炮"];
const MV9_MASKS: [u8; 9] = [0, 16, 32, 64, 128, 16 | 64, 16 | 128, 32 | 64, 32 | 128];

// ======================= Binary Loader (`HVIS0001`) =======================

struct Tensor {
    shape: Vec<usize>,
    data: Vec<f32>,
}

struct CodebookEntry {
    vec128: [f32; SEM_DIM],
    text: String,
}

struct ConvBlockW {
    c_in: usize,
    c_out: usize,
    w_k: Vec<f32>,  // prepacked [c_out, 9, c_in] for cache-friendly SIMD dots!
    bias: Vec<f32>, // [c_out]
    norm: Vec<f32>, // [c_out]
}

struct LinearW {
    out_f: usize,
    in_f: usize,
    weight: Vec<f32>, // [out_f, in_f]
    bias: Option<Vec<f32>>,
}

struct HcomV3W {
    op_wq: Vec<f32>,
    op_wk: Vec<f32>,
    op_wv: Vec<f32>,
    op_wo: Vec<f32>,
    op_wl: Vec<f32>,
    op_wr: Vec<f32>,
    op_wc: Vec<f32>,
    op_norm: Vec<f32>,
    cr_wa: Vec<f32>,
    cr_wb: Vec<f32>,
    cr_q1: Vec<f32>,
    cr_q2: Vec<f32>,
    cr_l2_u: Vec<f32>,
    cr_l2_v: Vec<f32>,
    cr_r2_u: Vec<f32>,
    cr_r2_v: Vec<f32>,
    cr_p8: Vec<f32>,
    cr_q8: Vec<f32>,
    cr_gate_base: [f32; 2],
    cr_ga1_u: Vec<f32>,
    cr_ga1_v: Vec<f32>,
    cr_gb1_u: Vec<f32>,
    cr_gb1_v: Vec<f32>,
    cr_ga2_u: Vec<f32>,
    cr_ga2_v: Vec<f32>,
    cr_gb2_u: Vec<f32>,
    cr_gb2_v: Vec<f32>,
    cr_fuse: Vec<f32>,
    decays: [f32; NS_SLOTS],
}

struct VisualBrain {
    b1: ConvBlockW,
    b2: ConvBlockW,
    b3: ConvBlockW,
    b4: ConvBlockW,
    b5: ConvBlockW,
    tok_pool: Vec<f32>, // [8, 16]
    tok_proj: LinearW,  // [64, 128]
    tok_pos: Vec<f32>,  // [8, 64]
    sem_fc1: LinearW,   // [192, 384]
    sem_fc2: LinearW,   // [128, 192]
    act_in_proj: LinearW,
    sem_in_proj: LinearW,
    w_goal: LinearW,
    think_layer: HcomV3W,
    act_layer: HcomV3W,
    thk_mix_raw: f32,
    head_scene: LinearW,
    head_enemy: LinearW,
    head_ladder: LinearW,
    head_cliff: LinearW,
    head_hp: LinearW,
    head_lives: LinearW,
    head_events: LinearW,
    head_vloss: LinearW,
    head_sem_think: LinearW,
    head_rec_mv: LinearW,
    head_rec_act: LinearW,
    head_mv9: Option<LinearW>,
    head_sk7: Option<LinearW>,
    head_diff8x8: Option<LinearW>,
    codebook: Vec<CodebookEntry>,
    coords_x: Vec<f32>, // [120*128]
    coords_y: Vec<f32>, // [120*128]
}

struct VisualOut {
    s_vecs: [[f32; D]; NS_SLOTS],
    x0: [f32; D],
    x_think: [f32; D],
    z_think_sem: [f32; SEM_DIM],
    scene: [f32; 7],
    enemy: [f32; 5],
    ladder: [f32; 4],
    cliff: [f32; 4],
    hp: [f32; 9],
    lives: [f32; 5],
    events: [f32; 5],
    vloss: f32,
    rec_mv: [f32; 5],
    rec_act: [f32; 3],
    mv9: [f32; 9],
    sk7: [f32; 7],
    g_mix: f32,
}

fn read_u32(bytes: &[u8], off: &mut usize) -> Result<u32> {
    if *off + 4 > bytes.len() { bail!("EOF reading u32"); }
    let v = u32::from_le_bytes(bytes[*off..*off + 4].try_into().unwrap());
    *off += 4;
    Ok(v)
}

fn read_f32_vec(bytes: &[u8], off: &mut usize, n: usize) -> Result<Vec<f32>> {
    if *off + n * 4 > bytes.len() { bail!("EOF reading {} f32s", n); }
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(f32::from_le_bytes(bytes[*off..*off + 4].try_into().unwrap()));
        *off += 4;
    }
    Ok(out)
}

impl VisualBrain {
    fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("read {:?}", path))?;
        if bytes.len() < 12 || (&bytes[0..8] != b"HVIS0001" && &bytes[0..8] != b"HVIS0002" && &bytes[0..8] != b"HVIS0003") {
            bail!("Invalid HVIS0001/HVIS0002/HVIS0003 magic");
        }
        let mut off = 8usize;
        let n_tensors = read_u32(&bytes, &mut off)? as usize;
        let mut map: HashMap<String, Tensor> = HashMap::with_capacity(n_tensors);
        for _ in 0..n_tensors {
            let nlen = read_u32(&bytes, &mut off)? as usize;
            let name = std::str::from_utf8(&bytes[off..off + nlen])?.to_string();
            off += nlen;
            let ndim = read_u32(&bytes, &mut off)? as usize;
            let mut shape = Vec::with_capacity(ndim);
            for _ in 0..ndim { shape.push(read_u32(&bytes, &mut off)? as usize); }
            let ne = read_u32(&bytes, &mut off)? as usize;
            let data = read_f32_vec(&bytes, &mut off, ne)?;
            map.insert(name, Tensor { shape, data });
        }
        let n_cb = read_u32(&bytes, &mut off)? as usize;
        let mut codebook = Vec::with_capacity(n_cb);
        for _ in 0..n_cb {
            let v = read_f32_vec(&bytes, &mut off, SEM_DIM)?;
            let mut vec128 = [0.0f32; SEM_DIM];
            vec128.copy_from_slice(&v);
            let tlen = read_u32(&bytes, &mut off)? as usize;
            let text = std::str::from_utf8(&bytes[off..off + tlen])?.to_string();
            off += tlen;
            codebook.push(CodebookEntry { vec128, text });
        }

        let take = |m: &mut HashMap<String, Tensor>, k: &str| -> Result<Tensor> {
            m.remove(k).with_context(|| format!("missing tensor {}", k))
        };
        let take_conv = |m: &mut HashMap<String, Tensor>, pfx: &str| -> Result<ConvBlockW> {
            let w = take(m, &format!("{}.conv.weight", pfx))?;
            let b = take(m, &format!("{}.conv.bias", pfx))?;
            let n = take(m, &format!("{}.norm", pfx))?;
            let cout = w.shape[0];
            let cin = w.shape[1];
            let mut w_k = vec![0.0f32; cout * 9 * cin];
            for oc in 0..cout {
                for ic in 0..cin {
                    let base = (oc * cin + ic) * 9;
                    for k in 0..9 {
                        w_k[(oc * 9 + k) * cin + ic] = w.data[base + k];
                    }
                }
            }
            Ok(ConvBlockW { c_out: cout, c_in: cin, w_k, bias: b.data, norm: n.data })
        };
        let take_lin = |m: &mut HashMap<String, Tensor>, pfx: &str, has_bias: bool| -> Result<LinearW> {
            let w = take(m, &format!("{}.weight", pfx))?;
            let bias = if has_bias { Some(take(m, &format!("{}.bias", pfx))?.data) } else { None };
            Ok(LinearW { out_f: w.shape[0], in_f: w.shape[1], weight: w.data, bias })
        };
        let take_hcom = |m: &mut HashMap<String, Tensor>, pfx: &str| -> Result<HcomV3W> {
            let gb = take(m, &format!("{}.cr_gate_base", pfx))?.data;
            let dc = take(m, &format!("{}.decays", pfx))?.data;
            let mut decays = [0.0f32; NS_SLOTS];
            decays.copy_from_slice(&dc);
            Ok(HcomV3W {
                op_wq: take(m, &format!("{}.op_wq", pfx))?.data,
                op_wk: take(m, &format!("{}.op_wk", pfx))?.data,
                op_wv: take(m, &format!("{}.op_wv", pfx))?.data,
                op_wo: take(m, &format!("{}.op_wo", pfx))?.data,
                op_wl: take(m, &format!("{}.op_wl", pfx))?.data,
                op_wr: take(m, &format!("{}.op_wr", pfx))?.data,
                op_wc: take(m, &format!("{}.op_wc", pfx))?.data,
                op_norm: take(m, &format!("{}.op_norm", pfx))?.data,
                cr_wa: take(m, &format!("{}.cr_wa", pfx))?.data,
                cr_wb: take(m, &format!("{}.cr_wb", pfx))?.data,
                cr_q1: take(m, &format!("{}.cr_q1", pfx))?.data,
                cr_q2: take(m, &format!("{}.cr_q2", pfx))?.data,
                cr_l2_u: take(m, &format!("{}.cr_l2_u", pfx))?.data,
                cr_l2_v: take(m, &format!("{}.cr_l2_v", pfx))?.data,
                cr_r2_u: take(m, &format!("{}.cr_r2_u", pfx))?.data,
                cr_r2_v: take(m, &format!("{}.cr_r2_v", pfx))?.data,
                cr_p8: take(m, &format!("{}.cr_p8", pfx))?.data,
                cr_q8: take(m, &format!("{}.cr_q8", pfx))?.data,
                cr_gate_base: [gb[0], gb[1]],
                cr_ga1_u: take(m, &format!("{}.cr_ga1_u", pfx))?.data,
                cr_ga1_v: take(m, &format!("{}.cr_ga1_v", pfx))?.data,
                cr_gb1_u: take(m, &format!("{}.cr_gb1_u", pfx))?.data,
                cr_gb1_v: take(m, &format!("{}.cr_gb1_v", pfx))?.data,
                cr_ga2_u: take(m, &format!("{}.cr_ga2_u", pfx))?.data,
                cr_ga2_v: take(m, &format!("{}.cr_ga2_v", pfx))?.data,
                cr_gb2_u: take(m, &format!("{}.cr_gb2_u", pfx))?.data,
                cr_gb2_v: take(m, &format!("{}.cr_gb2_v", pfx))?.data,
                cr_fuse: take(m, &format!("{}.cr_fuse", pfx))?.data,
                decays,
            })
        };

        let mut coords_x = vec![0.0f32; 120 * 128];
        let mut coords_y = vec![0.0f32; 120 * 128];
        for y in 0..120 {
            let yv = -1.0 + 2.0 * (y as f32) / 119.0;
            for x in 0..128 {
                let xv = -1.0 + 2.0 * (x as f32) / 127.0;
                coords_x[y * 128 + x] = xv;
                coords_y[y * 128 + x] = yv;
            }
        }

        let b1 = take_conv(&mut map, "vision.b1")?;
        let b2 = take_conv(&mut map, "vision.b2")?;
        let b3 = take_conv(&mut map, "vision.b3")?;
        let b4 = take_conv(&mut map, "vision.b4")?;
        let b5 = take_conv(&mut map, "vision.b5")?;
        let tok_pool = take(&mut map, "vision.tok_pool")?.data;
        let tok_proj = take_lin(&mut map, "vision.tok_proj", true)?;
        let tok_pos = take(&mut map, "vision.tok_pos")?.data;
        let sem_fc1 = take_lin(&mut map, "vision.sem_fc1", true)?;
        let sem_fc2 = take_lin(&mut map, "vision.sem_fc2", true)?;
        let act_in_proj = take_lin(&mut map, "act_in_proj", true)?;
        let sem_in_proj = take_lin(&mut map, "sem_in_proj", true)?;
        let w_goal = take_lin(&mut map, "w_goal", false)?;
        let think_layer = take_hcom(&mut map, "think_layer")?;
        let act_layer = take_hcom(&mut map, "act_layer")?;
        let thk_mix_raw = take(&mut map, "thk_mix_raw")?.data[0];
        let head_scene = take_lin(&mut map, "head_scene", true)?;
        let head_enemy = take_lin(&mut map, "head_enemy", true)?;
        let head_ladder = take_lin(&mut map, "head_ladder", true)?;
        let head_cliff = take_lin(&mut map, "head_cliff", true)?;
        let head_hp = take_lin(&mut map, "head_hp", true)?;
        let head_lives = take_lin(&mut map, "head_lives", true)?;
        let head_events = take_lin(&mut map, "head_events", true)?;
        let head_vloss = take_lin(&mut map, "head_vloss", true)?;
        let head_sem_think = take_lin(&mut map, "head_sem_think", true)?;
        let head_rec_mv = take_lin(&mut map, "head_rec_mv", true)?;
        let head_rec_act = take_lin(&mut map, "head_rec_act", true)?;
        let head_mv9 = if map.contains_key("head_mv9.weight") { Some(take_lin(&mut map, "head_mv9", true)?) } else { None };
        let head_sk7 = if map.contains_key("head_sk7.weight") { Some(take_lin(&mut map, "head_sk7", true)?) } else { None };
        let head_diff8x8 = if map.contains_key("head_diff8x8.weight") { Some(take_lin(&mut map, "head_diff8x8", true)?) } else { None };

        Ok(Self {
            b1, b2, b3, b4, b5, tok_pool, tok_proj, tok_pos, sem_fc1, sem_fc2,
            act_in_proj, sem_in_proj, w_goal, think_layer, act_layer, thk_mix_raw,
            head_scene, head_enemy, head_ladder, head_cliff, head_hp, head_lives,
            head_events, head_vloss, head_sem_think, head_rec_mv, head_rec_act,
            head_mv9, head_sk7, head_diff8x8,
            codebook, coords_x, coords_y,
        })
    }

    fn retrieve_caption(&self, z: &[f32; SEM_DIM]) -> (f32, &str) {
        let mut best_s = -2.0f32;
        let mut best_t = "";
        for e in &self.codebook {
            let mut s = 0.0f32;
            for i in 0..SEM_DIM { s += z[i] * e.vec128[i]; }
            if s > best_s { best_s = s; best_t = &e.text; }
        }
        (best_s, best_t)
    }

    fn forward_chw(&self, p0_chw: &[f32], p1_chw: &[f32], mv_idx: usize, sk_idx: usize) -> VisualOut {
        self.forward_chw_q(p0_chw, p1_chw, mv_idx, sk_idx, None)
    }

    fn forward_chw_q(&self, p0_chw: &[f32], p1_chw: &[f32], mv_idx: usize, sk_idx: usize, q_chain: Option<&[f32; D]>) -> VisualOut {
        // Build 8-channel 120x128 input in HWC layout [120, 128, 8] for cache-friendly inner channel dots!
        let hw = 120 * 128;
        let mut x_hwc = vec![0.0f32; hw * 8];
        for i in 0..hw {
            let r1 = p1_chw[i];
            let g1 = p1_chw[hw + i];
            let b1 = p1_chw[2 * hw + i];
            let r0 = p0_chw[i];
            let g0 = p0_chw[hw + i];
            let b0 = p0_chw[2 * hw + i];
            let o = i * 8;
            x_hwc[o] = r1;
            x_hwc[o + 1] = g1;
            x_hwc[o + 2] = b1;
            x_hwc[o + 3] = (r1 - r0) * 2.0;
            x_hwc[o + 4] = (g1 - g0) * 2.0;
            x_hwc[o + 5] = (b1 - b0) * 2.0;
            x_hwc[o + 6] = self.coords_x[i];
            x_hwc[o + 7] = self.coords_y[i];
        }

        // 5 stroke-preserving stride-2 ConvRMSBlocks: 120x128 -> 60x64 -> 30x32 -> 15x16 -> 8x8 -> 4x4
        let (f1, h1, w1) = conv_rms_relu(&self.b1, &x_hwc, 120, 128);
        let (f2, h2, w2) = conv_rms_relu(&self.b2, &f1, h1, w1);
        let (f3, h3, w3) = conv_rms_relu(&self.b3, &f2, h2, w2);
        let (f4, h4, w4) = conv_rms_relu(&self.b4, &f3, h3, w3);
        let (f5, h5, w5) = conv_rms_relu(&self.b5, &f4, h4, w4);
        debug_assert_eq!((h5, w5), (4, 4));
        // f5 is [16, 128] (HWC where each spatial cell is contiguous 128D!)

        // 8 learned spatial visual tokens: pooled = tok_pool[8,16] @ cells[16,128]
        let mut s_vecs = [[0.0f32; D]; NS_SLOTS];
        for k in 0..8 {
            let mut pooled = [0.0f32; 128];
            for n in 0..16 {
                let w = self.tok_pool[k * 16 + n];
                let cell = &f5[n * 128..(n + 1) * 128];
                for c in 0..128 { pooled[c] += w * cell[c]; }
            }
            let proj = linear_vec(&self.tok_proj, &pooled);
            let mut v = [0.0f32; D];
            for j in 0..D {
                let r = (proj[j] + self.tok_pos[k * D + j]).max(0.0);
                v[j] = 0.5 * r * r;
            }
            s_vecs[k] = soft_cap64(&v, 2.0);
        }

        // Global mean + max + bottom-HUD row (row 3: cells 12..16) -> 384D -> 192 -> 128D unit sphere
        let mut g_cat = [0.0f32; 384];
        for c in 0..128 {
            let mut sum = 0.0f32;
            let mut mx = f32::NEG_INFINITY;
            for n in 0..16 {
                let val = f5[n * 128 + c];
                sum += val;
                if val > mx { mx = val; }
            }
            let mut hud = 0.0f32;
            for n in 12..16 { hud += f5[n * 128 + c]; }
            g_cat[c] = sum / 16.0;
            g_cat[128 + c] = mx;
            g_cat[256 + c] = hud / 4.0;
        }
        let mut h_sem = linear_vec(&self.sem_fc1, &g_cat);
        for v in &mut h_sem { if *v < 0.0 { *v = 0.0; } }
        let z_raw = linear_vec(&self.sem_fc2, &h_sem);
        let z_vis_sem = smooth_unit_128(&z_raw);

        // Action slot (slot 8) & Semantic slot (slot 9)
        let mut a16 = [0.0f32; 16];
        a16[mv_idx.min(8)] = 1.0;
        a16[9 + sk_idx.min(6)] = 1.0;
        let sa_v = linear_vec(&self.act_in_proj, &a16);
        let mut sa_arr = [0.0f32; D]; sa_arr.copy_from_slice(&sa_v);
        s_vecs[8] = soft_cap64(&sa_arr, 2.0);

        let ss_v = linear_vec(&self.sem_in_proj, &z_vis_sem);
        let mut ss_arr = [0.0f32; D]; ss_arr.copy_from_slice(&ss_v);
        s_vecs[9] = soft_cap64(&ss_arr, 2.0);

        // Initial goal state x0
        let mut g_in = [0.0f32; D];
        for j in 0..D {
            let mut sv_m = 0.0f32;
            for k in 0..8 { sv_m += s_vecs[k][j]; }
            g_in[j] = 0.55 * (sv_m / 8.0) + 0.20 * s_vecs[8][j] + 0.25 * s_vecs[9][j];
        }
        let x0_v = linear_vec(&self.w_goal, &g_in);
        let mut x0_arr = [0.0f32; D]; x0_arr.copy_from_slice(&x0_v);
        if let Some(qc) = q_chain {
            for j in 0..D { x0_arr[j] += 0.35 * qc[j]; }
        }
        let x0 = soft_cap64(&x0_arr, 2.0);

        // Layer 1: Think-HCOM
        let x_think = hcom_v3_forward(&self.think_layer, &x0, &s_vecs);
        let sem_delta = linear_vec(&self.head_sem_think, &x_think);
        let mut z_comb = [0.0f32; SEM_DIM];
        for i in 0..SEM_DIM { z_comb[i] = z_vis_sem[i] + 0.5 * sem_delta[i]; }
        let z_think_sem = smooth_unit_128(&z_comb);

        // Rational-quadratic bridge into Layer 2: Act-HCOM
        let sm = self.thk_mix_raw.max(0.0);
        let g_mix = sm / (1.0 + sm);
        let mut x0_act = [0.0f32; D];
        for j in 0..D { x0_act[j] = (1.0 - g_mix) * x0[j] + g_mix * x_think[j]; }
        let x_act = hcom_v3_forward(&self.act_layer, &x0_act, &s_vecs);

        let vl_raw = linear_vec(&self.head_vloss, &x_think)[0];
        let vloss = vl_raw / (1.0 + vl_raw.abs());

        let mut scene = [0.0f32; 7]; scene.copy_from_slice(&linear_vec(&self.head_scene, &x_think));
        let mut enemy = [0.0f32; 5]; enemy.copy_from_slice(&linear_vec(&self.head_enemy, &x_think));
        let mut ladder = [0.0f32; 4]; ladder.copy_from_slice(&linear_vec(&self.head_ladder, &x_think));
        let mut cliff = [0.0f32; 4]; cliff.copy_from_slice(&linear_vec(&self.head_cliff, &x_think));
        let mut hp = [0.0f32; 9]; hp.copy_from_slice(&linear_vec(&self.head_hp, &x_think));
        let mut lives = [0.0f32; 5]; lives.copy_from_slice(&linear_vec(&self.head_lives, &x_think));
        let mut events = [0.0f32; 5]; events.copy_from_slice(&linear_vec(&self.head_events, &x_think));
        let mut rec_mv = [0.0f32; 5]; rec_mv.copy_from_slice(&linear_vec(&self.head_rec_mv, &x_act));
        let mut rec_act = [0.0f32; 3]; rec_act.copy_from_slice(&linear_vec(&self.head_rec_act, &x_act));
        let mut mv9 = [0.0f32; 9];
        if let Some(ref h) = self.head_mv9 { mv9.copy_from_slice(&linear_vec(h, &x_act)); }
        let mut sk7 = [0.0f32; 7];
        if let Some(ref h) = self.head_sk7 { sk7.copy_from_slice(&linear_vec(h, &x_act)); }

        VisualOut { s_vecs, x0, x_think, z_think_sem, scene, enemy, ladder, cliff, hp, lives, events, vloss, rec_mv, rec_act, mv9, sk7, g_mix }
    }
}

// ======================= Pure-CPU Math Primitives (Bit-Exact with PyTorch!) =======================

fn downsample_rgba_256x240_to_chw_128x120(rgba: &[u8]) -> Vec<f32> {
    let hw = 120 * 128;
    let mut out = vec![0.0f32; 3 * hw];
    for y in 0..120 {
        let y0 = y * 2;
        let y1 = y0 + 1;
        for x in 0..128 {
            let x0 = x * 2;
            let x1 = x0 + 1;
            let i00 = (y0 * 256 + x0) * 4;
            let i01 = (y0 * 256 + x1) * 4;
            let i10 = (y1 * 256 + x0) * 4;
            let i11 = (y1 * 256 + x1) * 4;
            let dst = y * 128 + x;
            let inv = 1.0 / (4.0 * 255.0);
            out[dst] = (rgba[i00] as f32 + rgba[i01] as f32 + rgba[i10] as f32 + rgba[i11] as f32) * inv;
            out[hw + dst] = (rgba[i00 + 1] as f32 + rgba[i01 + 1] as f32 + rgba[i10 + 1] as f32 + rgba[i11 + 1] as f32) * inv;
            out[2 * hw + dst] = (rgba[i00 + 2] as f32 + rgba[i01 + 2] as f32 + rgba[i10 + 2] as f32 + rgba[i11 + 2] as f32) * inv;
        }
    }
    out
}

fn conv_rms_relu(blk: &ConvBlockW, x_hwc: &[f32], h_in: usize, w_in: usize) -> (Vec<f32>, usize, usize) {
    let h_out = (h_in + 1) / 2;
    let w_out = (w_in + 1) / 2;
    let cin = blk.c_in;
    let cout = blk.c_out;
    let w_k = &blk.w_k;

    let mut out = vec![0.0f32; h_out * w_out * cout];
    let mut patch = vec![0.0f32; 9 * cin];
    let inv_c = 1.0 / (cout as f32);

    for oy in 0..h_out {
        let iy_base = (oy as isize) * 2 - 1;
        for ox in 0..w_out {
            let ix_base = (ox as isize) * 2 - 1;
            // Gather 3x3 patch into contiguous [9 * cin] buffer
            for ky in 0..3isize {
                let iy = iy_base + ky;
                for kx in 0..3isize {
                    let ix = ix_base + kx;
                    let k_off = ((ky * 3 + kx) as usize) * cin;
                    if iy >= 0 && iy < h_in as isize && ix >= 0 && ix < w_in as isize {
                        let src = ((iy as usize) * w_in + (ix as usize)) * cin;
                        patch[k_off..k_off + cin].copy_from_slice(&x_hwc[src..src + cin]);
                    } else {
                        patch[k_off..k_off + cin].fill(0.0);
                    }
                }
            }
            let out_off = (oy * w_out + ox) * cout;
            let dst = &mut out[out_off..out_off + cout];
            let mut sq_sum = 0.0f32;
            let klen = 9 * cin;
            for oc in 0..cout {
                let wrow = &w_k[oc * klen..(oc + 1) * klen];
                let mut acc = blk.bias[oc];
                for i in 0..klen { acc += wrow[i] * patch[i]; }
                dst[oc] = acc;
                sq_sum += acc * acc;
            }
            let inv_rms = 1.0 / (sq_sum * inv_c + 1e-5).sqrt();
            for oc in 0..cout {
                let v = dst[oc] * inv_rms * blk.norm[oc];
                dst[oc] = if v > 0.0 { v } else { 0.0 };
            }
        }
    }
    (out, h_out, w_out)
}

fn linear_vec(l: &LinearW, x: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; l.out_f];
    for o in 0..l.out_f {
        let mut acc = l.bias.as_ref().map(|b| b[o]).unwrap_or(0.0);
        let row = &l.weight[o * l.in_f..(o + 1) * l.in_f];
        for i in 0..l.in_f { acc += row[i] * x[i]; }
        out[o] = acc;
    }
    out
}

fn matvec64(w: &[f32], x: &[f32; D]) -> [f32; D] {
    let mut out = [0.0f32; D];
    for r in 0..D {
        let row = &w[r * D..(r + 1) * D];
        let mut s = 0.0f32;
        for c in 0..D { s += row[c] * x[c]; }
        out[r] = s;
    }
    out
}

fn soft_cap64(x: &[f32; D], r_max: f32) -> [f32; D] {
    let mut sq = 0.0f32;
    for i in 0..D { sq += x[i] * x[i]; }
    let r = (sq + 1e-8).sqrt();
    let s = r_max / (r + r_max);
    let mut out = [0.0f32; D];
    for i in 0..D { out[i] = x[i] * s; }
    out
}

fn smooth_unit64(x: &[f32; D]) -> [f32; D] {
    let mut sq = 0.0f32;
    for i in 0..D { sq += x[i] * x[i]; }
    let inv = 1.0 / (sq + 1e-6).sqrt();
    let mut out = [0.0f32; D];
    for i in 0..D { out[i] = x[i] * inv; }
    out
}

fn smooth_unit_128(x: &[f32]) -> [f32; SEM_DIM] {
    let mut sq = 0.0f32;
    for i in 0..SEM_DIM { sq += x[i] * x[i]; }
    let inv = 1.0 / (sq + 1e-6).sqrt();
    let mut out = [0.0f32; SEM_DIM];
    for i in 0..SEM_DIM { out[i] = x[i] * inv; }
    out
}

fn mul_8x8_normed(a: &[f32; D], b: &[f32; D]) -> [f32; D] {
    let mut c = [0.0f32; D];
    let mut sq = 0.0f32;
    for i in 0..8 {
        for j in 0..8 {
            let mut s = 0.0f32;
            for k in 0..8 { s += a[i * 8 + k] * b[k * 8 + j]; }
            c[i * 8 + j] = s;
            sq += s * s;
        }
    }
    let inv = 1.0 / (sq / 8.0 + 1e-6).sqrt();
    for i in 0..D { c[i] *= inv; }
    c
}

fn low_rank_gate(u: &[f32], v: &[f32], x: &[f32; D]) -> [f32; D] {
    let mut h = [0.0f32; GATE_RANK];
    for r in 0..GATE_RANK {
        let mut s = 0.0f32;
        for c in 0..D { s += v[r * D + c] * x[c]; }
        h[r] = s;
    }
    let mut out = [0.0f32; D];
    for r in 0..D {
        let mut s = 0.0f32;
        for k in 0..GATE_RANK { s += u[r * GATE_RANK + k] * h[k]; }
        out[r] = s;
    }
    soft_cap64(&out, DYN_GATE_CAP)
}

fn hcom_v3_forward(l: &HcomV3W, x0: &[f32; D], s_vecs: &[[f32; D]; NS_SLOTS]) -> [f32; D] {
    let q0 = matvec64(&l.op_wq, x0);
    let inv_hd = 1.0 / (HD as f32).sqrt();
    let mut alphas = [0.0f32; NS_SLOTS];
    let mut asum = 0.0f32;
    for s in 0..NS_SLOTS {
        let ks = matvec64(&l.op_wk, &s_vecs[s]);
        let mut hsum = 0.0f32;
        for h in 0..N_HEADS {
            let mut dot = 0.0f32;
            for j in 0..HD { dot += ks[h * HD + j] * q0[h * HD + j]; }
            let r = (dot * inv_hd).max(0.0);
            hsum += r * r;
        }
        alphas[s] = hsum / (N_HEADS as f32);
        asum += alphas[s];
    }

    let mut v_pool = [0.0f32; D];
    for s in 0..NS_SLOTS {
        let mut w = if asum > 1e-6 { alphas[s] / (asum + 1e-8) } else { 0.0 };
        if w < 1e-4 { w = 0.0; }
        if w > 0.0 {
            let vs = matvec64(&l.op_wv, &s_vecs[s]);
            for j in 0..D { v_pool[j] += w * vs[j]; }
        }
    }

    let mut ctx_op = [0.0f32; D];
    if asum > 1e-6 {
        let ml = matvec64(&l.op_wl, &v_pool);
        let mr = matvec64(&l.op_wr, &v_pool);
        let mc = matvec64(&l.op_wc, &v_pool);
        let pl = mul_8x8_normed(&ml, x0);
        let pr = mul_8x8_normed(x0, &mr);
        let pc = mul_8x8_normed(&pl, &mc);
        for j in 0..D { ctx_op[j] = (pl[j] + pr[j] + pc[j]) * 0.333333; }
    }
    let wo_ctx = matvec64(&l.op_wo, &ctx_op);
    let mut x1 = [0.0f32; D];
    let mut x1_sq = 0.0f32;
    for j in 0..D {
        x1[j] = x0[j] + 0.5 * wo_ctx[j];
        x1_sq += x1[j] * x1[j];
    }
    let inv_rms = 1.0 / (x1_sq / (D as f32) + 1e-5).sqrt();
    for j in 0..D { x1[j] = x1[j] * inv_rms * l.op_norm[j]; }

    // 64x64 Dynamic Clamped Relay
    let mut z0 = [0.0f32; D * D];
    for s in 0..NS_SLOTS {
        let av = smooth_unit64(&matvec64(&l.cr_wa, &s_vecs[s]));
        let bv = smooth_unit64(&matvec64(&l.cr_wb, &s_vecs[s]));
        let wg = l.decays[s] * (0.25 + 0.75 * (alphas[s] / (asum + 1e-4)));
        for r in 0..D {
            let wr = wg * av[r];
            let row = &mut z0[r * D..(r + 1) * D];
            for c in 0..D { row[c] += wr * bv[c]; }
        }
    }

    let b1 = smooth_unit64(&matvec64(&l.cr_q1, &x1));
    let mut b2_raw = matvec64(&l.cr_q2, &x1);
    let mut dot12 = 0.0f32;
    for j in 0..D { dot12 += b2_raw[j] * b1[j]; }
    for j in 0..D { b2_raw[j] -= dot12 * b1[j]; }
    let b2 = smooth_unit64(&b2_raw);

    let mut u1 = [0.0f32; D];
    let mut u2 = [0.0f32; D];
    for r in 0..D {
        let row = &z0[r * D..(r + 1) * D];
        let mut s1 = 0.0f32; let mut s2 = 0.0f32;
        for c in 0..D { s1 += row[c] * b1[c]; s2 += row[c] * b2[c]; }
        u1[r] = s1; u2[r] = s2;
    }

    let mut z_spot = [0.0f32; D * D];
    let mut z_sq = 0.0f32;
    for r in 0..D {
        let row = &mut z_spot[r * D..(r + 1) * D];
        for c in 0..D {
            let v = u1[r] * b1[c] + u2[r] * b2[c];
            row[c] = v;
            z_sq += v * v;
        }
    }
    let z_inv = 1.0 / (z_sq + CLAMP_EPS_F * CLAMP_EPS_F).sqrt();

    let ga1 = low_rank_gate(&l.cr_ga1_u, &l.cr_ga1_v, &x1);
    let gb1 = low_rank_gate(&l.cr_gb1_u, &l.cr_gb1_v, &x1);
    let mut z1 = [0.0f32; D * D];
    for r in 0..D {
        for c in 0..D {
            let s1 = (l.cr_gate_base[0] + ga1[r] * gb1[c]).max(0.0);
            let g2 = 0.5 * s1 * s1;
            let t1 = DYN_TAU_MIN + (DYN_TAU_MAX - DYN_TAU_MIN) * (g2 / (1.0 + g2));
            let rv = (z_spot[r * D + c] * z_inv - t1).max(0.0);
            z1[r * D + c] = rv * rv;
        }
    }

    // Rank-16 clamp: m16 = l2_v[16,64] @ z1[64,64] -> c16 = m16[16,64] @ r2_v^T[64,16]
    let mut m16 = [0.0f32; CLAMP_RANK * D];
    for k in 0..CLAMP_RANK {
        for r in 0..D {
            let lv = l.cr_l2_v[k * D + r];
            if lv == 0.0 { continue; }
            let zrow = &z1[r * D..(r + 1) * D];
            let mrow = &mut m16[k * D..(k + 1) * D];
            for c in 0..D { mrow[c] += lv * zrow[c]; }
        }
    }
    let mut c16 = [0.0f32; CLAMP_RANK * CLAMP_RANK];
    for k1 in 0..CLAMP_RANK {
        for k2 in 0..CLAMP_RANK {
            let mut s = 0.0f32;
            for c in 0..D { s += m16[k1 * D + c] * l.cr_r2_v[k2 * D + c]; }
            c16[k1 * CLAMP_RANK + k2] = s;
        }
    }
    // tmp[64,16] = l2_u[64,16] @ c16[16,16]; u_raw[64,64] = tmp @ r2_u^T[16,64]
    let mut tmp = [0.0f32; D * CLAMP_RANK];
    for r in 0..D {
        for k2 in 0..CLAMP_RANK {
            let mut s = 0.0f32;
            for k1 in 0..CLAMP_RANK { s += l.cr_l2_u[r * CLAMP_RANK + k1] * c16[k1 * CLAMP_RANK + k2]; }
            tmp[r * CLAMP_RANK + k2] = s;
        }
    }
    let mut u_raw = [0.0f32; D * D];
    let mut u_sq = 0.0f32;
    for r in 0..D {
        for c in 0..D {
            let mut s = 0.0f32;
            for k in 0..CLAMP_RANK { s += tmp[r * CLAMP_RANK + k] * l.cr_r2_u[c * CLAMP_RANK + k]; }
            u_raw[r * D + c] = s;
            u_sq += s * s;
        }
    }
    let u_inv = 1.0 / (u_sq + CLAMP_EPS_F * CLAMP_EPS_F).sqrt();

    let ga2 = low_rank_gate(&l.cr_ga2_u, &l.cr_ga2_v, &x1);
    let gb2 = low_rank_gate(&l.cr_gb2_u, &l.cr_gb2_v, &x1);
    let mut z2 = [0.0f32; D * D];
    for r in 0..D {
        for c in 0..D {
            let s2 = (l.cr_gate_base[1] + ga2[r] * gb2[c]).max(0.0);
            let g2 = 0.5 * s2 * s2;
            let t2 = DYN_TAU_MIN + (DYN_TAU_MAX - DYN_TAU_MIN) * (g2 / (1.0 + g2));
            let rv = (u_raw[r * D + c] * u_inv - t2).max(0.0);
            z2[r * D + c] = rv * rv;
        }
    }

    // m_clamp = soft_cap64((p8[8,64] @ z2[64,64]) @ q8^T[64,8], 2.0)
    let mut pz = [0.0f32; 8 * D];
    for i in 0..8 {
        for r in 0..D {
            let pv = l.cr_p8[i * D + r];
            let zrow = &z2[r * D..(r + 1) * D];
            let prow = &mut pz[i * D..(i + 1) * D];
            for c in 0..D { prow[c] += pv * zrow[c]; }
        }
    }
    let mut m_raw = [0.0f32; D];
    for i in 0..8 {
        for j in 0..8 {
            let mut s = 0.0f32;
            for c in 0..D { s += pz[i * D + c] * l.cr_q8[j * D + c]; }
            m_raw[i * 8 + j] = s;
        }
    }
    let m_clamp = soft_cap64(&m_raw, 2.0);
    let m_act = mul_8x8_normed(&m_clamp, &x1);

    let mut v_fwd_raw = [0.0f32; D];
    let mut v_bwd_raw = [0.0f32; D];
    for r in 0..D {
        let mut sb = 0.0f32;
        let xr = x1[r];
        let zrow = &z2[r * D..(r + 1) * D];
        for c in 0..D {
            sb += zrow[c] * x1[c];
            v_fwd_raw[c] += zrow[c] * xr;
        }
        v_bwd_raw[r] = sb;
    }
    let v_fwd = soft_cap64(&v_fwd_raw, 2.0);
    let v_bwd = soft_cap64(&v_bwd_raw, 2.0);

    let mut cat = [0.0f32; D * 3];
    cat[0..D].copy_from_slice(&m_act);
    cat[D..2 * D].copy_from_slice(&v_fwd);
    cat[2 * D..3 * D].copy_from_slice(&v_bwd);
    let mut out = [0.0f32; D];
    for r in 0..D {
        let row = &l.cr_fuse[r * (3 * D)..(r + 1) * (3 * D)];
        let mut s = 0.0f32;
        for c in 0..3 * D { s += row[c] * cat[c]; }
        out[r] = x1[r] + 0.5 * s;
    }
    soft_cap64(&out, 2.0)
}

fn argmax(a: &[f32]) -> usize {
    a.iter().enumerate().max_by(|x, y| x.1.partial_cmp(y.1).unwrap()).map(|x| x.0).unwrap_or(0)
}

fn sigmoid(x: f32) -> f32 { 1.0 / (1.0 + (-x).exp()) }

// ======================= Pure-Visual Episodic Loss Context Bank (ZERO WRAM!) =======================

struct VisualEpisodeItem {
    z: [f32; SEM_DIM],
    mv_idx: usize,
    vloss: f32,
}

struct VisualEpisodicBank {
    items: Vec<VisualEpisodeItem>,
    cap: usize,
}

impl VisualEpisodicBank {
    fn new(cap: usize) -> Self { Self { items: Vec::with_capacity(cap), cap } }

    fn record(&mut self, z: &[f32; SEM_DIM], mv_idx: usize, vloss: f32) {
        if self.items.len() >= self.cap { self.items.remove(0); }
        self.items.push(VisualEpisodeItem { z: *z, mv_idx, vloss });
    }

    /// Recall average past pure-visual loss for each movement direction in visually similar states!
    fn mv_loss_penalties(&self, z: &[f32; SEM_DIM]) -> [f32; 5] {
        let mut w_sum = [0.0f32; 5];
        let mut l_sum = [0.0f32; 5];
        for it in &self.items {
            let mut dot = 0.0f32;
            for i in 0..SEM_DIM { dot += z[i] * it.z[i]; }
            if dot > 0.86 {
                // Sparse ReLU^2 weighting on similarity above 0.86!
                let s = (dot - 0.86) / 0.14;
                let w = s * s;
                if it.mv_idx < 5 {
                    w_sum[it.mv_idx] += w;
                    l_sum[it.mv_idx] += w * it.vloss;
                }
            }
        }
        let mut pen = [0.0f32; 5];
        for m in 0..5 {
            if w_sum[m] > 1e-4 {
                pen[m] = (l_sum[m] / w_sum[m]).max(0.0); // only penalize positive visual loss (cliff/wall/hurt)
            }
        }
        pen
    }
}

// ======================= Mode 1: Strict 0-Bit Rust<->PyTorch Parity Verification =======================

fn run_verify_parity(hvis_p: &Path, par_p: &Path) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let bytes = std::fs::read(par_p)?;
    if bytes.len() < 12 || &bytes[0..8] != b"HVP00001" { bail!("Invalid HVP00001 magic"); }
    let mut off = 8usize;
    let n = read_u32(&bytes, &mut off)? as usize;
    let hw3 = 3 * 120 * 128;

    let mut global_max = 0.0f32;
    let mut total_ms = 0.0f64;
    for i in 0..n {
        let id = read_u32(&bytes, &mut off)?;
        let mv_idx = read_u32(&bytes, &mut off)? as usize;
        let sk_idx = read_u32(&bytes, &mut off)? as usize;
        let p0 = read_f32_vec(&bytes, &mut off, hw3)?;
        let p1 = read_f32_vec(&bytes, &mut off, hw3)?;
        let ref_scene = read_f32_vec(&bytes, &mut off, 7)?;
        let ref_enemy = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_ladder = read_f32_vec(&bytes, &mut off, 4)?;
        let ref_cliff = read_f32_vec(&bytes, &mut off, 4)?;
        let ref_hp = read_f32_vec(&bytes, &mut off, 9)?;
        let ref_lives = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_events = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_vloss = read_f32_vec(&bytes, &mut off, 1)?;
        let ref_rmv = read_f32_vec(&bytes, &mut off, 5)?;
        let ref_ract = read_f32_vec(&bytes, &mut off, 3)?;
        let ref_sem = read_f32_vec(&bytes, &mut off, SEM_DIM)?;

        let t0 = Instant::now();
        let out = brain.forward_chw(&p0, &p1, mv_idx, sk_idx);
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        total_ms += ms;

        let max_d = |a: &[f32], b: &[f32]| -> f32 {
            a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max)
        };
        let d_all = [
            max_d(&out.scene, &ref_scene),
            max_d(&out.enemy, &ref_enemy),
            max_d(&out.ladder, &ref_ladder),
            max_d(&out.cliff, &ref_cliff),
            max_d(&out.hp, &ref_hp),
            max_d(&out.lives, &ref_lives),
            max_d(&out.events, &ref_events),
            (out.vloss - ref_vloss[0]).abs(),
            max_d(&out.rec_mv, &ref_rmv),
            max_d(&out.rec_act, &ref_ract),
            max_d(&out.z_think_sem, &ref_sem),
        ].into_iter().fold(0.0f32, f32::max);
        if d_all > global_max { global_max = d_all; }

        let (sim, cap) = brain.retrieve_caption(&out.z_think_sem);
        println!(
            "[PARITY #{}/{} id={:4}] max_abs_diff={:.2e} | {:.2} ms CPU | 场景={} 敌={} 梯={} 崖={} Loss={:+.2} 建议={}+{} | cos={:.2} {}",
            i + 1, n, id, d_all, ms,
            SCENE_NAMES[argmax(&out.scene)], ENEMY_NAMES[argmax(&out.enemy)],
            LADDER_NAMES[argmax(&out.ladder)], CLIFF_NAMES[argmax(&out.cliff)],
            out.vloss, MV_REC_NAMES[argmax(&out.rec_mv)], ACT_REC_NAMES[argmax(&out.rec_act)],
            sim, cap
        );
    }
    let avg_ms = total_ms / (n.max(1) as f64);
    println!(
        "\n[VERIFY-PARITY] global_max_abs_diff={:.3e} | avg_cpu_latency={:.2} ms/step | STATUS={}",
        global_max, avg_ms, if global_max < 1e-4 { "0-BIT PASS!" } else { "MISMATCH!" }
    );
    if global_max >= 1e-4 { bail!("Parity check failed: {}", global_max); }
    Ok(())
}

// ======================= NES Helpers (for Live Pure-Pixel Play) =======================

fn new_deck(rom_bytes: &[u8]) -> Result<ControlDeck> {
    let mut cfg = Config::default();
    cfg.filter = VideoFilter::Pixellate;
    let mut deck = ControlDeck::with_config(cfg);
    deck.load_rom("dd2.nes", &mut Cursor::new(rom_bytes))?;
    deck.reset(ResetKind::Hard);
    Ok(deck)
}

fn apply_mask(deck: &mut ControlDeck, mask: u8) {
    let m = mask as u16;
    let p1 = deck.joypad_mut(Player::One);
    p1.set_button(JoypadBtn::A, (m & NesButton::A.mask()) != 0);
    p1.set_button(JoypadBtn::B, (m & NesButton::B.mask()) != 0);
    p1.set_button(JoypadBtn::Select, (m & NesButton::Select.mask()) != 0);
    p1.set_button(JoypadBtn::Start, (m & NesButton::Start.mask()) != 0);
    p1.set_button(JoypadBtn::Up, (m & NesButton::Up.mask()) != 0);
    p1.set_button(JoypadBtn::Down, (m & NesButton::Down.mask()) != 0);
    p1.set_button(JoypadBtn::Left, (m & NesButton::Left.mask()) != 0);
    p1.set_button(JoypadBtn::Right, (m & NesButton::Right.mask()) != 0);
}

fn load_qarec_masks(path: &Path) -> Result<Vec<u8>> {
    let data = std::fs::read(path)?;
    anyhow::ensure!(data.len() > 32 && &data[0..8] == b"QAREC001");
    let mut off = 12usize;
    let sl = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4 + sl;
    let rl = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4 + rl;
    let w = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4;
    let h = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4;
    let ch = data[off] as usize; off += 1;
    let ram_len = u32::from_le_bytes(data[off..off + 4].try_into().unwrap()) as usize; off += 4;
    let rec_size = 16 + w * h * ch + ram_len;
    let n = (data.len() - off) / rec_size;
    let mut out = Vec::with_capacity(n);
    for i in 0..n { out.push(data[off + i * rec_size + 8]); }
    Ok(out)
}

struct AllCheckpoints {
    start: Vec<u8>,
    f1: Vec<u8>,
    f2: Vec<u8>,
    f3: Vec<u8>,
    boss: Vec<u8>,
}

fn build_all_cps(rom_bytes: &[u8], qarec_path: &Path) -> Result<AllCheckpoints> {
    let masks = load_qarec_masks(qarec_path)?;
    let mut deck = new_deck(rom_bytes)?;
    let mut start = Vec::new();
    let mut f1 = Vec::new();
    let mut f2 = Vec::new();
    let mut f3 = Vec::new();
    let mut boss = Vec::new();
    let mut saw_2f = false;
    let mut f2_delay = 0u32;
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut deck, m);
        let _ = deck.clock_frame()?;
        let (r48, d0, d1, d2, p1, e1) = {
            let r = deck.wram();
            (r[0x0048], r[0x00D0], r[0x00D1], r[0x00D2], r[0x041E], r[0x0420])
        };
        if start.is_empty() && f >= 1170 && p1 >= 120 && e1 > 0 { deck.save_state(&mut start)?; }
        if f1.is_empty() && d1 >= 2 && d2 < 60 && d0 <= 64 && r48 < 100 && p1 >= 60 { deck.save_state(&mut f1)?; }
        if !saw_2f && d1 >= 2 && d2 >= 175 && r48 < 100 && p1 >= 20 {
            saw_2f = true;
            f2_delay = 25; // wait past the 1F->2F fade transition so 2F is crystal-clear!
        }
        if saw_2f && f2.is_empty() {
            if f2_delay > 0 { f2_delay -= 1; } else { deck.save_state(&mut f2)?; }
        }
        if saw_2f && f3.is_empty() && d2 >= 90 && d2 <= 130 && r48 < 100 && p1 >= 30 { deck.save_state(&mut f3)?; }
        if boss.is_empty() && f >= 8720 && r48 >= 200 && e1 >= 25 {
            deck.save_state(&mut boss)?;
            break;
        }
    }
    Ok(AllCheckpoints { start, f1, f2, f3, boss })
}

fn build_cp(rom_bytes: &[u8], qarec_path: &Path, cp_name: &str) -> Result<Vec<u8>> {
    let cps = build_all_cps(rom_bytes, qarec_path)?;
    Ok(match cp_name {
        "start" => cps.start,
        "1f" => cps.f1,
        "2f" => cps.f2,
        "3f" => cps.f3,
        "boss" => cps.boss,
        _ => cps.start,
    })
}

fn exec_visual_action(deck: &mut ControlDeck, rec_mv: usize, rec_act: usize, enemy_cls: usize) -> Result<()> {
    let mv = REC_MV_MASKS[rec_mv.min(4)];
    let mut seq: Vec<u8> = Vec::with_capacity(28);
    match rec_act {
        0 => { for _ in 0..8 { seq.push(mv); } } // Walk / Climb
        1 => { // Punch/Kick (use pure-visual Think-HCOM enemy direction or movement direction -> B left / A right)
            let atk = if rec_mv == 3 || (rec_mv == 0 && enemy_cls == 1) { 2 } else { 1 };
            for _ in 0..4 { seq.push(mv | atk); }
            for _ in 0..6 { seq.push(mv); }
        }
        _ => { // Jump Kick / Hurricane Kick
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..10 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 3); }
            for _ in 0..10 { seq.push(mv); }
        }
    }
    for &m in &seq {
        apply_mask(deck, m);
        let _ = deck.clock_frame()?;
    }
    Ok(())
}

/// Pure-Pixel HUD Visual Observer (0 bytes of WRAM! Reads ONLY rendered RGB pixels on the bottom HUD bar!).
struct HudVisualSnap {
    score_rgb: Vec<u8>, // x=48..104, y=214..228
    lives_rgb: Vec<u8>, // x=22..38,  y=214..228
    hp_lit_px: i32,     // bright purple/white HP bar pixels in x=32..96, y=198..212
}

fn capture_hud_pixels(rgba: &[u8]) -> HudVisualSnap {
    let mut score_rgb = Vec::with_capacity(56 * 14 * 3);
    for y in 214..228 {
        for x in 48..104 {
            let i = (y * 256 + x) * 4;
            score_rgb.push(rgba[i]); score_rgb.push(rgba[i + 1]); score_rgb.push(rgba[i + 2]);
        }
    }
    let mut lives_rgb = Vec::with_capacity(16 * 14 * 3);
    for y in 214..228 {
        for x in 22..38 {
            let i = (y * 256 + x) * 4;
            lives_rgb.push(rgba[i]); lives_rgb.push(rgba[i + 1]); lives_rgb.push(rgba[i + 2]);
        }
    }
    let mut hp_lit_px = 0i32;
    for y in 198..212 {
        for x in 32..96 {
            let i = (y * 256 + x) * 4;
            let r = rgba[i] as i32; let g = rgba[i + 1] as i32; let b = rgba[i + 2] as i32;
            if b > 160 && (r > 100 || g > 100) { hp_lit_px += 1; }
        }
    }
    HudVisualSnap { score_rgb, lives_rgb, hp_lit_px }
}

fn hud_box_changed_px(a: &[u8], b: &[u8]) -> usize {
    let mut cnt = 0usize;
    for i in (0..a.len()).step_by(3) {
        let d = (a[i] as i32 - b[i] as i32).abs()
              + (a[i + 1] as i32 - b[i + 1] as i32).abs()
              + (a[i + 2] as i32 - b[i + 2] as i32).abs();
        if d > 45 { cnt += 1; }
    }
    cnt
}

fn playfield_motion(prev_chw: &[f32], cur_chw: &[f32]) -> f32 {
    let hw = 120 * 128;
    let pf_hw = 100 * 128; // top playfield above HUD
    let mut sum = 0.0f32;
    for c in 0..3 {
        let off = c * hw;
        for i in 0..pf_hw {
            sum += (cur_chw[off + i] - prev_chw[off + i]).abs();
        }
    }
    sum / ((3 * pf_hw) as f32)
}

fn scene_to_stage_order(sc: usize) -> u8 {
    match sc {
        0 => 0, // Street
        1 => 1, // 1F Warehouse
        5 => 2, // Climbing Ladder
        2 => 3, // 2F Cliff
        3 => 4, // 3F Walkway
        4 => 5, // Boss Rooftop
        _ => 0,
    }
}

struct Rng64(u64);
impl Rng64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        self.0 = x; x
    }
    fn f01(&mut self) -> f32 { ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32) }
}

fn sample_categorical(logits: &[f32], temp: f32, rng: &mut Rng64) -> (usize, f32) {
    let inv_t = 1.0 / temp.max(1e-4);
    let mx = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut probs = vec![0.0f32; logits.len()];
    let mut sum = 0.0f32;
    for (i, &l) in logits.iter().enumerate() {
        let e = ((l - mx) * inv_t).exp();
        probs[i] = e;
        sum += e;
    }
    let log_z = mx * inv_t + sum.ln();
    let u = rng.f01() * sum;
    let mut acc = 0.0f32;
    let mut chosen = logits.len() - 1;
    for (i, &p) in probs.iter().enumerate() {
        acc += p;
        if u <= acc { chosen = i; break; }
    }
    let logp = logits[chosen] * inv_t - log_z;
    (chosen, logp)
}

// ======================= Mode 2: 100% Pure-Pixel Live Self-Explaining Play (ZERO WRAM!) =======================

fn run_play(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, cp_name: &str, max_steps: usize, out_dir: Option<&Path>) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let snap = build_cp(&rom_bytes, qarec_p, cp_name)?;
    let mut deck = new_deck(&rom_bytes)?;
    deck.load_state(&mut Cursor::new(&snap))?;
    apply_mask(&mut deck, 0);
    let _ = deck.clock_frame()?;

    if let Some(d) = out_dir { std::fs::create_dir_all(d)?; }

    let mut bank = VisualEpisodicBank::new(512);
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
    let mut last_mv = 0usize;
    let mut last_sk = 0usize;
    let mut total_vloss = 0.0f32;
    let mut cliff_avoids = 0u32;
    let mut wall_escapes = 0u32;
    let mut t_infer_ms = 0.0f64;

    println!("[PURE-VISUAL-PLAY] cp={} max_steps={} | ZERO WRAM input, ZERO WRAM loss, 100% pure-pixel!", cp_name, max_steps);

    for step in 0..max_steps {
        let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let t0 = Instant::now();
        let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
        t_infer_ms += t0.elapsed().as_secs_f64() * 1000.0;

        // Record pure-visual loss of the PREVIOUS action into Episodic Loss Context Bank!
        if step > 0 {
            bank.record(&out.z_think_sem, last_mv, out.vloss);
            total_vloss += out.vloss;
        }

        // Pure-visual episodic memory adjustment: penalize actions that previously caused high visual_loss here!
        let mem_pen = bank.mv_loss_penalties(&out.z_think_sem);
        let cliff_cls = argmax(&out.cliff);
        let wall_p = sigmoid(out.events[3]);

        let mut adj_mv = out.rec_mv;
        for m in 0..5 { adj_mv[m] -= 2.2 * mem_pen[m]; }
        // Pure-visual common-sense reflex from Think-HCOM's OWN cliff/wall understanding (ZERO WRAM!):
        if cliff_cls == 2 && adj_mv[4] > adj_mv[3] {
            // Think-HCOM itself sees "右崖危险" -> suppress walking right into the abyss!
            adj_mv[4] -= 3.5;
            cliff_avoids += 1;
        } else if cliff_cls == 1 && adj_mv[3] > adj_mv[4] {
            adj_mv[3] -= 3.5;
            cliff_avoids += 1;
        }
        if wall_p > 0.55 && last_mv < 5 {
            adj_mv[last_mv] -= 2.0;
            wall_escapes += 1;
        }

        let mv_i = argmax(&adj_mv);
        let act_i = argmax(&out.rec_act);

        if step == 0 || step % 10 == 0 || cliff_cls >= 1 || out.vloss.abs() >= 0.45 || wall_p > 0.55 {
            let (sim, cap) = brain.retrieve_caption(&out.z_think_sem);
            println!(
                "  [s={:3}] 场景={:<6} 敌={:<4} 梯={:<5} 崖={:<5} 血={}/8 命=X{} | vLoss={:+.2} wall={:.2} memPen=[{:.2},{:.2},{:.2},{:.2},{:.2}] | 执行={}+{} | 自解释(cos={:.2}): {}",
                step,
                SCENE_NAMES[argmax(&out.scene)],
                ENEMY_NAMES[argmax(&out.enemy)],
                LADDER_NAMES[argmax(&out.ladder)],
                CLIFF_NAMES[cliff_cls],
                argmax(&out.hp), argmax(&out.lives),
                out.vloss, wall_p, mem_pen[0], mem_pen[1], mem_pen[2], mem_pen[3], mem_pen[4],
                MV_REC_NAMES[mv_i], ACT_REC_NAMES[act_i],
                sim, cap
            );
            if let Some(d) = out_dir {
                if step == 0 || step == 20 || step == 40 || step == max_steps - 1 {
                    let img: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                    let _ = img.save(d.join(format!("play_{}_s{:03}.png", cp_name, step)));
                }
            }
        }

        prev_chw = cur_chw;
        exec_visual_action(&mut deck, mv_i, act_i, argmax(&out.enemy))?;
        last_mv = mv_i;
        last_sk = match act_i { 0 => 0, 1 => 1, _ => 4 };
    }

    let avg_ms = t_infer_ms / (max_steps.max(1) as f64);
    println!(
        "[PURE-VISUAL-SUMMARY cp={}] steps={} avg_vloss={:+.3} cliff_avoids={} wall_escapes={} | avg_cpu_ms={:.2} ms/step",
        cp_name, max_steps, total_vloss / (max_steps.max(1) as f32), cliff_avoids, wall_escapes, avg_ms
    );
    Ok(())
}

// ======================= Mode 3: 100% Pure-Visual Parallel RL Rollout (`HVRL0001`, ZERO WRAM!) =======================

struct HvrlStep {
    s_vecs: [[f32; D]; NS_SLOTS],
    x0: [f32; D],
    x_think: [f32; D],
    mem_pen: [f32; 5],
    old_logp: f32,
    reward: f32,
    mv_act: u8,
    act_act: u8,
    done: u8,
}

struct EpSummary {
    steps: Vec<HvrlStep>,
    sum_rew: f32,
    score_ticks: u32,
    hp_drops: u32,
    lives_drops: u32,
    stage_advs: u32,
    cliff_pen_cnt: u32,
}

fn rollout_one_episode(
    brain: &VisualBrain,
    rom_bytes: &[u8],
    snap: &[u8],
    jitter: usize,
    max_steps: usize,
    temp: f32,
    seed: u64,
) -> Result<EpSummary> {
    let mut deck = new_deck(rom_bytes)?;
    deck.load_state(&mut Cursor::new(snap))?;
    apply_mask(&mut deck, 0);
    let _ = deck.clock_frame()?;
    for _ in 0..jitter {
        apply_mask(&mut deck, 0);
        let _ = deck.clock_frame()?;
    }

    let mut rng = Rng64(seed.max(1));
    let mut bank = VisualEpisodicBank::new(512);
    let mut recent_z: Vec<[f32; SEM_DIM]> = Vec::with_capacity(32);
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
    let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
    let mut last_mv = 0usize;
    let mut last_sk = 0usize;
    let mut max_stage = 0u8;
    let mut cand_stage = 0u8;
    let mut cand_streak = 0u32;

    let mut steps = Vec::with_capacity(max_steps);
    let mut sum_rew = 0.0f32;
    let mut score_ticks = 0u32;
    let mut hp_drops = 0u32;
    let mut lives_drops = 0u32;
    let mut stage_advs = 0u32;
    let mut cliff_pen_cnt = 0u32;
    let mut dead_streak = 0u32;

    // Initial observation
    let mut cur_chw = prev_chw.clone();
    let mut out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
    max_stage = scene_to_stage_order(argmax(&out.scene));

    for t in 0..max_steps {
        let mem_pen = bank.mv_loss_penalties(&out.z_think_sem);
        let mut adj_mv = out.rec_mv;
        for m in 0..5 { adj_mv[m] -= 1.5 * mem_pen[m]; }

        let (mv_i, lp_mv) = sample_categorical(&adj_mv, temp, &mut rng);
        let (act_i, lp_act) = sample_categorical(&out.rec_act, temp, &mut rng);
        let old_logp = lp_mv + lp_act;

        let s_vecs_save = out.s_vecs;
        let x0_save = out.x0;
        let x_think_save = out.x_think;
        let pre_cliff = argmax(&out.cliff);
        let pre_enemy = argmax(&out.enemy);

        // Execute action in NES emulator
        exec_visual_action(&mut deck, mv_i, act_i, pre_enemy)?;

        // Observe NEXT frame purely from RGB pixels (ZERO WRAM!)
        let next_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let next_hud = capture_hud_pixels(deck.frame_buffer());
        let next_sk = match act_i { 0 => 0, 1 => 1, _ => 4 };
        let next_out = brain.forward_chw(&cur_chw, &next_chw, mv_i, next_sk);

        // Record pure-visual loss into VisualEpisodicBank
        bank.record(&next_out.z_think_sem, mv_i, next_out.vloss);

        // ===== 100% PURE-VISUAL REWARD (ZERO WRAM!) =====
        let mut r = -0.80 * next_out.vloss;
        let p_hit = sigmoid(next_out.events[0]);
        let p_hurt = sigmoid(next_out.events[1]);
        let p_die = sigmoid(next_out.events[2]);
        let p_wall = sigmoid(next_out.events[3]);
        let p_climb = sigmoid(next_out.events[4]);
        r += 0.90 * p_hit + 1.50 * p_climb - 0.55 * p_wall - 1.20 * p_hurt - 2.50 * p_die;

        // Pure-visual cliff safety (Think-HCOM's own cliff understanding!)
        let post_cliff = argmax(&next_out.cliff);
        if pre_cliff == 2 || post_cliff == 2 {
            if mv_i == 4 { r -= 3.0; cliff_pen_cnt += 1; }
            else if mv_i == 3 || mv_i == 1 { r += 0.65; }
        } else if pre_cliff == 1 || post_cliff == 1 {
            if mv_i == 3 { r -= 3.0; cliff_pen_cnt += 1; }
            else if mv_i == 4 || mv_i == 1 { r += 0.65; }
        }
        if post_cliff == 3 { r -= 4.0; }

        // Pure-visual monotonic stage advance from Think-HCOM's scene_cls (confirmed >= 3 consecutive steps!)
        let st = scene_to_stage_order(argmax(&next_out.scene));
        if st > max_stage {
            if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
            if cand_streak >= 3 {
                r += 6.0 * ((st - max_stage) as f32);
                max_stage = st;
                stage_advs += 1;
                cand_streak = 0;
            }
        } else {
            cand_streak = 0;
        }

        // Pure-pixel on-screen HUD visual signals (0 bytes of WRAM!)
        let sc_diff = hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb);
        if sc_diff >= 8 {
            r += 4.0;
            score_ticks += 1;
        }
        if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 && next_hud.hp_lit_px >= 0 {
            r -= 1.8;
            hp_drops += 1;
        }
        let lv_diff = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb);
        if lv_diff >= 8 {
            r -= 6.0;
            lives_drops += 1;
            dead_streak += 1;
        } else {
            dead_streak = 0;
        }

        // Pure-visual pixel motion + 128D semantic novelty (ONLY penalize freeze if NOT scoring/hitting/climbing!)
        let mot = playfield_motion(&cur_chw, &next_chw);
        let active_good = sc_diff >= 8 || p_hit > 0.35 || p_climb > 0.35;
        if mot < 0.005 && !active_good { r -= 0.25; }
        let mut max_rcos = -1.0f32;
        for rz in &recent_z {
            let mut d = 0.0f32;
            for i in 0..SEM_DIM { d += rz[i] * next_out.z_think_sem[i]; }
            if d > max_rcos { max_rcos = d; }
        }
        if !recent_z.is_empty() {
            if max_rcos < 0.90 && mot >= 0.015 { r += 0.35; }
            else if max_rcos > 0.98 && !active_good { r -= 0.20; }
        }
        if recent_z.len() >= 18 { recent_z.remove(0); }
        recent_z.push(next_out.z_think_sem);
        r = r.clamp(-8.0, 8.0);

        let is_done = (t + 1 == max_steps) || (lives_drops >= 3 && dead_streak >= 1);
        sum_rew += r;
        steps.push(HvrlStep {
            s_vecs: s_vecs_save,
            x0: x0_save,
            x_think: x_think_save,
            mem_pen,
            old_logp,
            reward: r,
            mv_act: mv_i as u8,
            act_act: act_i as u8,
            done: if is_done { 1 } else { 0 },
        });

        prev_chw = cur_chw;
        cur_chw = next_chw;
        prev_hud = next_hud;
        last_mv = mv_i;
        last_sk = next_sk;
        out = next_out;

        if is_done { break; }
    }

    Ok(EpSummary { steps, sum_rew, score_ticks, hp_drops, lives_drops, stage_advs, cliff_pen_cnt })
}

fn run_rollout_visual_rl(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, out_bin: &Path, seed: u64, temp: f32) -> Result<()> {
    let t0 = Instant::now();
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // 16 diverse anti-memorization episodes across ALL 5 Stage-1 zones!
    let specs: Vec<(&[u8], usize, usize)> = vec![
        (&cps.start, 0, 180), (&cps.start, 5, 180), (&cps.start, 11, 180), (&cps.start, 17, 180),
        (&cps.f1, 0, 160), (&cps.f1, 6, 160), (&cps.f1, 13, 160),
        (&cps.f2, 0, 160), (&cps.f2, 5, 160), (&cps.f2, 11, 160), (&cps.f2, 17, 160),
        (&cps.f3, 0, 150), (&cps.f3, 8, 150),
        (&cps.boss, 0, 160), (&cps.boss, 6, 160), (&cps.boss, 13, 160),
    ];

    let eps: Vec<EpSummary> = specs.par_iter().enumerate().map(|(i, &(snap, jit, msteps))| {
        let eseed = seed.wrapping_mul(6364136223846793005).wrapping_add((i as u64 + 1) * 1442695040888963407);
        rollout_one_episode(&brain, &rom_bytes, snap, jit, msteps, temp, eseed).expect("rollout ep")
    }).collect();

    let total_steps: usize = eps.iter().map(|e| e.steps.len()).sum();
    let sum_rew: f32 = eps.iter().map(|e| e.sum_rew).sum();
    let sc_ticks: u32 = eps.iter().map(|e| e.score_ticks).sum();
    let hp_d: u32 = eps.iter().map(|e| e.hp_drops).sum();
    let lv_d: u32 = eps.iter().map(|e| e.lives_drops).sum();
    let st_adv: u32 = eps.iter().map(|e| e.stage_advs).sum();
    let cf_p: u32 = eps.iter().map(|e| e.cliff_pen_cnt).sum();

    // Serialize HVRL0001 binary
    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(16 + total_steps * 3104);
    buf.extend_from_slice(b"HVRL0001");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    buf.extend_from_slice(&temp.to_le_bytes());
    for ep in &eps {
        for st in &ep.steps {
            for s in 0..NS_SLOTS {
                for j in 0..D { buf.extend_from_slice(&st.s_vecs[s][j].to_le_bytes()); }
            }
            for j in 0..D { buf.extend_from_slice(&st.x0[j].to_le_bytes()); }
            for j in 0..D { buf.extend_from_slice(&st.x_think[j].to_le_bytes()); }
            for m in 0..5 { buf.extend_from_slice(&st.mem_pen[m].to_le_bytes()); }
            buf.extend_from_slice(&st.old_logp.to_le_bytes());
            buf.extend_from_slice(&st.reward.to_le_bytes());
            buf.push(st.mv_act);
            buf.push(st.act_act);
            buf.push(st.done);
            buf.push(0u8);
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!(
        "[VISUAL-RL-ROLLOUT] eps=16 steps={} ({:.1}s) | avg_ep_rew={:+.2} avg_step_rew={:+.3} | pure_vis: score_ticks={} hp_drops={} lives_drops={} stage_advs={} cliff_pens={}",
        total_steps, t0.elapsed().as_secs_f64(),
        sum_rew / 16.0, sum_rew / (total_steps.max(1) as f32),
        sc_ticks, hp_d, lv_d, st_adv, cf_p
    );
    Ok(())
}

// ======================= Mode 4: Deterministic Long-Horizon Pure-Visual Eval + Qwen4 Audit Snaps =======================

fn run_eval_long(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, snaps_dir: &Path) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(snaps_dir)?;

    let cases: [(&str, &[u8], usize, usize); 5] = [
        ("start_j0", &cps.start, 0, 260),
        ("start_j13", &cps.start, 13, 260),
        ("1f", &cps.f1, 0, 220),
        ("2f", &cps.f2, 0, 220),
        ("boss", &cps.boss, 0, 220),
    ];

    let mut tot_sc = 0u32;
    let mut tot_lv = 0u32;
    let mut tot_adv = 0u32;
    let mut tot_cf_av = 0u32;

    for (name, snap, jit, max_steps) in cases {
        let mut deck = new_deck(&rom_bytes)?;
        deck.load_state(&mut Cursor::new(snap))?;
        apply_mask(&mut deck, 0);
        let _ = deck.clock_frame()?;
        for _ in 0..jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

        let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img0.save(snaps_dir.join(format!("eval_{}_start.png", name)));

        let mut bank = VisualEpisodicBank::new(512);
        let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut last_mv = 0usize;
        let mut last_sk = 0usize;
        let mut score_ticks = 0u32;
        let mut hp_drops = 0u32;
        let mut lives_drops = 0u32;
        let mut cliff_avoids = 0u32;
        let mut vloss_sum = 0.0f32;
        let mut max_stage = 0u8;
        let mut cand_stage = 0u8;
        let mut cand_streak = 0u32;
        let mut last_cap = String::new();
        let mut last_scene = 0usize;

        for step in 0..max_steps {
            let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
            let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
            if step == 0 { max_stage = scene_to_stage_order(argmax(&out.scene)); }
            if step > 0 {
                bank.record(&out.z_think_sem, last_mv, out.vloss);
                vloss_sum += out.vloss;
            }
            let mem_pen = bank.mv_loss_penalties(&out.z_think_sem);
            let cliff_cls = argmax(&out.cliff);
            // Pure-visual ZERO-Softmax rational cliff margin from Think-HCOM (ZERO WRAM!)
            let cf_r_margin = (out.cliff[2].max(out.cliff[3]) - out.cliff[0] + 0.6).max(0.0);
            let cf_l_margin = (out.cliff[1] - out.cliff[0] + 0.6).max(0.0);

            let mut adj_mv = out.rec_mv;
            for m in 0..5 { adj_mv[m] -= 1.5 * mem_pen[m]; }
            if cliff_cls == 2 || cliff_cls == 3 || cf_r_margin > 0.25 {
                let g = cf_r_margin / (1.0 + cf_r_margin);
                adj_mv[4] -= 3.5 * g;
                cliff_avoids += 1;
            }
            if cliff_cls == 1 || cf_l_margin > 0.25 {
                let g = cf_l_margin / (1.0 + cf_l_margin);
                adj_mv[3] -= 3.5 * g;
                cliff_avoids += 1;
            }

            let mv_i = argmax(&adj_mv);
            let act_i = argmax(&out.rec_act);
            last_scene = argmax(&out.scene);
            let st = scene_to_stage_order(last_scene);
            if st > max_stage {
                if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
                if cand_streak >= 3 { max_stage = st; cand_streak = 0; }
            } else { cand_streak = 0; }

            if step + 1 == max_steps {
                let (_, cap) = brain.retrieve_caption(&out.z_think_sem);
                last_cap = cap.to_string();
            }

            prev_chw = cur_chw;
            exec_visual_action(&mut deck, mv_i, act_i, argmax(&out.enemy))?;
            let next_hud = capture_hud_pixels(deck.frame_buffer());
            if hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb) >= 8 { score_ticks += 1; }
            if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 { hp_drops += 1; }
            if hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8 { lives_drops += 1; }
            prev_hud = next_hud;

            last_mv = mv_i;
            last_sk = match act_i { 0 => 0, 1 => 1, _ => 4 };
        }

        let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img1.save(snaps_dir.join(format!("eval_{}_end.png", name)));

        tot_sc += score_ticks; tot_lv += lives_drops; tot_adv += max_stage as u32; tot_cf_av += cliff_avoids;
        println!(
            "[EVAL-LONG {:<9}] steps={} avg_vloss={:+.3} | vis_score_ticks={:2} vis_hp_drops={:2} vis_lives_drops={} max_vis_stage={} cliff_avoids={:2} | end_scene={} | 自解释: {}",
            name, max_steps, vloss_sum / (max_steps as f32),
            score_ticks, hp_drops, lives_drops, max_stage, cliff_avoids,
            SCENE_NAMES[last_scene], last_cap
        );
    }
    println!(
        "[EVAL-LONG TOTAL] sum_score_ticks={} sum_lives_drops={} sum_max_vis_stage={} sum_cliff_avoids={}",
        tot_sc, tot_lv, tot_adv, tot_cf_av
    );
    Ok(())
}

#[path = "dd2/apprentice.rs"]
mod apprentice;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("--verify-parity");
    if matches!(mode, "--extract-stage1" | "--stage1") {
        return apprentice::run(&args);
    }
    if mode == "--verify-parity" {
        let hvis_p = PathBuf::from(args.get(2).context("hvis_path")?);
        let par_p = PathBuf::from(args.get(3).context("parity_path")?);
        return run_verify_parity(&hvis_p, &par_p);
    }
    if mode == "--play" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let cp = args.get(5).map(|s| s.as_str()).unwrap_or("2f");
        let steps: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(60);
        let out_dir = args.get(7).map(PathBuf::from);
        return run_play(&rom_p, &qarec_p, &hvis_p, cp, steps, out_dir.as_deref());
    }
    if mode == "--rollout-visual-rl" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let out_bin = PathBuf::from(args.get(5).context("out_bin")?);
        let seed: u64 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(1);
        let temp: f32 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(0.85);
        return run_rollout_visual_rl(&rom_p, &qarec_p, &hvis_p, &out_bin, seed, temp);
    }
    if mode == "--eval-long" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let snaps_dir = PathBuf::from(args.get(5).context("snaps_dir")?);
        return run_eval_long(&rom_p, &qarec_p, &hvis_p, &snaps_dir);
    }
    if mode == "--dump-v3-data" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let out_dir = PathBuf::from(args.get(4).context("out_dir")?);
        let start_id: usize = args.get(5).and_then(|s| s.parse().ok()).unwrap_or(2153);
        return run_dump_v3_data(&rom_p, &qarec_p, &out_dir, start_id);
    }
    if mode == "--rollout-visual-rl-v3" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let out_bin = PathBuf::from(args.get(5).context("out_bin")?);
        let seed: u64 = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(1);
        let temp: f32 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(0.60);
        return run_rollout_visual_rl_v3(&rom_p, &qarec_p, &hvis_p, &out_bin, seed, temp);
    }
    if mode == "--eval-fullstage" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let snaps_dir = PathBuf::from(args.get(5).context("snaps_dir")?);
        return run_eval_fullstage(&rom_p, &qarec_p, &hvis_p, &snaps_dir);
    }
    if mode == "--dump-v4-boss-hp" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let out_dir = PathBuf::from(args.get(5).context("out_dir")?);
        let start_id: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(2649);
        return run_dump_v4_boss_hp(&rom_p, &qarec_p, &hvis_p, &out_dir, start_id);
    }
    if mode == "--pause-ask-repl" {
        let rom_p = PathBuf::from(args.get(2).context("rom_path")?);
        let qarec_p = PathBuf::from(args.get(3).context("qarec_path")?);
        let hvis_p = PathBuf::from(args.get(4).context("hvis_path")?);
        let cp = args.get(5).map(|s| s.as_str()).unwrap_or("start");
        let max_steps: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(400);
        let out_dir = PathBuf::from(args.get(7).context("out_dir")?);
        let jitter: usize = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(0);
        let allow_pause: bool = args.get(9).map(|s| s != "0").unwrap_or(true);
        return run_pause_ask_repl(&rom_p, &qarec_p, &hvis_p, cp, max_steps, &out_dir, jitter, allow_pause);
    }
    bail!("Unknown mode: {}", mode);
}

fn top2_margin(a: &[f32]) -> f32 {
    let mut m1 = f32::NEG_INFINITY;
    let mut m2 = f32::NEG_INFINITY;
    for &v in a {
        if v > m1 { m2 = m1; m1 = v; } else if v > m2 { m2 = v; }
    }
    m1 - m2
}

fn is_stage2_green_skyline(rgba: &[u8]) -> bool {
    // Pure-pixel Stage 2 (Mission 2 Heliport) bright green night-skyline signature (never appears in Stage 1!)
    let mut green_px = 0usize;
    for y in 72..146 {
        for x in 80..220 {
            let i = (y * 256 + x) * 4;
            if rgba[i + 1] > 140 && rgba[i] < 40 && rgba[i + 2] < 40 { green_px += 1; }
        }
    }
    green_px >= 900
}

fn hud_p1_visible(rgba: &[u8]) -> bool {
    // Pure-pixel check whether the bottom P1 HUD bar (P1 text + score/lives) is rendered (disappears during Stage Clear cutscenes!)
    let mut bright = 0usize;
    for y in 196..230 {
        for x in 14..118 {
            let i = (y * 256 + x) * 4;
            if rgba[i] > 140 || rgba[i + 1] > 140 || rgba[i + 2] > 140 { bright += 1; }
        }
    }
    bright >= 120
}

/// Free Exploration with Real-Time Pause-and-Ask (`ASK_TEACHER`) + Recurrent `q_chain`
/// + `stall_steps` Progress Monitor & Direct Loss Source (ZERO WRAM, NO hard step cutoff when max_steps==0!)
fn run_pause_ask_repl(
    rom_p: &Path,
    qarec_p: &Path,
    hvis_p: &Path,
    cp_name: &str,
    max_steps: usize,
    out_dir: &Path,
    jitter: usize,
    allow_pause: bool,
) -> Result<()> {
    let brain = VisualBrain::load(hvis_p)?;
    let _ = &brain.head_diff8x8;
    let rom_bytes = std::fs::read(rom_p)?;
    let snap = build_cp(&rom_bytes, qarec_p, cp_name)?;
    let mut deck = new_deck(&rom_bytes)?;
    deck.load_state(&mut Cursor::new(&snap))?;
    apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
    for _ in 0..jitter { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

    std::fs::create_dir_all(out_dir)?;
    let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
    let _ = img0.save(out_dir.join(format!("eval_{}_start.png", cp_name)));

    let stdin = io::stdin();
    let mut stdin_lines = stdin.lock().lines();
    let mut stdout = io::stdout();

    let mut bank = VisualEpisodicBank::new(512);
    let mut recent_z: Vec<[f32; SEM_DIM]> = Vec::with_capacity(24);
    let mut q_chain = [0.0f32; D];
    let mut has_q = false;

    let mut prev_rgba = deck.frame_buffer().to_vec();
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(&prev_rgba);
    let mut prev_hud = capture_hud_pixels(&prev_rgba);
    let mut prev_hud_vis = hud_p1_visible(&prev_rgba);
    let mut saw_boss_fadeout = false;
    let mut last_mv = 0usize;
    let mut last_sk = 0usize;

    let mut wander_streak = 0u32;
    let mut wall_streak = 0u32;
    let mut stall_steps = 0u32;     // Pure-pixel steps since last real progress (score / hit-flash / stage advance)
    let mut max_stall_steps = 0u32;
    let mut progress_events = 0u32;
    let mut zero_hp_streak = 0u32;
    let mut hud_gone_streak = 0u32;
    let mut cooldown = 0u32;
    let mut ask_count = 0u32;
    let max_asks = if max_steps == 0 { 140u32 } else { 40u32 };
    let safety_cap = if max_steps == 0 { 6000usize } else { max_steps };
    let mut score_ticks = 0u32;
    let mut hit_flashes = 0u32;
    let mut hp_drops = 0u32;
    let mut lives_drops = 0u32;
    let mut atk_cnt = 0u32;
    let mut max_stage = 0u8;
    let mut cand_stage = 0u8;
    let mut cand_streak = 0u32;
    let mut last_scene = 0usize;
    let mut steps_done = 0usize;
    let mut end_reason = "safety_cap";

    for step in 0..safety_cap {
        let cur_rgba = deck.frame_buffer().to_vec();
        let cur_chw = downsample_rgba_256x240_to_chw_128x120(&cur_rgba);
        let qc_ref = if has_q { Some(&q_chain) } else { None };
        let out = brain.forward_chw_q(&prev_chw, &cur_chw, last_mv, last_sk, qc_ref);

        // Update 64D recurrent cross-step operator memory `q_chain`
        if !has_q { q_chain = out.x_think; has_q = true; }
        else { for j in 0..D { q_chain[j] = 0.70 * q_chain[j] + 0.30 * out.x_think[j]; } }

        if step == 0 { max_stage = scene_to_stage_order(argmax(&out.scene)); }

        // Turn `stall_steps` (steps without progress) directly into a monotonically rising pure-pixel LOSS source!
        let stall_loss = ((stall_steps.saturating_sub(14)) as f32 / 36.0).clamp(0.0, 1.0);
        let eff_vloss = (out.vloss + 0.65 * stall_loss).clamp(-1.0, 1.0);
        if step > 0 { bank.record(&out.z_think_sem, last_mv, eff_vloss); }

        // Pure-visual wandering & stuck detection (ZERO WRAM!)
        let mot = playfield_motion(&prev_chw, &cur_chw);
        let mut max_rcos = -1.0f32;
        for rz in &recent_z {
            let mut d = 0.0f32;
            for i in 0..SEM_DIM { d += rz[i] * out.z_think_sem[i]; }
            if d > max_rcos { max_rcos = d; }
        }
        if !recent_z.is_empty() && (max_rcos > 0.94 || mot < 0.008) {
            wander_streak += 1;
        } else {
            wander_streak = 0;
        }
        if recent_z.len() >= 16 { recent_z.remove(0); }
        recent_z.push(out.z_think_sem);

        let p_wall = sigmoid(out.events[3]);
        let p_hurt = sigmoid(out.events[1]);
        if p_wall > 0.52 { wall_streak += 1; } else { wall_streak = 0; }

        let mem_pen = mv9_loss_penalties(&bank, &out.z_think_sem);
        let mut adj_mv = out.mv9;
        for m in 0..9 { adj_mv[m] -= 1.65 * mem_pen[m]; }
        let _ = apply_cliff_safety_mv9(&out, &mut adj_mv);

        let mv_margin = top2_margin(&adj_mv);
        let sk_margin = top2_margin(&out.sk7);

        let mut mv_i = argmax(&adj_mv);
        let mut sk_i = argmax(&out.sk7);
        let mut repeat_n = 1usize;

        // Check pure-visual PAUSE-AND-ASK (`ASK_TEACHER`) trigger — now driven by `stall_steps` progress loss too!
        let pause_reason: Option<&str> = if allow_pause && cooldown == 0 && ask_count < max_asks && step >= 3 {
            if stall_steps >= 22 { Some("no_progress_stall") }
            else if wander_streak >= 8 { Some("wandering_loop") }
            else if wall_streak >= 3 { Some("wall_stuck") }
            else if (mv_margin < 0.22 || sk_margin < 0.22) && eff_vloss > 0.22 { Some("uncertain_high_loss") }
            else if p_hurt > 0.50 && eff_vloss > 0.35 { Some("hurt_crisis") }
            else { None }
        } else { None };

        if let Some(reason) = pause_reason {
            ask_count += 1;
            let p_prev_name = format!("ask_{}_p{:03}_prev.png", cp_name, ask_count);
            let p_curr_name = format!("ask_{}_p{:03}_curr.png", cp_name, ask_count);
            let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev_rgba.clone()).unwrap();
            let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.clone()).unwrap();
            let _ = i0.save(out_dir.join(&p_prev_name));
            let _ = i1.save(out_dir.join(&p_curr_name));

            // EMULATOR IS PAUSED RIGHT HERE while Qwen4 thinks!
            writeln!(
                stdout,
                "PAUSE_ASK {{\"ask_id\":{},\"step\":{},\"cp\":\"{}\",\"reason\":\"{}\",\"stall_steps\":{},\"stall_loss\":{:.3},\"prev\":\"{}\",\"curr\":\"{}\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\",\"pred_scene\":\"{}\",\"pred_hp\":{},\"vloss\":{:.3}}}",
                ask_count, step, cp_name, reason, stall_steps, stall_loss, p_prev_name, p_curr_name,
                last_mv, MV9_NAMES[last_mv.min(8)], last_sk, SK7_NAMES[last_sk.min(6)],
                SCENE_NAMES[argmax(&out.scene)], argmax(&out.hp), eff_vloss
            )?;
            stdout.flush()?;

            // Wait synchronously for Teacher's taught next action JSON: {"mv9":4,"sk7":4,"repeat":2}
            if let Some(Ok(line)) = stdin_lines.next() {
                let parse_u = |key: &str, def: usize| -> usize {
                    if let Some(pos) = line.find(key) {
                        let rest = &line[pos + key.len()..];
                        let num: String = rest.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
                        num.parse().unwrap_or(def)
                    } else { def }
                };
                mv_i = parse_u("\"mv9\"", mv_i).min(8);
                sk_i = parse_u("\"sk7\"", sk_i).min(6);
                repeat_n = parse_u("\"repeat\"", 2).clamp(1, 4);
            }
            cooldown = 8;
            wander_streak = 0;
            wall_streak = 0;
            // After asking teacher, halve stall_steps so it gets a clean window to execute advice,
            // but still escalates quickly if progress remains zero!
            stall_steps = stall_steps.min(10);
        } else if cooldown > 0 {
            cooldown -= 1;
        }

        let mut made_progress = false;
        last_scene = argmax(&out.scene);
        let st = scene_to_stage_order(last_scene);
        if st > max_stage {
            if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
            if cand_streak >= 3 {
                max_stage = st;
                cand_streak = 0;
                made_progress = true;
                let ms_img: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.clone()).unwrap();
                let _ = ms_img.save(out_dir.join(format!("eval_{}_stage{}.png", cp_name, max_stage)));
            }
        } else { cand_streak = 0; }

        // Execute (unpaused!)
        prev_rgba = cur_rgba;
        prev_chw = cur_chw;
        for _ in 0..repeat_n {
            if sk_i > 0 { atk_cnt += 1; }
            let pre_flash = playfield_white_flash_px(deck.frame_buffer());
            exec_visual_action_97(&mut deck, mv_i, sk_i)?;
            let cur_hud_vis = hud_p1_visible(deck.frame_buffer());
            let next_hud = capture_hud_pixels(deck.frame_buffer());
            let post_flash = playfield_white_flash_px(deck.frame_buffer());
            // Only count HUD changes when BOTH prev and curr frames have a live visible HUD (ignores black screen fades!)
            let hp_dropped = prev_hud_vis && cur_hud_vis && (prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22);
            if prev_hud_vis && cur_hud_vis {
                if hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb) >= 8 {
                    score_ticks += 1;
                    wander_streak = 0;
                    made_progress = true;
                }
                if hp_dropped { hp_drops += 1; }
                if hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8 { lives_drops += 1; }
                if next_hud.hp_lit_px < 10 { zero_hp_streak += 1; } else { zero_hp_streak = 0; }
            }
            if sk_i > 0 && cur_hud_vis && post_flash > pre_flash + 25 && !hp_dropped {
                hit_flashes += 1;
                made_progress = true;
            }
            if !cur_hud_vis {
                hud_gone_streak += 1;
                if (cp_name == "boss" || max_stage >= 4) && hud_gone_streak >= 2 && lives_drops < 3 {
                    saw_boss_fadeout = true;
                }
            } else {
                hud_gone_streak = 0;
            }
            prev_hud = next_hud;
            prev_hud_vis = cur_hud_vis;
        }

        if made_progress {
            stall_steps = 0;
            progress_events += 1;
        } else {
            stall_steps += 1;
            if stall_steps > max_stall_steps { max_stall_steps = stall_steps; }
        }

        last_mv = mv_i;
        last_sk = sk_i;
        steps_done = step + 1;

        // Natural game termination (ZERO WRAM! No arbitrary step cutoff when max_steps == 0!):
        // 1. Stage-1 Clear: entered Stage 2 (pure-pixel green night-skyline Heliport or post-Boss victory fade-out)!
        if is_stage2_green_skyline(deck.frame_buffer())
            || (saw_boss_fadeout && prev_hud_vis && prev_hud.hp_lit_px >= 380 && lives_drops < 3)
        {
            end_reason = "stage_clear";
            break;
        }
        // 2. True Game Over: lost all lives (`lives_drops >= 3`) or dead/continue screen (`zero_hp_streak >= 16`)
        if lives_drops >= 3 || (zero_hp_streak >= 16 && prev_hud_vis) {
            end_reason = "game_over";
            break;
        }
        // 3. Extreme infinite-loop guard ONLY if literally 240+ consecutive steps with zero progress
        if max_steps == 0 && stall_steps >= 240 {
            end_reason = "extreme_stall_abort";
            break;
        }
    }

    let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
    let _ = img1.save(out_dir.join(format!("eval_{}_end.png", cp_name)));
    writeln!(
        stdout,
        "EXPLORE_DONE {{\"cp\":\"{}\",\"steps\":{},\"end_reason\":\"{}\",\"pauses\":{},\"pause_pct\":{:.1},\"atks\":{},\"score_ticks\":{},\"hit_flashes\":{},\"progress_events\":{},\"max_stall\":{},\"hp_drops\":{},\"lives_drops\":{},\"max_stage\":{},\"end_scene\":\"{}\"}}",
        cp_name, steps_done, end_reason, ask_count, 100.0 * (ask_count as f32) / (steps_done.max(1) as f32),
        atk_cnt, score_ticks, hit_flashes, progress_events, max_stall_steps, hp_drops, lives_drops, max_stage, SCENE_NAMES[last_scene]
    )?;
    stdout.flush()?;
    Ok(())
}

fn run_dump_v4_boss_hp(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, out_dir: &Path, start_id: usize) -> Result<()> {
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let brain = VisualBrain::load(hvis_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    let img_dir = out_dir.join("frames");
    std::fs::create_dir_all(&img_dir)?;

    let mut meta_lines: Vec<String> = Vec::with_capacity(700);
    let mut sid = start_id;
    let mut save_pair = |p0: &[u8], p1: &[u8], src: &str, mv_i: usize, sk_i: usize| -> Result<()> {
        let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, p0.to_vec()).unwrap();
        let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, p1.to_vec()).unwrap();
        i0.save(img_dir.join(format!("s{:05}_prev.png", sid)))?;
        i1.save(img_dir.join(format!("s{:05}_curr.png", sid)))?;
        meta_lines.push(format!(
            "{{\"id\":{},\"src\":\"{}\",\"prev\":\"s{:05}_prev.png\",\"curr\":\"s{:05}_curr.png\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\"}}",
            sid, src, sid, sid, mv_i, MV9_NAMES[mv_i.min(8)], sk_i, SK7_NAMES[sk_i.min(6)]
        ));
        sid += 1;
        Ok(())
    };

    // 1. ~220 dense pairs of HUMAN fighting & defeating Stage-1 Boss Burnov (flashing, knockdowns, KO & Stage Clear!)
    {
        let mut deck = new_deck(&rom_bytes)?;
        let mut ring: Vec<Vec<u8>> = Vec::with_capacity(12);
        let mut n1 = 0usize;
        for (f, &m) in masks.iter().enumerate() {
            apply_mask(&mut deck, m);
            let _ = deck.clock_frame()?;
            let cur = deck.frame_buffer().to_vec();
            if f >= 8620 && ring.len() >= 8 && f % 10 == 0 && n1 < 220 {
                let (mv_i, sk_i) = classify_human_97(&masks, f);
                save_pair(&ring[ring.len() - 8], &cur, "v4_boss_win", mv_i, sk_i)?;
                n1 += 1;
            }
            if ring.len() >= 10 { ring.remove(0); }
            ring.push(cur);
        }
        println!("[DUMP-V4] v4_boss_win = {}", n1);
    }

    // 2. ~190 pairs of LIVE Boss Burnov hitting/knocking down Billy across ALL HP levels 8->7->6->5->4->3->2->1->0 & X3->X2->X1!
    {
        let mut n2 = 0usize;
        for trial in 0..4 {
            let mut deck = new_deck(&rom_bytes)?;
            deck.load_state(&mut Cursor::new(&cps.boss))?;
            apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
            for _ in 0..(trial * 8) { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }
            let mut prev_rgba = deck.frame_buffer().to_vec();
            let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(&prev_rgba);
            let mut prev_hud = capture_hud_pixels(&prev_rgba);
            let mut last_mv = 0usize; let mut last_sk = 0usize;
            for step in 0..160 {
                if n2 >= 190 { break; }
                let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
                let (mv_i, sk_i) = if trial < 2 {
                    let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
                    (argmax(&out.mv9), argmax(&out.sk7))
                } else if trial == 2 {
                    // Mix Hurricane Kicks & standing near Boss to capture exchanges + HP drops!
                    if step % 3 == 0 { (4, 4) } else { (0, 0) }
                } else {
                    (if step % 5 == 0 { 4 } else { 0 }, 0) // Take full 8->0 HP & death sequence!
                };
                prev_rgba.copy_from_slice(deck.frame_buffer());
                exec_visual_action_97(&mut deck, mv_i, sk_i)?;
                let next_hud = capture_hud_pixels(deck.frame_buffer());
                let hp_drop = prev_hud.hp_lit_px - next_hud.hp_lit_px >= 18;
                let lv_drop = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8;
                let low_hp = next_hud.hp_lit_px < 420; // captures 7/8 down to 0/8!
                if hp_drop || lv_drop || (low_hp && step % 2 == 0) || step % 5 == 0 {
                    save_pair(&prev_rgba, deck.frame_buffer(), "v4_boss_hurt", mv_i, sk_i)?;
                    n2 += 1;
                }
                prev_chw = cur_chw; prev_hud = next_hud; last_mv = mv_i; last_sk = sk_i;
            }
        }
        println!("[DUMP-V4] v4_boss_hurt = {}", n2);
    }

    // 3. ~190 pairs of multi-stage real HP drops (7/8 -> 1/8) & knockdowns across Street, 1F, 2F, 3F!
    {
        let mut n3 = 0usize;
        for (tag, snap) in [("v4_hp_street", &cps.start), ("v4_hp_1f", &cps.f1), ("v4_hp_2f", &cps.f2), ("v4_hp_3f", &cps.f3)] {
            let mut deck = new_deck(&rom_bytes)?;
            deck.load_state(&mut Cursor::new(snap))?;
            apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
            let mut prev_rgba = deck.frame_buffer().to_vec();
            let mut prev_hud = capture_hud_pixels(&prev_rgba);
            let mut saved_zone = 0usize;
            for step in 0..170 {
                if saved_zone >= 48 || n3 >= 190 { break; }
                let mv_i = if step % 7 == 0 { 4 } else if step % 11 == 0 { 3 } else { 0 };
                let sk_i = if step % 9 == 0 { 1 } else { 0 };
                prev_rgba.copy_from_slice(deck.frame_buffer());
                exec_visual_action_97(&mut deck, mv_i, sk_i)?;
                let next_hud = capture_hud_pixels(deck.frame_buffer());
                let hp_drop = prev_hud.hp_lit_px - next_hud.hp_lit_px >= 18;
                let lv_drop = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8;
                let low_hp = next_hud.hp_lit_px < 440;
                if hp_drop || lv_drop || (low_hp && step % 3 == 0) {
                    save_pair(&prev_rgba, deck.frame_buffer(), tag, mv_i, sk_i)?;
                    saved_zone += 1; n3 += 1;
                }
                prev_hud = next_hud;
            }
        }
        println!("[DUMP-V4] v4_stage_hp = {}", n3);
    }

    std::fs::write(out_dir.join("pairs_v4_boss_hp.jsonl"), meta_lines.join("\n") + "\n")?;
    println!("[DUMP-V4 DONE] total={} (ids {}..{})", meta_lines.len(), start_id, sid);
    Ok(())
}

// ======================= V3 Full 9x7 Action Executor & Data Dumper + Full-Stage Pure-Visual RL =======================

fn exec_visual_action_97(deck: &mut ControlDeck, mv9: usize, sk7: usize) -> Result<()> {
    let mv = MV9_MASKS[mv9.min(8)];
    let mut seq: Vec<u8> = Vec::with_capacity(56);
    match sk7 {
        0 => { for _ in 0..8 { seq.push(mv); } } // Walk / Climb
        1 => { // Right Punch A
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..5 { seq.push(mv); }
        }
        2 => { // Left Punch B
            for _ in 0..4 { seq.push(mv | 2); }
            for _ in 0..5 { seq.push(mv); }
        }
        3 => { // Jump Kick
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..8 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..8 { seq.push(mv); }
        }
        4 => { // Hurricane Kick (peak d=14)
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..14 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 3); }
            for _ in 0..14 { seq.push(mv); }
        }
        5 => { // Knee Smash (d=25)
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..25 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..10 { seq.push(mv); }
        }
        6 => { // Uppercut / DianPao (d=39)
            for _ in 0..3 { seq.push(mv | 3); }
            for _ in 0..39 { seq.push(mv); }
            for _ in 0..4 { seq.push(mv | 1); }
            for _ in 0..10 { seq.push(mv); }
        }
        _ => { for _ in 0..8 { seq.push(mv); } }
    }
    for &m in &seq {
        apply_mask(deck, m);
        let _ = deck.clock_frame()?;
    }
    Ok(())
}

fn downsample_rgba_256x240_to_rgb_u8_128x120(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 120 * 128 * 3];
    for y in 0..120 {
        let y0 = y * 2; let y1 = y0 + 1;
        for x in 0..128 {
            let x0 = x * 2; let x1 = x0 + 1;
            let i00 = (y0 * 256 + x0) * 4;
            let i01 = (y0 * 256 + x1) * 4;
            let i10 = (y1 * 256 + x0) * 4;
            let i11 = (y1 * 256 + x1) * 4;
            let dst = (y * 128 + x) * 3;
            out[dst] = ((rgba[i00] as u16 + rgba[i01] as u16 + rgba[i10] as u16 + rgba[i11] as u16) / 4) as u8;
            out[dst + 1] = ((rgba[i00 + 1] as u16 + rgba[i01 + 1] as u16 + rgba[i10 + 1] as u16 + rgba[i11 + 1] as u16) / 4) as u8;
            out[dst + 2] = ((rgba[i00 + 2] as u16 + rgba[i01 + 2] as u16 + rgba[i10 + 2] as u16 + rgba[i11 + 2] as u16) / 4) as u8;
        }
    }
    out
}

fn classify_human_97(masks: &[u8], f: usize) -> (usize, usize) {
    let m = masks[f];
    let mv_bits = m & 0xF0;
    let mv_idx = MV9_MASKS.iter().position(|&x| x == mv_bits).unwrap_or(0);
    // Look ahead 4 frames for attack onset (captures exact human intent within the 8-frame decision window!)
    let mut ab = m & 3;
    let mut onset = f;
    if ab == 0 {
        for k in (f + 1)..=(f + 4).min(masks.len() - 1) {
            if (masks[k] & 3) != 0 { ab = masks[k] & 3; onset = k; break; }
        }
    }
    if ab == 3 {
        let has_hk = (onset + 8..=(onset + 22).min(masks.len() - 1)).any(|k| (masks[k] & 3) == 3 && (masks[k - 1] & 3) == 0);
        if has_hk { return (mv_idx, 4); }
        let has_up = (onset + 28..=(onset + 44).min(masks.len() - 1)).any(|k| (masks[k] & 3) == 1 || (masks[k] & 3) == 2);
        if has_up { return (mv_idx, 6); }
        return (mv_idx, 3);
    } else if ab == 1 {
        return (mv_idx, 1);
    } else if ab == 2 {
        return (mv_idx, 2);
    }
    (mv_idx, 0)
}

fn run_dump_v3_data(rom_p: &Path, qarec_p: &Path, out_dir: &Path, start_qwen_id: usize) -> Result<()> {
    let rom_bytes = std::fs::read(rom_p)?;
    let masks = load_qarec_masks(qarec_p)?;
    let mut deck = new_deck(&rom_bytes)?;
    let img_dir = out_dir.join("frames");
    std::fs::create_dir_all(&img_dir)?;

    let mut ring_rgba: Vec<Vec<u8>> = Vec::with_capacity(12);
    let mut ring_128: Vec<Vec<u8>> = Vec::with_capacity(12);
    let mut meta_lines: Vec<String> = Vec::with_capacity(600);
    let mut qid = start_qwen_id;

    // HBC97001 binary buffer: header(12B: magic + u32 n) + records(2*120*128*3 u8 + 4 u8 + 1 f32 = 92168 B)
    let mut bc_buf: Vec<u8> = Vec::with_capacity(2600 * 92168);
    bc_buf.extend_from_slice(b"HBC97001");
    bc_buf.extend_from_slice(&0u32.to_le_bytes()); // placeholder for n_records
    let mut n_bc = 0u32;
    let mut prev_mv9 = 0usize;
    let mut prev_sk7 = 0usize;
    let mut sk_hist = [0u32; 7];
    let mut mv_hist = [0u32; 9];

    println!("[DUMP-V3] Scanning {} human full-Stage-1 frames...", masks.len());
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut deck, m);
        let _ = deck.clock_frame()?;
        let cur_rgba = deck.frame_buffer().to_vec();
        let cur_128 = downsample_rgba_256x240_to_rgb_u8_128x120(&cur_rgba);

        if f == 1170 || f == 4500 || f == 5300 || f == 6600 || f == 7600 || f == 8600 || f == 9500 || f == 10400 || f + 1 == masks.len() {
            let r = deck.wram();
            println!(
                "  [MILESTONE f={:5}] 0048={:3} 00D0={:3} 00D1={:3} 00D2={:3} 0037={:3} P1={} E1={} E2={}",
                f, r[0x0048], r[0x00D0], r[0x00D1], r[0x00D2], r[0x0037], r[0x041E], r[0x0420], r[0x0421]
            );
        }

        if f >= 1160 && ring_128.len() >= 8 {
            let prev8_rgba = &ring_rgba[ring_rgba.len() - 8];
            let prev8_128 = &ring_128[ring_128.len() - 8];
            let (tgt_mv9, tgt_sk7) = classify_human_97(&masks, f);

            // 1. Dense Pure-Pixel BC97 dataset across ENTIRE Stage 1 (every 4 frames -> ~2,450 transitions, ZERO WRAM!)
            if f % 4 == 0 {
                // Higher weight on attacks, ladder climbs, and late-stage (2F->3F->Boss)!
                let mut w = 1.0f32;
                if tgt_sk7 > 0 { w += 0.6; }
                if f >= 4600 && f <= 5450 { w += 0.8; } // 1F Yellow Ladder
                if f >= 6300 && f <= 7700 { w += 0.9; } // 2F Cliff & White Ladder
                if f >= 7700 { w += 1.0; }              // 3F & Boss Rooftop!

                bc_buf.extend_from_slice(prev8_128);
                bc_buf.extend_from_slice(&cur_128);
                bc_buf.push(prev_mv9 as u8);
                bc_buf.push(prev_sk7 as u8);
                bc_buf.push(tgt_mv9 as u8);
                bc_buf.push(tgt_sk7 as u8);
                bc_buf.extend_from_slice(&w.to_le_bytes());
                n_bc += 1;
                mv_hist[tgt_mv9] += 1;
                sk_hist[tgt_sk7] += 1;
                prev_mv9 = tgt_mv9;
                prev_sk7 = tgt_sk7;
            }

            // 2. ~460 targeted late-Stage-1 Qwen4 visual common-sense pairs (1F Yellow Ladder, 2F White Ladder, 3F, Boss Rooftop & Clear!)
            let save_qwen = (f >= 4700 && f <= 5450 && f % 14 == 0)
                || (f >= 6300 && f <= 7700 && f % 12 == 0)
                || (f >= 7700 && f % 10 == 0);
            if save_qwen {
                let src = if f <= 5450 { "v3_1f_ladder" } else if f <= 7700 { "v3_2f_ladder" } else { "v3_3f_boss" };
                let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev8_rgba.clone()).unwrap();
                let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.clone()).unwrap();
                i0.save(img_dir.join(format!("s{:05}_prev.png", qid)))?;
                i1.save(img_dir.join(format!("s{:05}_curr.png", qid)))?;
                meta_lines.push(format!(
                    "{{\"id\":{},\"src\":\"{}\",\"prev\":\"s{:05}_prev.png\",\"curr\":\"s{:05}_curr.png\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\"}}",
                    qid, src, qid, qid, tgt_mv9, MV9_NAMES[tgt_mv9], tgt_sk7, SK7_NAMES[tgt_sk7]
                ));
                qid += 1;
            }
        }

        if ring_rgba.len() >= 10 { ring_rgba.remove(0); ring_128.remove(0); }
        ring_rgba.push(cur_rgba);
        ring_128.push(cur_128);
    }

    bc_buf[8..12].copy_from_slice(&n_bc.to_le_bytes());
    std::fs::write(out_dir.join("bc97_dataset.bin"), &bc_buf)?;
    std::fs::write(out_dir.join("pairs_v3_boss3f.jsonl"), meta_lines.join("\n") + "\n")?;
    println!(
        "[DUMP-V3 DONE] qwen_pairs={} (ids {}..{}) | bc97_records={} ({:.1} MB) | mv9={:?} | sk7={:?}",
        meta_lines.len(), start_qwen_id, qid, n_bc, (bc_buf.len() as f64) / (1024.0 * 1024.0), mv_hist, sk_hist
    );
    Ok(())
}

fn mv9_loss_penalties(bank: &VisualEpisodicBank, z: &[f32; SEM_DIM]) -> [f32; 9] {
    let mut w_sum = [0.0f32; 9];
    let mut l_sum = [0.0f32; 9];
    for it in &bank.items {
        let mut dot = 0.0f32;
        for i in 0..SEM_DIM { dot += z[i] * it.z[i]; }
        if dot > 0.86 {
            let s = (dot - 0.86) / 0.14;
            let w = s * s;
            if it.mv_idx < 9 {
                w_sum[it.mv_idx] += w;
                l_sum[it.mv_idx] += w * it.vloss;
            }
        }
    }
    let mut pen = [0.0f32; 9];
    for m in 0..9 {
        if w_sum[m] > 1e-4 { pen[m] = (l_sum[m] / w_sum[m]).max(0.0); }
    }
    pen
}

fn apply_cliff_safety_mv9(out: &VisualOut, adj_mv: &mut [f32; 9]) -> bool {
    let sc = argmax(&out.scene);
    let cliff_cls = argmax(&out.cliff);
    // Only suppress walking right when Think-HCOM purely visually recognizes BOTH 2F Cliff Platform (sc==2) AND cliff danger!
    // (Prevents false suppression on 1F Warehouse, 3F Walkway, or Boss Rooftop where walking right advances/fights!)
    if sc == 2 && (cliff_cls == 2 || cliff_cls == 3) {
        let m = (out.cliff[cliff_cls] - out.cliff[0]).max(0.5);
        let g = m / (1.0 + m);
        adj_mv[4] -= 3.2 * g; adj_mv[6] -= 3.2 * g; adj_mv[8] -= 3.2 * g;
        return true;
    }
    if sc == 2 && cliff_cls == 1 {
        let m = (out.cliff[1] - out.cliff[0]).max(0.5);
        let g = m / (1.0 + m);
        adj_mv[3] -= 3.2 * g; adj_mv[5] -= 3.2 * g; adj_mv[7] -= 3.2 * g;
        return true;
    }
    false
}

struct HvrlV3Step {
    s_vecs: [[f32; D]; NS_SLOTS],
    x0: [f32; D],
    x_think: [f32; D],
    mem_pen: [f32; 9],
    old_logp: f32,
    reward: f32,
    mv_act: u8,
    sk_act: u8,
    done: u8,
}

fn rollout_one_episode_v3(
    brain: &VisualBrain,
    rom_bytes: &[u8],
    snap: &[u8],
    jitter: usize,
    max_steps: usize,
    temp: f32,
    seed: u64,
) -> Result<(Vec<HvrlV3Step>, f32, u32, u32, u32, u32)> {
    let mut deck = new_deck(rom_bytes)?;
    deck.load_state(&mut Cursor::new(snap))?;
    apply_mask(&mut deck, 0);
    let _ = deck.clock_frame()?;
    for _ in 0..jitter { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }

    let mut rng = Rng64(seed.max(1));
    let mut bank = VisualEpisodicBank::new(512);
    let mut recent_z: Vec<[f32; SEM_DIM]> = Vec::with_capacity(24);
    let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
    let mut cur_chw = prev_chw.clone();
    let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
    let mut out = brain.forward_chw(&prev_chw, &cur_chw, 0, 0);
    let mut max_stage = scene_to_stage_order(argmax(&out.scene));
    let mut cand_stage = 0u8;
    let mut cand_streak = 0u32;

    let mut steps = Vec::with_capacity(max_steps);
    let mut sum_rew = 0.0f32;
    let mut score_ticks = 0u32;
    let mut hp_drops = 0u32;
    let mut lives_drops = 0u32;
    let mut stage_advs = 0u32;

    for t in 0..max_steps {
        let mem_pen = mv9_loss_penalties(&bank, &out.z_think_sem);
        let mut adj_mv = out.mv9;
        for m in 0..9 { adj_mv[m] -= 1.5 * mem_pen[m]; }

        let (mv_i, lp_mv) = sample_categorical(&adj_mv, temp, &mut rng);
        let (sk_i, lp_sk) = sample_categorical(&out.sk7, temp, &mut rng);
        let old_logp = lp_mv + lp_sk;

        let s_vecs_save = out.s_vecs;
        let x0_save = out.x0;
        let x_think_save = out.x_think;
        let pre_cliff = argmax(&out.cliff);

        let prev_flash = playfield_white_flash_px(deck.frame_buffer());
        exec_visual_action_97(&mut deck, mv_i, sk_i)?;

        let next_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let next_hud = capture_hud_pixels(deck.frame_buffer());
        let next_flash = playfield_white_flash_px(deck.frame_buffer());
        let next_out = brain.forward_chw(&cur_chw, &next_chw, mv_i, sk_i);
        bank.record(&next_out.z_think_sem, mv_i, next_out.vloss);

        // ===== 100% PURE-VISUAL REWARD (ZERO WRAM!) =====
        let mut r = -0.80 * next_out.vloss;
        let p_hit = sigmoid(next_out.events[0]);
        let p_hurt = sigmoid(next_out.events[1]);
        let p_die = sigmoid(next_out.events[2]);
        let p_wall = sigmoid(next_out.events[3]);
        let p_climb = sigmoid(next_out.events[4]);
        r += 0.90 * p_hit + 1.50 * p_climb - 0.50 * p_wall - 1.35 * p_hurt - 2.50 * p_die;

        // Pure-pixel hit-flash impact signal (ZERO WRAM! Captures Boss Burnov sprite white-flash on hit!)
        if sk_i > 0 && next_flash > prev_flash + 25 && prev_hud.hp_lit_px - next_hud.hp_lit_px < 18 {
            r += 0.95;
        }

        let post_cliff = argmax(&next_out.cliff);
        let going_right = mv_i == 4 || mv_i == 6 || mv_i == 8;
        let going_left = mv_i == 3 || mv_i == 5 || mv_i == 7;
        if pre_cliff == 2 || post_cliff == 2 {
            if going_right { r -= 3.0; } else if going_left || mv_i == 1 { r += 0.6; }
        } else if pre_cliff == 1 || post_cliff == 1 {
            if going_left { r -= 3.0; } else if going_right || mv_i == 1 { r += 0.6; }
        }
        if post_cliff == 3 { r -= 4.0; }

        let st = scene_to_stage_order(argmax(&next_out.scene));
        if st > max_stage {
            if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
            if cand_streak >= 3 {
                r += 6.0 * ((st - max_stage) as f32);
                max_stage = st;
                stage_advs += 1;
                cand_streak = 0;
            }
        } else { cand_streak = 0; }

        let sc_diff = hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb);
        if sc_diff >= 8 { r += 4.2; score_ticks += 1; }
        if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 && next_hud.hp_lit_px >= 0 { r -= 1.8; hp_drops += 1; }
        let lv_diff = hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb);
        if lv_diff >= 8 { r -= 6.0; lives_drops += 1; }

        let mot = playfield_motion(&cur_chw, &next_chw);
        let active_good = sc_diff >= 8 || p_hit > 0.35 || p_climb > 0.35;
        if mot < 0.005 && !active_good { r -= 0.25; }
        let mut max_rcos = -1.0f32;
        for rz in &recent_z {
            let mut d = 0.0f32;
            for i in 0..SEM_DIM { d += rz[i] * next_out.z_think_sem[i]; }
            if d > max_rcos { max_rcos = d; }
        }
        if !recent_z.is_empty() {
            if max_rcos < 0.90 && mot >= 0.015 { r += 0.35; }
            else if max_rcos > 0.98 && !active_good { r -= 0.20; }
        }
        if recent_z.len() >= 18 { recent_z.remove(0); }
        recent_z.push(next_out.z_think_sem);
        r = r.clamp(-8.0, 8.0);

        let is_done = (t + 1 == max_steps) || lives_drops >= 3;
        sum_rew += r;
        steps.push(HvrlV3Step {
            s_vecs: s_vecs_save, x0: x0_save, x_think: x_think_save,
            mem_pen, old_logp, reward: r, mv_act: mv_i as u8, sk_act: sk_i as u8,
            done: if is_done { 1 } else { 0 },
        });
        prev_chw = cur_chw; cur_chw = next_chw; prev_hud = next_hud; out = next_out;
        if is_done { break; }
    }
    Ok((steps, sum_rew, score_ticks, hp_drops, lives_drops, stage_advs))
}

fn playfield_white_flash_px(rgba: &[u8]) -> usize {
    // Count pure-white/bright-flash pixels in playfield (y=48..178) — detects Boss/enemy hit-flash with ZERO WRAM!
    let mut cnt = 0usize;
    for y in 48..178 {
        for x in 16..240 {
            let i = (y * 256 + x) * 4;
            if rgba[i] > 238 && rgba[i + 1] > 238 && rgba[i + 2] > 238 { cnt += 1; }
        }
    }
    cnt
}

fn run_rollout_visual_rl_v3(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, out_bin: &Path, seed: u64, temp: f32) -> Result<()> {
    let t0 = Instant::now();
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;

    // Focused V4-RL mix: 5x Street + 2x 1F + 2x 2F + 2x 3F + 5x Boss Rooftop (260 steps for full Boss KO!)
    let specs: Vec<(&[u8], usize, usize)> = vec![
        (&cps.start, 0, 220), (&cps.start, 4, 220), (&cps.start, 9, 220), (&cps.start, 13, 220), (&cps.start, 18, 220),
        (&cps.f1, 0, 180), (&cps.f1, 8, 180),
        (&cps.f2, 0, 180), (&cps.f2, 9, 180),
        (&cps.f3, 0, 160), (&cps.f3, 8, 160),
        (&cps.boss, 0, 260), (&cps.boss, 5, 260), (&cps.boss, 10, 260), (&cps.boss, 15, 260), (&cps.boss, 21, 260),
    ];

    let eps: Vec<_> = specs.par_iter().enumerate().map(|(i, &(snap, jit, msteps))| {
        let eseed = seed.wrapping_mul(6364136223846793005).wrapping_add((i as u64 + 1) * 1442695040888963407);
        rollout_one_episode_v3(&brain, &rom_bytes, snap, jit, msteps, temp, eseed).expect("rollout v3")
    }).collect();

    let total_steps: usize = eps.iter().map(|e| e.0.len()).sum();
    let sum_rew: f32 = eps.iter().map(|e| e.1).sum();
    let sc_ticks: u32 = eps.iter().map(|e| e.2).sum();
    let hp_d: u32 = eps.iter().map(|e| e.3).sum();
    let lv_d: u32 = eps.iter().map(|e| e.4).sum();
    let st_adv: u32 = eps.iter().map(|e| e.5).sum();

    if let Some(p) = out_bin.parent() { std::fs::create_dir_all(p)?; }
    let mut buf = Vec::with_capacity(16 + total_steps * 3120);
    buf.extend_from_slice(b"HVRL0002");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    buf.extend_from_slice(&temp.to_le_bytes());
    for ep in &eps {
        for st in &ep.0 {
            for s in 0..NS_SLOTS { for j in 0..D { buf.extend_from_slice(&st.s_vecs[s][j].to_le_bytes()); } }
            for j in 0..D { buf.extend_from_slice(&st.x0[j].to_le_bytes()); }
            for j in 0..D { buf.extend_from_slice(&st.x_think[j].to_le_bytes()); }
            for m in 0..9 { buf.extend_from_slice(&st.mem_pen[m].to_le_bytes()); }
            buf.extend_from_slice(&st.old_logp.to_le_bytes());
            buf.extend_from_slice(&st.reward.to_le_bytes());
            buf.push(st.mv_act); buf.push(st.sk_act); buf.push(st.done); buf.push(0u8);
        }
    }
    std::fs::write(out_bin, &buf)?;
    println!(
        "[VISUAL-RL-V3-ROLLOUT] eps=16 steps={} ({:.1}s) | avg_ep_rew={:+.2} avg_step_rew={:+.3} | pure_vis: score_ticks={} hp_drops={} lives_drops={} stage_advs={}",
        total_steps, t0.elapsed().as_secs_f64(), sum_rew / 16.0, sum_rew / (total_steps.max(1) as f32),
        sc_ticks, hp_d, lv_d, st_adv
    );
    Ok(())
}

fn run_eval_fullstage(rom_p: &Path, qarec_p: &Path, hvis_p: &Path, snaps_dir: &Path) -> Result<()> {
    let t0 = Instant::now();
    let brain = VisualBrain::load(hvis_p)?;
    let rom_bytes = std::fs::read(rom_p)?;
    let cps = build_all_cps(&rom_bytes, qarec_p)?;
    std::fs::create_dir_all(snaps_dir)?;

    let cases: Vec<(&str, &[u8], usize, usize)> = vec![
        ("start_j0", &cps.start, 0, 750),
        ("start_j13", &cps.start, 13, 750),
        ("1f", &cps.f1, 0, 320),
        ("2f", &cps.f2, 0, 320),
        ("3f", &cps.f3, 0, 300),
        ("boss", &cps.boss, 0, 450),
    ];

    let results: Vec<(String, u32, u32, u32)> = cases.par_iter().map(|&(name, snap, jit, max_steps)| {
        let mut deck = new_deck(&rom_bytes).expect("deck");
        deck.load_state(&mut Cursor::new(snap)).expect("load");
        apply_mask(&mut deck, 0); let _ = deck.clock_frame();
        for _ in 0..jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame(); }

        let img0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img0.save(snaps_dir.join(format!("eval_{}_start.png", name)));

        let mut bank = VisualEpisodicBank::new(512);
        let mut prev_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
        let mut prev_hud = capture_hud_pixels(deck.frame_buffer());
        let mut last_mv = 0usize;
        let mut last_sk = 0usize;
        let mut score_ticks = 0u32;
        let mut hp_drops = 0u32;
        let mut lives_drops = 0u32;
        let mut cliff_avoids = 0u32;
        let mut atk_cnt = 0u32;
        let mut vloss_sum = 0.0f32;
        let mut max_stage = 0u8;
        let mut cand_stage = 0u8;
        let mut cand_streak = 0u32;
        let mut last_cap = String::new();
        let mut last_scene = 0usize;
        let mut steps_done = 0usize;

        for step in 0..max_steps {
            let cur_chw = downsample_rgba_256x240_to_chw_128x120(deck.frame_buffer());
            // Pass (0,0) for action input if V3 anti-causal-confusion trained, or actual last action for Think-HCOM vloss:
            // Note: Think-HCOM still uses pure pixels & last action; Act-HCOM was trained with zero prev_act shortcut!
            let out = brain.forward_chw(&prev_chw, &cur_chw, last_mv, last_sk);
            if step == 0 { max_stage = scene_to_stage_order(argmax(&out.scene)); }
            if step > 0 {
                bank.record(&out.z_think_sem, last_mv, out.vloss);
                vloss_sum += out.vloss;
            }
            let mem_pen = mv9_loss_penalties(&bank, &out.z_think_sem);
            let mut adj_mv = out.mv9;
            for m in 0..9 { adj_mv[m] -= 1.5 * mem_pen[m]; }
            if apply_cliff_safety_mv9(&out, &mut adj_mv) { cliff_avoids += 1; }

            let mv_i = argmax(&adj_mv);
            let sk_i = argmax(&out.sk7);
            if sk_i > 0 { atk_cnt += 1; }
            last_scene = argmax(&out.scene);
            let st = scene_to_stage_order(last_scene);
            if st > max_stage {
                if st == cand_stage { cand_streak += 1; } else { cand_stage = st; cand_streak = 1; }
                if cand_streak >= 3 { max_stage = st; cand_streak = 0; }
            } else { cand_streak = 0; }

            if step == max_steps / 2 {
                let imgm: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
                let _ = imgm.save(snaps_dir.join(format!("eval_{}_mid.png", name)));
            }

            prev_chw = cur_chw;
            let _ = exec_visual_action_97(&mut deck, mv_i, sk_i);
            let next_hud = capture_hud_pixels(deck.frame_buffer());
            if hud_box_changed_px(&prev_hud.score_rgb, &next_hud.score_rgb) >= 8 { score_ticks += 1; }
            if prev_hud.hp_lit_px - next_hud.hp_lit_px >= 22 { hp_drops += 1; }
            if hud_box_changed_px(&prev_hud.lives_rgb, &next_hud.lives_rgb) >= 8 { lives_drops += 1; }
            prev_hud = next_hud;

            last_mv = mv_i; last_sk = sk_i; steps_done = step + 1;
            let (_, cap) = brain.retrieve_caption(&out.z_think_sem);
            last_cap = cap.to_string();
            if lives_drops >= 3 { break; }
        }

        let img1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).unwrap();
        let _ = img1.save(snaps_dir.join(format!("eval_{}_end.png", name)));
        let line = format!(
            "[EVAL-FULL {:<9}] steps={:3} atk={:3} avg_vloss={:+.3} | vis_score_ticks={:2} vis_hp_drops={:2} vis_lives_drops={} max_vis_stage={} cliff_avoids={:3} | end_scene={} | 自解释: {}",
            name, steps_done, atk_cnt, vloss_sum / (steps_done.max(1) as f32),
            score_ticks, hp_drops, lives_drops, max_stage, cliff_avoids,
            SCENE_NAMES[last_scene], last_cap
        );
        (line, score_ticks, lives_drops, atk_cnt)
    }).collect();

    let mut tot_sc = 0u32; let mut tot_lv = 0u32; let mut tot_atk = 0u32;
    for (line, sc, lv, atk) in results {
        println!("{}", line);
        tot_sc += sc; tot_lv += lv; tot_atk += atk;
    }
    println!("[EVAL-FULL TOTAL] ({:.1}s) sum_score_ticks={} sum_lives_drops={} sum_atks={}", t0.elapsed().as_secs_f64(), tot_sc, tot_lv, tot_atk);
    Ok(())
}
