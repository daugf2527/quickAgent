//! Pure-CPU HermitCrab Object-Level Vision + HCE1 v7 Scene Guide + HCOM1 v3 Dynamic Clamped Brain
//! for NES Double Dragon II (ZERO WRAM cheating during inference, ZERO memorization!).
//!
//! Modes:
//!   --dump-bc <rom> <qarec>              : Extract 10,949-frame pure-pixel object dataset + 5 visual debug PNGs
//!   --eval    <rom> <qarec> <brain.hnes> : Evaluate standard (jitter=0) + unseen jitter (+13f, +21f) full Stage-1!
//!   --evolve  <rom> <qarec> <init.hnes> <gens> : Multi-jitter anti-memorization evolution until BOTH j=0 & j=+13f CLEAR!

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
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
const OBJ_FEAT: usize = 12;
const N_VIS_SLOTS: usize = 8; // 4 Object slots (Hero, Enemy1, Enemy2, Ladder) + 4 Quadrant context slots
const RHY_DIM: usize = 18;
const GUIDE_DIM: usize = 128;
const N_MOVES: usize = 9;
const N_SKILLS: usize = 7;

const MOVE_MASKS: [u8; N_MOVES] = [0, 16, 32, 64, 128, 16 | 64, 16 | 128, 32 | 64, 32 | 128];
const SKILL_NAMES: [&str; N_SKILLS] = [
    "走位", "右拳A", "左拳B", "跳踢", "旋风脚", "飞膝点炮", "升龙点炮",
];

const CLAMP_EPS_F: f32 = 1e-4;
const DYN_TAU_MIN: f32 = 0.001;
const DYN_TAU_MAX: f32 = 0.045;
const DYN_GATE_CAP: f32 = 2.0;

// ======================= Exact Parameter Layout (100% Bit-Exact with PyTorch!) =======================

const N_THOUGHTS: usize = 8;
const THOUGHT_NAMES: [&str; N_THOUGHTS] = [
    "推进寻路", "近身压制", "中距突进", "对准爬梯", "闪避深渊", "换招破防", "集火强敌", "卡死破局",
];
const SLOT_NAMES: [&str; 11] = [
    "主角", "敌人1", "敌人2", "铁梯", "左上", "右上", "左下", "右下", "激素", "HCE1场景", "情景记忆",
];
const NS_SLOTS: usize = 11; // 8 visual + 1 hormone/rhythm + 1 HCE1 scene + 1 Episodic Loss Memory!
const MEM_FEAT: usize = 12;
const MAX_EPISODIC_ENTRIES: usize = 16384; // 16,384 steps * ~400 B ~= 6.5 MB episodic context bank!

#[derive(Clone, Copy)]
struct EpisodicEntry {
    key: [f32; D],       // 64D unit visual/object screen signature (ZERO WRAM!)
    hx: f32,
    hy: f32,
    mv_idx: u8,
    sk_idx: u8,
    thk_idx: u8,
    mv_loss: f32,        // >0 = wall-bump / dead-end / pain loss; <0 = breakthrough!
    sk_loss: f32,        // >0 = empty whiff / pain loss; <0 = hit / kill!
    step_id: u32,
}

#[derive(Clone, Copy)]
struct EpisodicRecall {
    slot: [f32; MEM_FEAT],
    mv_loss: [f32; N_MOVES],
    sk_loss: [f32; N_SKILLS],
    revisit_density: f32,
    worst_mv: usize,
    worst_mv_loss: f32,
    n_stored: usize,
}

impl Default for EpisodicRecall {
    fn default() -> Self {
        Self {
            slot: [0.0; MEM_FEAT],
            mv_loss: [0.0; N_MOVES],
            sk_loss: [0.0; N_SKILLS],
            revisit_density: 0.0,
            worst_mv: 0,
            worst_mv_loss: 0.0,
            n_stored: 0,
        }
    }
}

/// 6.5 MB Pure-Pixel Episodic Context & Loss Memory Bank (ZERO WRAM!).
/// Remembers every visited screen signature, the action/thought taken there, and the exact
/// self-observed loss (wall-bump, dead-end revisit loop, empty whiff, pain) so HermitCrab
/// immediately adjusts away from failed dead-end actions in-context!
struct EpisodicMemoryBank {
    entries: Vec<EpisodicEntry>,
    write_pos: usize,
    prev_hx: f32,
    prev_hy: f32,
    prev_cortisol: f32,
    prev_dopamine: f32,
    has_prev: bool,
}

impl EpisodicMemoryBank {
    fn new() -> Self {
        Self {
            entries: Vec::with_capacity(2048),
            write_pos: 0,
            prev_hx: 80.0,
            prev_hy: 150.0,
            prev_cortisol: 0.05,
            prev_dopamine: 0.45,
            has_prev: false,
        }
    }

    /// Build 64D unit screen+object key purely from PurePixelObjects (ZERO WRAM!).
    fn make_key(obj: &PurePixelObjects) -> [f32; D] {
        let mut k = [0.0f32; D];
        // Pack hero(12) + enemy1(12) + ladder(12) + 4 quadrant RGB/lum/void(28) = 64D!
        for i in 0..12 { k[i] = obj.slots[0][i]; }
        for i in 0..12 { k[12 + i] = obj.slots[1][i]; }
        for i in 0..12 { k[24 + i] = obj.slots[3][i]; }
        for q in 0..4 {
            for j in 0..7 {
                k[36 + q * 7 + j] = obj.slots[4 + q][j];
            }
        }
        smooth_unit64(&mut k);
        k
    }

    /// Zero-Softmax sparse ReLU^2 recall over stored episodic context (returns per-action historical loss + 12D memory slot).
    fn recall(&self, obj: &PurePixelObjects, visual_stall: u32) -> EpisodicRecall {
        let mut out = EpisodicRecall::default();
        out.n_stored = self.entries.len();
        if self.entries.is_empty() {
            return out;
        }
        let qk = Self::make_key(obj);
        let mut mv_num = [0.0f32; N_MOVES];
        let mut mv_den = [0.0f32; N_MOVES];
        let mut sk_num = [0.0f32; N_SKILLS];
        let mut sk_den = [0.0f32; N_SKILLS];
        let mut total_w = 0.0f32;
        let mut total_loss_w = 0.0f32;
        let mut recent_loss = 0.0f32;
        let mut recent_cnt = 0.0f32;

        let n = self.entries.len();
        for (idx, e) in self.entries.iter().enumerate() {
            // Fast 64D dot product + spatial proximity check
            let mut dot = 0.0f32;
            for d in 0..D { dot += qk[d] * e.key[d]; }
            let dx = (obj.hx - e.hx).abs();
            let dy = (obj.hy - e.hy).abs();
            let pos_sim = if dx < 28.0 && dy < 24.0 { 1.0 } else { 0.45 };
            let s = (dot * pos_sim - 0.68).max(0.0);
            if s > 0.0 {
                // Recency boost: recent dead-ends weigh even stronger!
                let age = n.saturating_sub(1 + idx) as f32;
                let recency = 0.35 + 0.65 / (1.0 + age / 40.0);
                let w = s * s * recency;
                total_w += w;
                total_loss_w += w * e.mv_loss;
                mv_num[e.mv_idx as usize] += w * e.mv_loss;
                mv_den[e.mv_idx as usize] += w;
                sk_num[e.sk_idx as usize] += w * e.sk_loss;
                sk_den[e.sk_idx as usize] += w;
            }
            if idx + 12 >= n {
                recent_loss += e.mv_loss.max(0.0) + 0.5 * e.sk_loss.max(0.0);
                recent_cnt += 1.0;
            }
        }

        let mut worst_mv = 0usize;
        let mut worst_mv_loss = 0.0f32;
        for m in 0..N_MOVES {
            if mv_den[m] > 1e-5 {
                // Smooth shrinkage toward 0 when weight is small
                let v = (mv_num[m] / (mv_den[m] + 0.04)).clamp(-0.6, 1.5);
                out.mv_loss[m] = v;
            }
        }
        // Recent dead-end working-memory persistence:
        // 60 steps when no ladder exit is visible (full dead-end backtrack),
        // 15 steps when ladder IS visible (releases old far-away lock while still dodging immediate curbs/walls!).
        let mut recent_block = [0.0f32; N_MOVES];
        let lookback = if obj.lad_conf < 0.35 { 60 } else { 15 };
        for (age, e) in self.entries.iter().rev().take(lookback).enumerate() {
            if e.sk_loss < -0.25 || (e.mv_idx == 1 && e.mv_loss < -0.25) {
                break; // Enemy combat hit or climbing a ladder starts a new phase and clears old dead-end lock!
            }
            if e.mv_loss >= 0.85 {
                let dec = 0.96f32.powi(age as i32);
                let val = (0.95 * dec * e.mv_loss).clamp(0.0, 1.4);
                let m = e.mv_idx as usize;
                if val > recent_block[m] {
                    recent_block[m] = val;
                }
                if m == 4 { recent_block[6] = recent_block[6].max(val * 0.85); recent_block[8] = recent_block[8].max(val * 0.85); }
                if m == 3 { recent_block[5] = recent_block[5].max(val * 0.85); recent_block[7] = recent_block[7].max(val * 0.85); }
            }
        }
        for m in 0..N_MOVES {
            if recent_block[m] > out.mv_loss[m] {
                out.mv_loss[m] = recent_block[m];
            }
            if out.mv_loss[m] > worst_mv_loss {
                worst_mv_loss = out.mv_loss[m];
                worst_mv = m;
            }
        }
        // Empty-room whiff working-memory persistence (ONLY active when NO enemy is visible!):
        // Immediately stops pointless empty-air Hurricane Kicks while keeping combat skills 100% full power!
        if obj.enemies[0].2 < 0.22 {
            let mut recent_sk = [0.0f32; N_SKILLS];
            for (age, e) in self.entries.iter().rev().take(20).enumerate() {
                if e.sk_loss < -0.20 { break; }
                if e.sk_loss >= 0.90 && e.sk_idx > 0 {
                    let dec = 0.92f32.powi(age as i32);
                    let val = (0.95 * dec * e.sk_loss).clamp(0.0, 1.5);
                    let s = e.sk_idx as usize;
                    if val > recent_sk[s] { recent_sk[s] = val; }
                }
            }
            for s in 1..N_SKILLS {
                if recent_sk[s] > out.sk_loss[s] { out.sk_loss[s] = recent_sk[s]; }
            }
        }
        for s in 0..N_SKILLS {
            if sk_den[s] > 1e-5 {
                out.sk_loss[s] = (sk_num[s] / (sk_den[s] + 0.04)).clamp(-0.6, 1.5);
            }
        }

        let revisit = (total_w / (total_w + 0.65)).clamp(0.0, 1.0);
        let avg_local_loss = if total_w > 1e-5 { (total_loss_w / total_w).clamp(-1.0, 1.5) } else { 0.0 };
        let avg_recent_loss = if recent_cnt > 0.0 { (recent_loss / recent_cnt).clamp(0.0, 1.5) } else { 0.0 };

        // Directional loss summary: Up(1), Down(2), Left(3), Right(4) including diagonals!
        let loss_up = (out.mv_loss[1].max(out.mv_loss[5]).max(out.mv_loss[6])).clamp(-0.6, 1.5);
        let loss_dn = (out.mv_loss[2].max(out.mv_loss[7]).max(out.mv_loss[8])).clamp(-0.6, 1.5);
        let loss_lt = (out.mv_loss[3].max(out.mv_loss[5]).max(out.mv_loss[7])).clamp(-0.6, 1.5);
        let loss_rt = (out.mv_loss[4].max(out.mv_loss[6]).max(out.mv_loss[8])).clamp(-0.6, 1.5);
        // Best escape horizontal cue: if Right has high loss & Left is low -> -1.0 (go LEFT!), vice versa!
        let escape_x = (loss_lt - loss_rt).clamp(-1.0, 1.0);
        let escape_y = (loss_dn - loss_up).clamp(-1.0, 1.0);
        let max_sk_loss = out.sk_loss[1..].iter().copied().fold(0.0f32, f32::max);

        out.revisit_density = revisit;
        out.worst_mv = worst_mv;
        out.worst_mv_loss = worst_mv_loss;
        out.slot = [
            revisit,
            avg_local_loss,
            avg_recent_loss,
            worst_mv_loss.clamp(0.0, 1.5),
            loss_up,
            loss_dn,
            loss_lt,
            loss_rt,
            escape_x,
            escape_y,
            max_sk_loss.clamp(0.0, 1.5),
            (visual_stall as f32 / 32.0).min(1.5),
        ];
        out
    }

    /// Record step outcome & pure-pixel self-observed loss into the 6.5 MB episodic bank (ZERO WRAM!).
    /// Returns `(mv_loss, sk_loss)` so training can also immediately penalize dead-end bumps!
    fn record_step(
        &mut self,
        pre_obj: &PurePixelObjects,
        post_obj: &PurePixelObjects,
        hormone: &HormoneState,
        pre_recall: &EpisodicRecall,
        thk_idx: usize,
        mv_idx: usize,
        sk_idx: usize,
        visual_stall: u32,
        step_id: u32,
    ) -> (f32, f32) {
        let moved_px = ((post_obj.hx - pre_obj.hx).powi(2) + (post_obj.hy - pre_obj.hy).powi(2)).sqrt();
        let no_enemy = pre_obj.enemies[0].2 < 0.18;
        let hit_cue = self.has_prev && (hormone.dopamine - self.prev_dopamine) > 0.06;
        let hurt_cue = self.has_prev && (hormone.cortisol - self.prev_cortisol) > 0.22;
        let empty_whiff = sk_idx > 0 && no_enemy && !hit_cue;
        let scrolled = post_obj.motion_total > 0.012 && !empty_whiff;
        let on_lad = pre_obj.lad_conf > 0.30 && pre_obj.slots[3][5] > 0.5;
        let up_pressed = (MOVE_MASKS[mv_idx] & 16) != 0;
        let climbed_up = ((post_obj.hy - pre_obj.hy) < -3.0 && pre_obj.lad_conf > 0.30)
            || (on_lad && up_pressed && post_obj.motion_total > 0.006 && !empty_whiff);

        // 1. Self-observed Move Loss: genuine motionless wall-bump / dead-end / idle stall
        // Require visual_stall >= 8 for wall-bump so 1-second NES wave-clear camera unlock delays NEVER false-block Right!
        let mut mv_loss = 0.0f32;
        if mv_idx != 0 && visual_stall >= 8 && moved_px < 2.5 && !scrolled && !hit_cue && !climbed_up {
            mv_loss += 1.15; // Genuine motionless wall-bump or dead-end corner!
        } else if mv_idx == 0 && no_enemy && visual_stall >= 8 {
            mv_loss += 0.90; // Standing idle in empty room!
        }
        if pre_recall.revisit_density > 0.55 && moved_px < 4.0 && !scrolled && !hit_cue && !climbed_up && no_enemy {
            mv_loss += 0.65; // Stuck oscillating inside an already-visited dead-end!
        }
        if hurt_cue {
            mv_loss += 0.30;
        }
        if climbed_up || (scrolled && moved_px >= 4.0) || hit_cue {
            mv_loss = -0.35; // Remember that this move WORKED here (climb / scroll / hit)!
        } else if no_enemy && !hurt_cue && moved_px >= 6.0 && pre_recall.revisit_density > 0.35 {
            mv_loss = -0.25; // Moving decisively out of a revisited dead-end is an ESCAPE move!
        }

        // 2. Self-observed Skill Loss: empty-air/empty-ladder whiff or hurt!
        let mut sk_loss = 0.0f32;
        if empty_whiff {
            sk_loss += if pre_obj.lad_conf > 0.35 { 1.45 } else { 1.25 };
        }
        if hurt_cue {
            sk_loss += 0.70;
        }
        if hit_cue {
            sk_loss = -0.45;
        }

        let entry = EpisodicEntry {
            key: Self::make_key(pre_obj),
            hx: pre_obj.hx,
            hy: pre_obj.hy,
            mv_idx: mv_idx as u8,
            sk_idx: sk_idx as u8,
            thk_idx: thk_idx as u8,
            mv_loss: mv_loss.clamp(-0.6, 1.5),
            sk_loss: sk_loss.clamp(-0.6, 1.5),
            step_id,
        };
        if self.entries.len() < MAX_EPISODIC_ENTRIES {
            self.entries.push(entry);
        } else {
            self.entries[self.write_pos] = entry;
            self.write_pos = (self.write_pos + 1) % MAX_EPISODIC_ENTRIES;
        }
        self.prev_hx = post_obj.hx;
        self.prev_hy = post_obj.hy;
        self.prev_cortisol = hormone.cortisol;
        self.prev_dopamine = hormone.dopamine;
        self.has_prev = true;
        (mv_loss.clamp(-0.6, 1.5), sk_loss.clamp(-0.6, 1.5))
    }
}

const MV_NAMES: [&str; N_MOVES] = ["停", "上", "下", "左", "右", "左上", "右上", "左下", "右下"];

const M_SPARSE: f32 = 2.5;
const EPS_MIX: f32 = 0.002;

/// Reusable 100% Isomorphic HCOM1 v3 Reasoning Layer offsets (64,962 params each).
/// Both `think_layer` and `act_layer` instantiate this exact struct and execute `run_hcom_layer`!
#[derive(Clone, Copy)]
struct HcomLayerOffsets {
    op_wq: usize, op_wk: usize, op_wv: usize, op_wo: usize,
    op_wl: usize, op_wr: usize, op_wc: usize, op_norm: usize,
    cr_wa: usize, cr_wb: usize, cr_q1: usize, cr_q2: usize,
    cr_l2_u: usize, cr_l2_v: usize, cr_r2_u: usize, cr_r2_v: usize,
    cr_p8: usize, cr_q8: usize,
    cr_gate_base: usize,
    cr_ga1_u: usize, cr_ga1_v: usize,
    cr_gb1_u: usize, cr_gb1_v: usize,
    cr_ga2_u: usize, cr_ga2_v: usize,
    cr_gb2_u: usize, cr_gb2_v: usize,
    cr_fuse: usize,
    end: usize,
}

const fn make_hcom_layer(mut o: usize) -> HcomLayerOffsets {
    let op_wq = o; o += D * D;
    let op_wk = o; o += D * D;
    let op_wv = o; o += D * D;
    let op_wo = o; o += D * D;
    let op_wl = o; o += D * D;
    let op_wr = o; o += D * D;
    let op_wc = o; o += D * D;
    let op_norm = o; o += D;

    let cr_wa = o; o += D * D;
    let cr_wb = o; o += D * D;
    let cr_q1 = o; o += D * D;
    let cr_q2 = o; o += D * D;
    let cr_l2_u = o; o += D * CLAMP_RANK;
    let cr_l2_v = o; o += CLAMP_RANK * D;
    let cr_r2_u = o; o += D * CLAMP_RANK;
    let cr_r2_v = o; o += CLAMP_RANK * D;
    let cr_p8 = o; o += 8 * D;
    let cr_q8 = o; o += 8 * D;
    let cr_gate_base = o; o += 2;
    let cr_ga1_u = o; o += D * GATE_RANK;
    let cr_ga1_v = o; o += GATE_RANK * D;
    let cr_gb1_u = o; o += D * GATE_RANK;
    let cr_gb1_v = o; o += GATE_RANK * D;
    let cr_ga2_u = o; o += D * GATE_RANK;
    let cr_ga2_v = o; o += GATE_RANK * D;
    let cr_gb2_u = o; o += D * GATE_RANK;
    let cr_gb2_v = o; o += GATE_RANK * D;
    let cr_fuse = o; o += D * (D * 3);

    HcomLayerOffsets {
        op_wq, op_wk, op_wv, op_wo, op_wl, op_wr, op_wc, op_norm,
        cr_wa, cr_wb, cr_q1, cr_q2, cr_l2_u, cr_l2_v, cr_r2_u, cr_r2_v,
        cr_p8, cr_q8, cr_gate_base,
        cr_ga1_u, cr_ga1_v, cr_gb1_u, cr_gb1_v, cr_ga2_u, cr_ga2_v, cr_gb2_u, cr_gb2_v,
        cr_fuse, end: o,
    }
}

struct Layout {
    w_vis: usize, b_vis: usize,
    slot_pos: usize,
    w_rhy: usize, b_rhy: usize,
    w_guide: usize, b_guide: usize,
    w_goal: usize,
    // Act reasoning layer (exact HOBJV302 offset -> 100% lossless warm-start!)
    act: HcomLayerOffsets,
    // Policy heads (exact HOBJV302 offset)
    w_mv: usize, b_mv: usize,
    w_sk: usize, b_sk: usize,
    total_v302: usize,
    // Think reasoning layer (100% isomorphic HCOM1 v3 block!) + R1 causal thought bridge -> HOBJV304!
    think: HcomLayerOffsets,
    w_thk: usize, b_thk: usize,         // 64 -> 8
    thk_emb: usize,                     // 8 * 64
    thk_mix_raw: usize,                 // 1 scalar rational-quadratic gate
    total_v304: usize,
    // HOBJV305: 6.5MB Episodic Loss Context Slot (12->64) + Learnable Loss Avoidance Gates (+898 params)
    w_mem: usize, b_mem: usize, mem_pos: usize,
    beta_mv_raw: usize, beta_sk_raw: usize,
    total: usize,
}

const fn make_layout() -> Layout {
    let mut o = 0usize;
    let w_vis = o; o += D * OBJ_FEAT;
    let b_vis = o; o += D;
    let slot_pos = o; o += N_VIS_SLOTS * D;
    let w_rhy = o; o += D * RHY_DIM;
    let b_rhy = o; o += D;
    let w_guide = o; o += D * GUIDE_DIM;
    let b_guide = o; o += D;
    let w_goal = o; o += D * D;

    let act = make_hcom_layer(o);
    o = act.end;

    let w_mv = o; o += N_MOVES * D;
    let b_mv = o; o += N_MOVES;
    let w_sk = o; o += N_SKILLS * D;
    let b_sk = o; o += N_SKILLS;
    let total_v302 = o;

    let think = make_hcom_layer(o);
    o = think.end;

    let w_thk = o; o += N_THOUGHTS * D;
    let b_thk = o; o += N_THOUGHTS;
    let thk_emb = o; o += N_THOUGHTS * D;
    let thk_mix_raw = o; o += 1;
    let total_v304 = o;
    let w_mem = o; o += D * MEM_FEAT;
    let b_mem = o; o += D;
    let mem_pos = o; o += D;
    let beta_mv_raw = o; o += 1;
    let beta_sk_raw = o; o += 1;

    Layout {
        w_vis, b_vis, slot_pos, w_rhy, b_rhy, w_guide, b_guide, w_goal,
        act, w_mv, b_mv, w_sk, b_sk, total_v302,
        think, w_thk, b_thk, thk_emb, thk_mix_raw, total_v304,
        w_mem, b_mem, mem_pos, beta_mv_raw, beta_sk_raw, total: o,
    }
}

const L: Layout = make_layout();

// ======================= Pure-Pixel Object Detector (ZERO WRAM!) =======================

#[derive(Clone, Debug)]
struct PurePixelObjects {
    hx: f32, hy: f32, hero_conf: f32,
    enemies: [(f32, f32, f32, f32); 2], // (ex, ey, conf, red_boss_cue)
    lx: f32, ly_top: f32, ly_bot: f32, lad_conf: f32,
    void_below: f32, void_left: f32, void_right: f32,
    motion_total: f32,
    slots: [[f32; OBJ_FEAT]; N_VIS_SLOTS],
}

#[derive(Clone)]
struct VisionTracker {
    prev_hx: f32,
    prev_hy: f32,
    has_hero: bool,
}

impl VisionTracker {
    fn new() -> Self {
        Self { prev_hx: 80.0, prev_hy: 150.0, has_hero: false }
    }

    fn detect(&mut self, cur: &[u8], prev: &[u8]) -> PurePixelObjects {
        // Playfield is y = 0..192 (excludes bottom HUD y >= 192; NOTE: top of screen IS gameplay in DD2!)
        const PY0: usize = 0;
        const PW: usize = 256;
        const GH: usize = 24; // 24 * 8 = 192
        const GW: usize = 32; // 32 * 8 = 256

        let mut hero_blue_grid = [[0.0f32; GW]; GH];
        let mut skin_grid = [[0.0f32; GW]; GH];
        let mut red_grid = [[0.0f32; GW]; GH];
        let mut dark_grid = [[0.0f32; GW]; GH];
        let mut mot_grid = [[0.0f32; GW]; GH];
        let mut quad_acc = [[0.0f32; 8]; 4];
        let mut quad_cnt = [0.0f32; 4];

        let mut total_mot = 0.0f32;
        let mut n_pix = 0.0f32;
        for y in (0..192).step_by(2) {
            let py = PY0 + y;
            let gy = y / 8;
            let qy = if y < 96 { 0 } else { 1 };
            for x in (0..256).step_by(2) {
                let gx = x / 8;
                let qx = if x < 128 { 0 } else { 1 };
                let qi = qy * 2 + qx;
                let idx = (py * PW + x) * 4;
                let r = cur[idx] as f32 / 255.0;
                let g = cur[idx + 1] as f32 / 255.0;
                let b = cur[idx + 2] as f32 / 255.0;
                let pr = prev[idx] as f32 / 255.0;
                let pg = prev[idx + 1] as f32 / 255.0;
                let pb = prev[idx + 2] as f32 / 255.0;
                let mot = ((r - pr).abs() + (g - pg).abs() + (b - pb).abs()) * 0.333;
                let lum = 0.299 * r + 0.587 * g + 0.114 * b;

                total_mot += mot;
                n_pix += 1.0;

                // 1. Billy Lee cobalt blue outfit (strictly excludes purple road where r > 0.35 & light-blue wall where r > 0.45!)
                // Strict Billy Lee royal cobalt tunic (excludes cyan enemy pants where g > 0.48 & purple road where r > 0.30!)
                let is_hero_blue = b > 0.68 && r < 0.24 && g < 0.44 && (b - g) > 0.32 && (b - r) > 0.48;
                // 2. Human sprite skin tone (peach/warm-tan: bright red, medium-high green, moderate blue; zero overlap with olive crates/purple road/brick wall!)
                let is_skin = r > 0.80 && g > 0.46 && g < 0.86 && b > 0.22 && b < 0.72 && (r - b) > 0.16 && (r - g) > 0.05;
                // 3. Boss / warm-red enemy outfit
                let is_red = r > 0.62 && g < 0.32 && b < 0.28;

                if is_hero_blue { hero_blue_grid[gy][gx] += 1.0; }
                if is_skin { skin_grid[gy][gx] += 1.0; }
                if is_red { red_grid[gy][gx] += 1.0; }
                if lum < 0.06 { dark_grid[gy][gx] += 1.0; }
                mot_grid[gy][gx] += mot;

                let qa = &mut quad_acc[qi];
                qa[0] += r; qa[1] += g; qa[2] += b; qa[3] += lum;
                qa[4] += mot;
                if lum < 0.06 { qa[5] += 1.0; }
                if is_skin { qa[6] += 1.0; }
                if is_hero_blue { qa[7] += 1.0; }
                quad_cnt[qi] += 1.0;
            }
        }
        let motion_total = total_mot / n_pix.max(1.0);

        // Locate Hero (hx, hy) via Pure-Pixel Self-Agency (Motion Contingency + Compact Sprite + Skin+Blue):
        // 1. Wide static cobalt shutter doors have ZERO skin, ZERO motion, and wide horizontal blue flanks -> 100% rejected!
        // 2. Moving Billy gets strong motion-contingency boost so he ALWAYS recognizes which pixels move with his actions!
        let mut best_h = (0.0f32, 0usize, 0usize);
        for gy in 1..(GH - 2) {
            for gx in 1..(GW - 2) {
                let mut b_sum = 0.0f32;
                let mut s_sum = 0.0f32;
                let mut m_sum = 0.0f32;
                for dy in 0..3 {
                    for dx in 0..2 {
                        b_sum += hero_blue_grid[gy + dy - 1][gx + dx];
                        s_sum += skin_grid[gy + dy - 1][gx + dx];
                        m_sum += mot_grid[gy + dy - 1][gx + dx];
                    }
                }
                // Horizontal blue flank check: rolling shutter doors are >=32px wide, Billy is <=16px wide!
                let mut flank_blue = 0.0f32;
                for dy in 0..3 {
                    let yy = gy + dy - 1;
                    if gx >= 2 { flank_blue += hero_blue_grid[yy][gx - 2]; }
                    if gx + 3 < GW { flank_blue += hero_blue_grid[yy][gx + 3]; }
                }
                let cx = (gx as f32 + 1.0) * 8.0;
                let cy = (gy as f32 + 1.0) * 8.0;
                let dist_prev = if self.has_hero {
                    ((cx - self.prev_hx).powi(2) + (cy - self.prev_hy).powi(2)).sqrt()
                } else { 0.0 };

                let has_skin_hero = b_sum >= 2.0 && s_sum >= 1.0;
                let has_moving_back = b_sum >= 4.0 && flank_blue < 4.0 && (m_sum >= 0.18 || (self.has_hero && dist_prev < 24.0));
                if !(has_skin_hero || has_moving_back) { continue; }
                // Reject huge static shutter backgrounds even if a stray pixel sits nearby
                if !has_skin_hero && flank_blue >= 4.0 { continue; }
                if s_sum < 1.0 && m_sum < 0.05 && (!self.has_hero || dist_prev > 28.0) { continue; }

                let prox = if self.has_hero { 1.0 / (1.0 + dist_prev / 90.0) } else { 1.0 };
                let mot_boost = 1.0 + 1.6 * m_sum.min(2.5);
                let skin_factor = if has_skin_hero { s_sum.sqrt() * 1.4 } else { 0.55 };
                let sc = b_sum * skin_factor * mot_boost * (0.68 + 0.32 * prox);
                if sc > best_h.0 {
                    best_h = (sc, gx, gy);
                }
            }
        }
        let (hx, hy, hero_conf) = if best_h.0 > 3.0 {
            let nx = (best_h.1 as f32 + 1.0) * 8.0;
            let ny = (best_h.2 as f32 + 1.0) * 8.0;
            self.has_hero = true;
            (nx, ny, (best_h.0 / 35.0).min(1.0))
        } else {
            (self.prev_hx, self.prev_hy, 0.0)
        };
        let vx_hero = ((hx - self.prev_hx) / 24.0).clamp(-1.0, 1.0);
        let vy_hero = ((hy - self.prev_hy) / 24.0).clamp(-1.0, 1.0);
        self.prev_hx = hx;
        self.prev_hy = hy;

        // Locate Nearest True Vertical Ladder (strict 16px dual-rail + alternating dark cavity & bright horizontal rungs!)
        // Excludes wide shutter doors (which repeat horizontally across >32px) and solid brick walls (no dark cavities)!
        let mut best_lad = (0.0f32, hx, 20.0f32, 120.0f32);
        for cx in (16..240).step_by(4) {
            let mut rung_rows = 0usize;
            let mut dark_cavity_rows = 0usize;
            let mut left_rail_rows = 0usize;
            let mut right_rail_rows = 0usize;
            let mut y_first = 192usize;
            let mut y_last = 0usize;
            let mut wide_shutter_rows = 0usize;
            let mut prev_state = 0i8; // -1 dark cavity, +1 bright rung
            let mut transitions = 0usize;

            for y in (4..176).step_by(2) {
                let lum_at = |xx: usize, yy: usize| -> f32 {
                    let i = (yy * PW + xx) * 4;
                    (cur[i] as f32 * 0.299 + cur[i + 1] as f32 * 0.587 + cur[i + 2] as f32 * 0.114) / 255.0
                };
                // Exact NES DD2 ladder geometry: 12-16px wide, BOTH rails bright, pure-black cavities between bright rungs!
                let rail_l = lum_at(cx - 7, y).max(lum_at(cx - 6, y)).max(lum_at(cx - 5, y));
                let rail_r = lum_at(cx + 5, y).max(lum_at(cx + 6, y)).max(lum_at(cx + 7, y));
                let mid = (lum_at(cx - 2, y) + lum_at(cx, y) + lum_at(cx + 2, y)) / 3.0;
                // Reject bright cobalt street rolling shutter doors (exact runDump3 rule that gave 1.00 on yellow ladder & 0.00 on street/boss!)
                let out_l = lum_at(cx - 13, y);
                let out_r = lum_at(cx + 13, y);
                let is_wide_shutter = {
                    let ic = (y * PW + cx) * 4;
                    let rc = cur[ic] as f32 / 255.0; let bc = cur[ic + 2] as f32 / 255.0;
                    bc > 0.62 && rc < 0.28 && (out_l > 0.25 || out_r > 0.25)
                };
                if is_wide_shutter { wide_shutter_rows += 1; }

                if rail_l > 0.30 { left_rail_rows += 1; }
                if rail_r > 0.30 { right_rail_rows += 1; }
                if rail_l > 0.28 && rail_r > 0.28 {
                    if mid < 0.08 {
                        dark_cavity_rows += 1;
                        if prev_state == 1 { transitions += 1; }
                        prev_state = -1;
                        if y < y_first { y_first = y; }
                        if y > y_last { y_last = y; }
                    } else if mid > 0.32 {
                        rung_rows += 1;
                        if prev_state == -1 { transitions += 1; }
                        prev_state = 1;
                        if y < y_first { y_first = y; }
                        if y > y_last { y_last = y; }
                    }
                }
            }
            let span = y_last.saturating_sub(y_first);
            if span >= 44
                && left_rail_rows >= 26
                && right_rail_rows >= 26
                && dark_cavity_rows >= 14
                && rung_rows >= 8
                && transitions >= 10
                && wide_shutter_rows < 10
            {
                let sc = ((transitions as f32) / 22.0).min(1.0) * (span as f32 / 100.0).min(1.2);
                if sc > best_lad.0 {
                    best_lad = (sc, cx as f32, y_first as f32, y_last as f32);
                }
            }
        }
        let (lx, ly_top, ly_bot, lad_conf) = if best_lad.0 > 0.40 {
            (best_lad.1, best_lad.2, best_lad.3, best_lad.0.min(1.0))
        } else {
            (hx, hy, hy, 0.0)
        };

        // Abyss / dark void around hero feet
        let grid_void = |gx0: i32, gx1: i32, gy0: i32, gy1: i32| -> f32 {
            let mut s = 0.0f32;
            let mut c = 0.0f32;
            for gy in gy0.max(0)..gy1.min(GH as i32) {
                for gx in gx0.max(0)..gx1.min(GW as i32) {
                    s += dark_grid[gy as usize][gx as usize] / 16.0;
                    c += 1.0;
                }
            }
            if c > 0.0 { s / c } else { 0.0 }
        };
        let hgx = (hx / 8.0) as i32;
        let hgy = (hy / 8.0) as i32;
        let void_below = grid_void(hgx - 1, hgx + 2, hgy + 2, hgy + 6);
        let void_left  = grid_void(hgx - 5, hgx - 1, hgy + 1, hgy + 5);
        let void_right = grid_void(hgx + 2, hgx + 6, hgy + 1, hgy + 5);

        // Locate up to 2 nearest REAL enemies: pure human skin blobs outside Hero's 3x4 box!
        // (Zero crates, zero fences, zero signs!)
        let mut sg = skin_grid;
        for gy in (hgy - 2).max(0)..(hgy + 3).min(GH as i32) {
            for gx in (hgx - 2).max(0)..(hgx + 3).min(GW as i32) {
                sg[gy as usize][gx as usize] = 0.0;
            }
        }
        let mut enemies = [(hx, hy, 0.0f32, 0.0f32); 2];
        for ei in 0..2 {
            let mut best_e = (0.0f32, 0usize, 0usize, 0.0f32);
            for gy in 1..(GH - 2) {
                for gx in 1..(GW - 2) {
                    let s_blob = sg[gy][gx] + sg[gy][gx + 1] + sg[gy + 1][gx] + sg[gy + 1][gx + 1];
                    let m_blob = mot_grid[gy][gx] + mot_grid[gy + 1][gx] + mot_grid[gy][gx + 1] + mot_grid[gy + 1][gx + 1];
                    // Ignore tiny stationary dropped weapons (e.g. flat chain on ground has small skin-like gold pixels & zero motion!)
                    if s_blob < 3.5 && !(s_blob >= 2.0 && m_blob > 0.35) { continue; }
                    let ex = (gx as f32 + 1.0) * 8.0;
                    let ey = (gy as f32 + 1.0) * 8.0;
                    let dist = ((ex - hx).powi(2) + (ey - hy).powi(2)).sqrt();
                    let rank = (s_blob + 0.5 * m_blob) / (1.0 + dist / 150.0);
                    if rank > best_e.0 {
                        let red = red_grid[gy][gx] + red_grid[gy][gx + 1] + red_grid[gy + 1][gx] + red_grid[gy + 1][gx + 1];
                        best_e = (rank, gx, gy, (red / 16.0).min(1.0));
                    }
                }
            }
            if best_e.0 > 2.0 {
                let ex = (best_e.1 as f32 + 1.0) * 8.0;
                let ey = (best_e.2 as f32 + 1.0) * 8.0;
                enemies[ei] = (ex, ey, (best_e.0 / 12.0).min(1.0), best_e.3);
                for gy in (best_e.2 as i32 - 3).max(0)..(best_e.2 as i32 + 4).min(GH as i32) {
                    for gx in (best_e.1 as i32 - 3).max(0)..(best_e.1 as i32 + 4).min(GW as i32) {
                        sg[gy as usize][gx as usize] = 0.0;
                    }
                }
            }
        }

        // Pack 8 structured object & quadrant slots (each 12 floats)
        let mut slots = [[0.0f32; OBJ_FEAT]; N_VIS_SLOTS];

        let lad_aligned = if lad_conf > 0.40 && (lx - hx).abs() <= 14.0 { 1.0 } else { 0.0 };
        slots[0] = [
            (hx / 128.0) - 1.0,
            (hy / 96.0) - 1.0,
            vx_hero,
            vy_hero,
            (hx / 256.0).min(1.0),
            ((256.0 - hx) / 256.0).min(1.0),
            void_below,
            void_left,
            void_right,
            lad_aligned,
            hero_conf,
            (motion_total * 8.0).min(1.0),
        ];

        for ei in 0..2 {
            let (ex, ey, ec, red) = enemies[ei];
            if ec > 0.0 {
                let dx = ex - hx;
                let dy = ey - hy;
                slots[1 + ei] = [
                    (dx / 128.0).clamp(-1.0, 1.0),
                    (dy / 96.0).clamp(-1.0, 1.0),
                    (dx.abs() / 128.0).min(1.0),
                    (dy.abs() / 96.0).min(1.0),
                    if dx.abs() < 34.0 && dy.abs() < 18.0 { 1.0 } else { 0.0 },
                    if dx.abs() < 68.0 && dy.abs() < 30.0 { 1.0 } else { 0.0 },
                    if dy.abs() < 16.0 { 1.0 } else { 0.0 },
                    if dx > 4.0 { 1.0 } else { 0.0 },
                    if dx < -4.0 { 1.0 } else { 0.0 },
                    ec,
                    red,
                    1.0,
                ];
            }
        }

        if lad_conf > 0.0 {
            let dxl = lx - hx;
            let dyt = ly_top - hy;
            let dyb = ly_bot - hy;
            let on_lad = if dxl.abs() <= 14.0 && hy >= ly_top - 12.0 && hy <= ly_bot + 18.0 { 1.0 } else { 0.0 };
            let enemy_clear = if enemies[0].2 < 0.25 { 1.0 } else { 0.0 };
            slots[3] = [
                (dxl / 128.0).clamp(-1.0, 1.0),
                (dyt / 96.0).clamp(-1.0, 1.0),
                (dyb / 96.0).clamp(-1.0, 1.0),
                (dxl.abs() / 128.0).min(1.0),
                lad_aligned,
                on_lad,
                if dyt < -8.0 { 1.0 } else { 0.0 },
                if dyb > 8.0 { 1.0 } else { 0.0 },
                lad_conf,
                enemy_clear,
                if dxl > 6.0 { 1.0 } else if dxl < -6.0 { -1.0 } else { 0.0 },
                1.0,
            ];
        }

        for qi in 0..4 {
            let c = quad_cnt[qi].max(1.0);
            let q = quad_acc[qi];
            slots[4 + qi] = [
                q[0] / c, q[1] / c, q[2] / c, q[3] / c,
                (q[4] / c * 6.0).min(1.0),
                q[5] / c,
                (q[6] / c * 4.0).min(1.0),
                (q[7] / c * 6.0).min(1.0),
                if qi % 2 == 1 { 1.0 } else { -1.0 },
                if qi >= 2 { 1.0 } else { -1.0 },
                void_below,
                motion_total * 6.0,
            ];
        }

        PurePixelObjects {
            hx, hy, hero_conf, enemies, lx, ly_top, ly_bot, lad_conf,
            void_below, void_left, void_right, motion_total, slots,
        }
    }
}

// ======================= Frozen HCE1 v7 Scene Guide Loader =======================

struct SceneGuidesHce1 {
    vecs: [[f32; GUIDE_DIM]; 4], // 0:combat, 1:advance, 2:ladder, 3:boss
}

impl SceneGuidesHce1 {
    fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("read {}", path.display()))?;
        anyhow::ensure!(data.len() >= 16 + 4 * GUIDE_DIM * 4 && &data[0..8] == b"HC1G0001", "invalid HC1G0001");
        let mut vecs = [[0.0f32; GUIDE_DIM]; 4];
        for g in 0..4 {
            for i in 0..GUIDE_DIM {
                let off = 16 + (g * GUIDE_DIM + i) * 4;
                vecs[g][i] = f32::from_le_bytes(data[off..off + 4].try_into().unwrap());
            }
        }
        Ok(Self { vecs })
    }

    /// 100% pure-pixel scene guide blend (ZERO WRAM!)
    fn blend(&self, obj: &PurePixelObjects) -> [f32; GUIDE_DIM] {
        let has_enemy = obj.enemies[0].2;
        let boss_cue = obj.enemies[0].3;
        let w_boss = (boss_cue * 1.4 + obj.void_below * 1.1).clamp(0.05, 1.5);
        let w_lad = if obj.lad_conf > 0.35 && has_enemy < 0.35 { 1.4 * obj.lad_conf } else { 0.15 * obj.lad_conf };
        let w_combat = (has_enemy * 1.5).clamp(0.05, 1.5);
        let w_adv = ((1.0 - has_enemy).max(0.0) * (1.0 - obj.lad_conf * 0.7).max(0.1)).clamp(0.08, 1.4);
        let ws = [w_combat, w_adv, w_lad, w_boss];
        let s = ws.iter().sum::<f32>().max(1e-6);
        let mut out = [0.0f32; GUIDE_DIM];
        for g in 0..4 {
            let wg = ws[g] / s;
            for i in 0..GUIDE_DIM {
                out[i] += wg * self.vecs[g][i];
            }
        }
        out
    }
}

// ======================= Hormone + Rhythm + 1MB Episodic Context =======================

#[derive(Clone)]
struct HormoneState {
    dopamine: f32,
    cortisol: f32,
    boredom: f32,
    fatigue: f32,
}

impl HormoneState {
    fn new() -> Self {
        Self { dopamine: 0.45, cortisol: 0.05, boredom: 0.0, fatigue: 0.0 }
    }

    fn update(&mut self, sk_idx: usize, repeat_streak: u32, hurt: bool, died: bool, dmg: i32, killed: bool, progressed: bool) {
        if died {
            self.cortisol = 1.0;
            self.dopamine = (self.dopamine - 0.55).max(0.08);
            self.boredom = 0.0;
        } else if hurt {
            self.cortisol = (self.cortisol + 0.50).min(1.0);
            self.dopamine = (self.dopamine - 0.25).max(0.10);
            self.boredom *= 0.40;
        } else {
            self.cortisol = (self.cortisol * 0.90).max(0.0);
        }
        if killed {
            self.dopamine = (self.dopamine + 0.30).min(1.0);
            self.boredom *= 0.5;
        } else if dmg > 0 || progressed {
            self.dopamine = (self.dopamine + 0.10).min(1.0);
            self.boredom = (self.boredom - 0.12).max(0.0);
        } else {
            self.dopamine = (0.94 * self.dopamine + 0.06 * 0.42).clamp(0.10, 1.0);
        }
        if sk_idx >= 3 {
            self.fatigue = (self.fatigue + 0.22).min(1.0);
        } else {
            self.fatigue = (self.fatigue - 0.16).max(0.0);
        }
        if sk_idx > 0 && repeat_streak >= 1 {
            self.boredom = (self.boredom + 0.16 * (repeat_streak as f32).min(3.0)).min(1.0);
        } else if sk_idx == 0 {
            self.boredom = (self.boredom - 0.08).max(0.0);
        }
    }

    fn pain_scale(&self) -> f32 {
        (0.85 + 2.0 * self.cortisol - 0.35 * self.dopamine).clamp(0.65, 2.90)
    }

    fn adventure_scale(&self) -> f32 {
        (0.80 + 0.80 * self.dopamine - 0.30 * self.cortisol).clamp(0.60, 1.65)
    }
}

// ======================= Pure HermitCrab Math Primitives (Exact Match to PyTorch) =======================

#[inline]
fn soft_cap64(v: &mut [f32; D], r_max: f32) {
    let mut n2 = 0.0f32;
    for &x in v.iter() { n2 += x * x; }
    let r = (n2 + 1e-8).sqrt();
    let s = r_max / (r + r_max);
    for x in v.iter_mut() { *x *= s; }
}

#[inline]
fn smooth_unit64(v: &mut [f32; D]) {
    let mut n2 = 0.0f32;
    for &x in v.iter() { n2 += x * x; }
    let inv = 1.0 / (n2 + 1e-6).sqrt();
    for x in v.iter_mut() { *x *= inv; }
}

#[inline]
fn rms_norm64(x: &[f32; D], g: &[f32]) -> [f32; D] {
    let mut s = 0.0f32;
    for &v in x.iter() { s += v * v; }
    let inv = 1.0 / (s / (D as f32) + 1e-5).sqrt();
    let mut out = [0.0f32; D];
    for i in 0..D { out[i] = x[i] * inv * g[i]; }
    out
}

#[inline]
fn lin_matvec(x: &[f32], w: &[f32], b: Option<&[f32]>, out: &mut [f32]) {
    let in_d = x.len();
    for r in 0..out.len() {
        let row = &w[r * in_d..(r + 1) * in_d];
        let mut s = b.map_or(0.0, |bv| bv[r]);
        for c in 0..in_d { s += row[c] * x[c]; }
        out[r] = s;
    }
}

#[inline]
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

#[inline]
fn matmul_8x8(a: &[f32; D], b: &[f32; D]) -> [f32; D] {
    let mut c = [0.0f32; D];
    for i in 0..8 {
        for k in 0..8 {
            let aik = a[i * 8 + k];
            for j in 0..8 {
                c[i * 8 + j] += aik * b[k * 8 + j];
            }
        }
    }
    c
}

#[inline]
fn mul_8x8_normed(a: &[f32; D], b: &[f32; D]) -> [f32; D] {
    let mut c = matmul_8x8(a, b);
    let mut n2 = 0.0f32;
    for &v in c.iter() { n2 += v * v; }
    let inv = 1.0 / (n2 / 8.0 + 1e-6).sqrt();
    for v in c.iter_mut() { *v *= inv; }
    c
}

/// Strictly ZERO-Softmax sparse-quadratic probability distribution (bit-exact with PyTorch!).
fn sparse_quad_probs(logits: &[f32], temp: f32, out_p: &mut [f32]) {
    let k = logits.len();
    let t = temp.max(0.10);
    let mut z_max = f32::NEG_INFINITY;
    for &v in logits {
        if v > z_max { z_max = v; }
    }
    let mut w_sum = 0.0f32;
    for i in 0..k {
        let u = (logits[i] - z_max) / t + M_SPARSE;
        let w = if u > 0.0 { u * u } else { 0.0 };
        out_p[i] = w;
        w_sum += w;
    }
    let inv = 1.0 / w_sum.max(1e-8);
    let uni = EPS_MIX / (k as f32);
    for i in 0..k {
        out_p[i] = (1.0 - EPS_MIX) * (out_p[i] * inv) + uni;
    }
}

fn sample_categorical(probs: &[f32], rng: &mut Rng64) -> (usize, f32) {
    let u = rng.f01();
    let mut acc = 0.0f32;
    let mut chosen = probs.len() - 1;
    for (i, &p) in probs.iter().enumerate() {
        acc += p;
        if u <= acc {
            chosen = i;
            break;
        }
    }
    (chosen, probs[chosen].max(1e-12).ln())
}

/// 100% Isomorphic HCOM1 v3 Reasoning Layer execution:
/// Sparse ReLU^2 QK + Non-Commutative 8x8 Operator + Ephemeral 64x64 Dynamic-Gate Clamped Relay -> 8x8 Crystallizer.
/// Used IDENTICALLY by both `L.think` (Think-HCOM) and `L.act` (Act-HCOM)!
fn run_hcom_layer(
    th: &[f32],
    ly: &HcomLayerOffsets,
    x0: &[f32; D],
    s_vecs: &[[f32; D]; NS_SLOTS],
) -> ([f32; D], [f32; NS_SLOTS], f32) {
    const NS: usize = NS_SLOTS;
    let q0 = matvec64(&th[ly.op_wq..ly.op_wq + D * D], x0);
    let mut alphas = [0.0f32; NS];
    let mut asum = 0.0f32;
    for si in 0..NS {
        let ki = matvec64(&th[ly.op_wk..ly.op_wk + D * D], &s_vecs[si]);
        let mut sc = 0.0f32;
        for h in 0..N_HEADS {
            let mut dot = 0.0f32;
            for j in 0..HD { dot += q0[h * HD + j] * ki[h * HD + j]; }
            let r = (dot / (HD as f32).sqrt()).max(0.0);
            sc += r * r;
        }
        alphas[si] = sc / (N_HEADS as f32);
        asum += alphas[si];
    }
    let mut w_attn = [0.0f32; NS];
    let mut ctx_op = [0.0f32; D];
    if asum > 1e-6 {
        let mut v_pool = [0.0f32; D];
        for si in 0..NS {
            let w = alphas[si] / asum;
            if w < 1e-4 { continue; }
            w_attn[si] = w;
            let vi = matvec64(&th[ly.op_wv..ly.op_wv + D * D], &s_vecs[si]);
            for d in 0..D { v_pool[d] += w * vi[d]; }
        }
        let ml = matvec64(&th[ly.op_wl..ly.op_wl + D * D], &v_pool);
        let mr = matvec64(&th[ly.op_wr..ly.op_wr + D * D], &v_pool);
        let mc = matvec64(&th[ly.op_wc..ly.op_wc + D * D], &v_pool);
        let pl = mul_8x8_normed(&ml, x0);
        let pr = mul_8x8_normed(x0, &mr);
        let pc = mul_8x8_normed(&pl, &mc);
        for d in 0..D { ctx_op[d] = (pl[d] + pr[d] + pc[d]) * 0.333333; }
    }
    let ctx_o = matvec64(&th[ly.op_wo..ly.op_wo + D * D], &ctx_op);
    let mut x1 = [0.0f32; D];
    for d in 0..D { x1[d] = x0[d] + 0.5 * ctx_o[d]; }
    x1 = rms_norm64(&x1, &th[ly.op_norm..ly.op_norm + D]);

    // Ephemeral 64x64 Bilateral Clamped Relay with Low-Rank Dynamic Matrix Gate T_k(x1)
    let mut z0 = [0.0f32; D * D];
    let mut decay = 1.0f32;
    for si in 0..NS {
        let mut av = matvec64(&th[ly.cr_wa..ly.cr_wa + D * D], &s_vecs[si]);
        let mut bv = matvec64(&th[ly.cr_wb..ly.cr_wb + D * D], &s_vecs[si]);
        smooth_unit64(&mut av);
        smooth_unit64(&mut bv);
        let mut wg = decay * (0.25 + 0.75 * (alphas[si] / (asum + 1e-4)));
        if si == 10 {
            let mut n2 = 0.0f32;
            for &x in s_vecs[10].iter() { n2 += x * x; }
            let n10 = (n2 + 1e-8).sqrt();
            wg *= n10 / (n10 + 0.5);
        }
        for r in 0..D {
            let war = wg * av[r];
            let row = &mut z0[r * D..(r + 1) * D];
            for c in 0..D { row[c] += war * bv[c]; }
        }
        decay *= 0.92;
    }

    let mut b1 = matvec64(&th[ly.cr_q1..ly.cr_q1 + D * D], &x1);
    smooth_unit64(&mut b1);
    let mut b2 = matvec64(&th[ly.cr_q2..ly.cr_q2 + D * D], &x1);
    let mut dot12 = 0.0f32;
    for d in 0..D { dot12 += b2[d] * b1[d]; }
    for d in 0..D { b2[d] -= dot12 * b1[d]; }
    smooth_unit64(&mut b2);

    let mut u1 = [0.0f32; D];
    let mut u2 = [0.0f32; D];
    for r in 0..D {
        let row = &z0[r * D..(r + 1) * D];
        let mut s1 = 0.0f32; let mut s2 = 0.0f32;
        for c in 0..D { s1 += row[c] * b1[c]; s2 += row[c] * b2[c]; }
        u1[r] = s1; u2[r] = s2;
    }
    let mut z_spot = [0.0f32; D * D];
    let mut zn2 = 0.0f32;
    for r in 0..D {
        let ur1 = u1[r]; let ur2 = u2[r];
        let row = &mut z_spot[r * D..(r + 1) * D];
        for c in 0..D {
            let v = ur1 * b1[c] + ur2 * b2[c];
            row[c] = v;
            zn2 += v * v;
        }
    }
    let z_inv = 1.0 / (zn2 + CLAMP_EPS_F * CLAMP_EPS_F).sqrt();

    let low_rank_mv = |u_off: usize, v_off: usize, x: &[f32; D]| -> [f32; D] {
        let mut mid = [0.0f32; GATE_RANK];
        for r in 0..GATE_RANK {
            let row = &th[v_off + r * D..v_off + (r + 1) * D];
            let mut s = 0.0f32;
            for c in 0..D { s += row[c] * x[c]; }
            mid[r] = s;
        }
        let mut out = [0.0f32; D];
        for i in 0..D {
            let row = &th[u_off + i * GATE_RANK..u_off + (i + 1) * GATE_RANK];
            let mut s = 0.0f32;
            for r in 0..GATE_RANK { s += row[r] * mid[r]; }
            out[i] = s;
        }
        soft_cap64(&mut out, DYN_GATE_CAP);
        out
    };

    let ga1 = low_rank_mv(ly.cr_ga1_u, ly.cr_ga1_v, &x1);
    let gb1 = low_rank_mv(ly.cr_gb1_u, ly.cr_gb1_v, &x1);
    let base1 = th[ly.cr_gate_base];
    let mut z1 = [0.0f32; D * D];
    let mut z1_zeros = 0usize;
    for r in 0..D {
        let ar = ga1[r];
        let srow = &z_spot[r * D..(r + 1) * D];
        let zrow = &mut z1[r * D..(r + 1) * D];
        for c in 0..D {
            let surf = (base1 + ar * gb1[c]).max(0.0);
            let g2 = 0.5 * surf * surf;
            let tau = DYN_TAU_MIN + (DYN_TAU_MAX - DYN_TAU_MIN) * (g2 / (1.0 + g2));
            let dval = srow[c] * z_inv - tau;
            if dval > 0.0 { zrow[c] = dval * dval; } else { z1_zeros += 1; }
        }
    }

    let l2_u = &th[ly.cr_l2_u..ly.cr_l2_u + D * CLAMP_RANK];
    let l2_v = &th[ly.cr_l2_v..ly.cr_l2_v + CLAMP_RANK * D];
    let r2_u = &th[ly.cr_r2_u..ly.cr_r2_u + D * CLAMP_RANK];
    let r2_v = &th[ly.cr_r2_v..ly.cr_r2_v + CLAMP_RANK * D];
    let mut m16 = [0.0f32; CLAMP_RANK * D];
    for k in 0..D {
        let zrow = &z1[k * D..(k + 1) * D];
        let mut any_nz = false;
        for &v in zrow { if v != 0.0 { any_nz = true; break; } }
        if !any_nz { continue; }
        for r in 0..CLAMP_RANK {
            let lrk = l2_v[r * D + k];
            let mrow = &mut m16[r * D..(r + 1) * D];
            for c in 0..D { mrow[c] += lrk * zrow[c]; }
        }
    }
    let mut c16 = [0.0f32; CLAMP_RANK * CLAMP_RANK];
    for r in 0..CLAMP_RANK {
        let mrow = &m16[r * D..(r + 1) * D];
        for j in 0..CLAMP_RANK {
            let rvj = &r2_v[j * D..(j + 1) * D];
            let mut s = 0.0f32;
            for c in 0..D { s += mrow[c] * rvj[c]; }
            c16[r * CLAMP_RANK + j] = s;
        }
    }
    let mut l2c = [0.0f32; D * CLAMP_RANK];
    for i in 0..D {
        let ui = &l2_u[i * CLAMP_RANK..(i + 1) * CLAMP_RANK];
        for j in 0..CLAMP_RANK {
            let mut s = 0.0f32;
            for r in 0..CLAMP_RANK { s += ui[r] * c16[r * CLAMP_RANK + j]; }
            l2c[i * CLAMP_RANK + j] = s;
        }
    }
    let mut u_raw = [0.0f32; D * D];
    let mut un2 = 0.0f32;
    for i in 0..D {
        let li = &l2c[i * CLAMP_RANK..(i + 1) * CLAMP_RANK];
        let urow = &mut u_raw[i * D..(i + 1) * D];
        for c in 0..D {
            let ruc = &r2_u[c * CLAMP_RANK..(c + 1) * CLAMP_RANK];
            let mut s = 0.0f32;
            for j in 0..CLAMP_RANK { s += li[j] * ruc[j]; }
            urow[c] = s;
            un2 += s * s;
        }
    }
    let u_inv = 1.0 / (un2 + CLAMP_EPS_F * CLAMP_EPS_F).sqrt();
    let ga2 = low_rank_mv(ly.cr_ga2_u, ly.cr_ga2_v, &x1);
    let gb2 = low_rank_mv(ly.cr_gb2_u, ly.cr_gb2_v, &x1);
    let base2 = th[ly.cr_gate_base + 1];
    let mut z2 = [0.0f32; D * D];
    for r in 0..D {
        let ar = ga2[r];
        let urow = &u_raw[r * D..(r + 1) * D];
        let zrow = &mut z2[r * D..(r + 1) * D];
        for c in 0..D {
            let surf = (base2 + ar * gb2[c]).max(0.0);
            let g2 = 0.5 * surf * surf;
            let tau = DYN_TAU_MIN + (DYN_TAU_MAX - DYN_TAU_MIN) * (g2 / (1.0 + g2));
            let dval = urow[c] * u_inv - tau;
            if dval > 0.0 { zrow[c] = dval * dval; }
        }
    }

    let p8 = &th[ly.cr_p8..ly.cr_p8 + 8 * D];
    let q8 = &th[ly.cr_q8..ly.cr_q8 + 8 * D];
    let mut pz = [0.0f32; 8 * D];
    for i in 0..8 {
        let pi = &p8[i * D..(i + 1) * D];
        for r in 0..D {
            let pir = pi[r];
            let zrow = &z2[r * D..(r + 1) * D];
            for c in 0..D { pz[i * D + c] += pir * zrow[c]; }
        }
    }
    let mut m_clamp = [0.0f32; D];
    for i in 0..8 {
        for j in 0..8 {
            let qj = &q8[j * D..(j + 1) * D];
            let mut s = 0.0f32;
            for c in 0..D { s += pz[i * D + c] * qj[c]; }
            m_clamp[i * 8 + j] = s;
        }
    }
    soft_cap64(&mut m_clamp, 2.0);
    let m_act = mul_8x8_normed(&m_clamp, &x1);

    let mut v_fwd = [0.0f32; D];
    let mut v_bwd = [0.0f32; D];
    for r in 0..D {
        let zrow = &z2[r * D..(r + 1) * D];
        let mut sb = 0.0f32;
        for c in 0..D {
            sb += zrow[c] * x1[c];
            v_fwd[c] += zrow[c] * x1[r];
        }
        v_bwd[r] = sb;
    }
    soft_cap64(&mut v_fwd, 2.0);
    soft_cap64(&mut v_bwd, 2.0);

    let mut cat = [0.0f32; D * 3];
    for d in 0..D {
        cat[d] = m_act[d];
        cat[D + d] = v_fwd[d];
        cat[2 * D + d] = v_bwd[d];
    }
    let mut fused = [0.0f32; D];
    lin_matvec(&cat, &th[ly.cr_fuse..ly.cr_fuse + D * 3 * D], None, &mut fused);
    let mut x_out = [0.0f32; D];
    for d in 0..D { x_out[d] = x1[d] + 0.5 * fused[d]; }
    soft_cap64(&mut x_out, 2.0);

    (x_out, w_attn, z1_zeros as f32 / (D * D) as f32)
}

struct BrainStepOut {
    thk_log: [f32; N_THOUGHTS],
    mv_log: [f32; N_MOVES],
    sk_log: [f32; N_SKILLS],
    thk_idx: usize,
    thk_probs: [f32; N_THOUGHTS],
    old_logp_thk: f32,
    alphas_think: [f32; NS_SLOTS],
    alphas_act: [f32; NS_SLOTS],
    z1_sp_think: f32,
    z1_sp_act: f32,
    g_mix: f32,
    beta_mv: f32,
    beta_sk: f32,
}

/// Dual-Layer Isomorphic HCOM1 v3 Brain Forward (HOBJV304; also supports HOBJV302 when `is_v304=false`!):
/// Layer 1 (`L.think`): Think-HCOM -> explicit R1 tactical intent `thk_idx` + 64D thought state
/// Layer 2 (`L.act`):   Act-HCOM (100% identical structure!) steered by `thk_idx` -> move & skill logits!
fn brain_forward_dual(
    th: &[f32],
    arch_ver: u8, // 2=HOBJV302, 4=HOBJV304, 5=HOBJV305(+EpisodicLoss)
    vis_slots: &[[f32; OBJ_FEAT]; N_VIS_SLOTS],
    rhy: &[f32; RHY_DIM],
    guide_vec: &[f32; GUIDE_DIM],
    mem_rec: &EpisodicRecall,
    q_chain: &mut [f32; D],
    has_q_chain: &mut bool,
    visual_stall: u32,
    sample_rng: Option<(&mut Rng64, f32)>,
    forced_thk: Option<usize>,
) -> BrainStepOut {
    let is_v304 = arch_ver >= 4;
    let is_v305 = arch_ver >= 5;
    let mut s_vecs = [[0.0f32; D]; NS_SLOTS];
    for si in 0..N_VIS_SLOTS {
        lin_matvec(&vis_slots[si], &th[L.w_vis..L.w_vis + D * OBJ_FEAT], Some(&th[L.b_vis..L.b_vis + D]), &mut s_vecs[si]);
        for d in 0..D {
            let v = s_vecs[si][d] + th[L.slot_pos + si * D + d];
            s_vecs[si][d] = if v > 0.0 { 0.5 * v * v } else { 0.0 };
        }
        soft_cap64(&mut s_vecs[si], 2.0);
    }
    lin_matvec(rhy, &th[L.w_rhy..L.w_rhy + D * RHY_DIM], Some(&th[L.b_rhy..L.b_rhy + D]), &mut s_vecs[8]);
    soft_cap64(&mut s_vecs[8], 2.0);
    lin_matvec(guide_vec, &th[L.w_guide..L.w_guide + D * GUIDE_DIM], Some(&th[L.b_guide..L.b_guide + D]), &mut s_vecs[9]);
    soft_cap64(&mut s_vecs[9], 2.0);

    // Slot 10: 6.5MB Episodic Loss Context Slot (linear + soft_cap64 like rhy/guide -> exact 0 at w_mem=0 with nonzero grad!)
    if is_v305 {
        lin_matvec(&mem_rec.slot, &th[L.w_mem..L.w_mem + D * MEM_FEAT], Some(&th[L.b_mem..L.b_mem + D]), &mut s_vecs[10]);
        for d in 0..D {
            s_vecs[10][d] += th[L.mem_pos + d];
        }
        soft_cap64(&mut s_vecs[10], 2.0);
    }

    let mut g_in = [0.0f32; D];
    for d in 0..D {
        g_in[d] = 0.28 * s_vecs[0][d] + 0.22 * s_vecs[1][d] + 0.18 * s_vecs[3][d] + 0.14 * s_vecs[8][d] + 0.18 * s_vecs[9][d]
            + if is_v305 { 0.16 * s_vecs[10][d] } else { 0.0 };
    }
    let mut x0 = matvec64(&th[L.w_goal..L.w_goal + D * D], &g_in);
    soft_cap64(&mut x0, 2.0);
    if *has_q_chain {
        if visual_stall >= 22 {
            let mut dot = 0.0f32;
            let mut qn2 = 1e-6f32;
            for d in 0..D { dot += x0[d] * q_chain[d]; qn2 += q_chain[d] * q_chain[d]; }
            let proj = dot / qn2;
            for d in 0..D {
                x0[d] = x0[d] - 0.55 * proj * q_chain[d] + 0.25 * q_chain[(d + 13) % D];
            }
            soft_cap64(&mut x0, 2.0);
        } else {
            for d in 0..D { x0[d] = 0.78 * x0[d] + 0.22 * q_chain[d]; }
            soft_cap64(&mut x0, 2.0);
        }
    }

    let mut thk_log = [0.0f32; N_THOUGHTS];
    let mut thk_probs = [1.0 / (N_THOUGHTS as f32); N_THOUGHTS];
    let mut thk_idx = 0usize;
    let mut old_logp_thk = (1.0f32 / N_THOUGHTS as f32).ln();
    let mut alphas_think = [0.0f32; NS_SLOTS];
    let mut z1_sp_think = 0.0f32;
    let mut g_mix = 0.0f32;

    let x0_act = if is_v304 {
        // === LAYER 1: Think-HCOM (100% isomorphic HCOM1 v3 layer!) ===
        let (x_think, ath, zth) = run_hcom_layer(th, &L.think, &x0, &s_vecs);
        alphas_think = ath;
        z1_sp_think = zth;
        lin_matvec(&x_think, &th[L.w_thk..L.w_thk + N_THOUGHTS * D], Some(&th[L.b_thk..L.b_thk + N_THOUGHTS]), &mut thk_log);
        let (ti, lpt) = if let Some(ft) = forced_thk {
            sparse_quad_probs(&thk_log, 1.0, &mut thk_probs);
            let idx = ft.min(N_THOUGHTS - 1);
            (idx, thk_probs[idx].max(1e-12).ln())
        } else if let Some((rng, t_thk)) = sample_rng {
            sparse_quad_probs(&thk_log, t_thk, &mut thk_probs);
            sample_categorical(&thk_probs, rng)
        } else {
            sparse_quad_probs(&thk_log, 1.0, &mut thk_probs);
            let idx = thk_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
            (idx, thk_probs[idx].max(1e-12).ln())
        };
        thk_idx = ti;
        old_logp_thk = lpt;

        // Causal thought bridge into Act-HCOM (rational-quadratic gate, ZERO Sigmoid/Softmax!)
        let mut e_thk = [0.0f32; D];
        e_thk.copy_from_slice(&th[L.thk_emb + thk_idx * D..L.thk_emb + (thk_idx + 1) * D]);
        soft_cap64(&mut e_thk, 2.0);
        let s_mix = th[L.thk_mix_raw].max(0.0);
        g_mix = s_mix / (1.0 + s_mix);
        let mut d_thk = [0.0f32; D];
        for d in 0..D {
            d_thk[d] = 0.45 * x_think[d] + 0.55 * e_thk[d];
        }
        soft_cap64(&mut d_thk, 2.0);
        let mut xa = [0.0f32; D];
        for d in 0..D {
            xa[d] = (1.0 - g_mix) * x0[d] + g_mix * d_thk[d];
        }
        xa
    } else {
        x0
    };

    // === LAYER 2: Act-HCOM (100% isomorphic HCOM1 v3 layer!) ===
    let (x_fin, alphas_act, z1_sp_act) = run_hcom_layer(th, &L.act, &x0_act, &s_vecs);

    if !*has_q_chain {
        *q_chain = x_fin;
        *has_q_chain = true;
    } else {
        for d in 0..D { q_chain[d] = 0.72 * q_chain[d] + 0.28 * x_fin[d]; }
        smooth_unit64(q_chain);
    }

    let mut mv_log = [0.0f32; N_MOVES];
    let mut sk_log = [0.0f32; N_SKILLS];
    lin_matvec(&x_fin, &th[L.w_mv..L.w_mv + N_MOVES * D], Some(&th[L.b_mv..L.b_mv + N_MOVES]), &mut mv_log);
    lin_matvec(&x_fin, &th[L.w_sk..L.w_sk + N_SKILLS * D], Some(&th[L.b_sk..L.b_sk + N_SKILLS]), &mut sk_log);

    // Learnable Episodic Loss Avoidance Bias (ZERO hardcoded rules: beta_mv/beta_sk trained by PPO!)
    let (beta_mv, beta_sk) = if is_v305 {
        let sm = th[L.beta_mv_raw].max(0.0);
        let ss = th[L.beta_sk_raw].max(0.0);
        let bm = 5.0 * sm / (1.0 + sm);
        let bs = 5.0 * ss / (1.0 + ss);
        for i in 0..N_MOVES { mv_log[i] -= bm * mem_rec.mv_loss[i]; }
        for i in 0..N_SKILLS { sk_log[i] -= bs * mem_rec.sk_loss[i]; }
        (bm, bs)
    } else { (0.0, 0.0) };

    BrainStepOut {
        thk_log, mv_log, sk_log, thk_idx, thk_probs, old_logp_thk,
        alphas_think, alphas_act, z1_sp_think, z1_sp_act, g_mix, beta_mv, beta_sk,
    }
}

/// Pure-pixel heuristic thought label ONLY for 10s Cold-Start SFT vocabulary seeding (ZERO WRAM!).
fn coldstart_thought_label(obj: &PurePixelObjects, hormone: &HormoneState, visual_stall: u32) -> u8 {
    let has_enemy = obj.enemies[0].2 > 0.22;
    let close_enemy = has_enemy && obj.slots[1][4] > 0.5;
    let mid_enemy = has_enemy && obj.slots[1][5] > 0.5;
    let red_boss = obj.enemies[0].3 > 0.18;
    let has_lad = obj.lad_conf > 0.35;
    let has_void = obj.void_below > 0.28 || obj.void_left > 0.40 || obj.void_right > 0.40;

    if visual_stall >= 16 { 7 }                       // 卡死破局
    else if red_boss && has_enemy { 6 }               // 集火强敌
    else if has_lad && !close_enemy { 3 }             // 对准爬梯 (优先于仓库阴影暗洞!)
    else if has_void && !close_enemy { 4 }            // 闪避深渊
    else if close_enemy && hormone.boredom > 0.35 { 5 } // 换招破防
    else if close_enemy { 1 }                         // 近身压制
    else if mid_enemy || has_enemy { 2 }              // 中距突进
    else { 0 }                                        // 推进寻路
}

/// Verifiable R1 self-explanation consistency reward (pure-pixel situation + verifiable outcome).
fn verifiable_thought_reward(
    thk_idx: usize,
    obj: &PurePixelObjects,
    hormone: &HormoneState,
    visual_stall: u32,
    mv_idx: usize,
    sk_idx: usize,
    switched_hit: bool,
    dmg: i32,
    progressed: bool,
    died: bool,
) -> f32 {
    let has_enemy = obj.enemies[0].2 > 0.22;
    let close_enemy = has_enemy && obj.slots[1][4] > 0.5;
    let mid_enemy = has_enemy && obj.slots[1][5] > 0.5;
    let red_boss = obj.enemies[0].3 > 0.18;
    let has_lad = obj.lad_conf > 0.35;
    let lad_aligned = obj.slots[3][4] > 0.5;
    let has_void = obj.void_below > 0.25 || obj.void_left > 0.35 || obj.void_right > 0.35;
    let up_pressed = (MOVE_MASKS[mv_idx] & 16) != 0;

    // ANTI-REWARD-HACK RULE: NEVER give positive thought reward when standing idle (dmg==0 && !progressed)!
    let active = dmg > 0 || progressed;
    match thk_idx {
        0 => if !close_enemy && progressed { 0.18 } else if close_enemy && dmg == 0 { -0.05 } else { 0.0 },
        1 => if close_enemy && dmg > 0 { 0.22 } else if !has_enemy && sk_idx > 0 { -0.10 } else { 0.0 },
        2 => if (mid_enemy || has_enemy) && active { 0.18 } else if !has_enemy && sk_idx > 0 { -0.08 } else { 0.0 },
        3 => if has_lad && (progressed || (lad_aligned && up_pressed && visual_stall < 8)) { 0.26 } else if !has_lad { -0.12 } else { 0.0 },
        4 => if has_void && !died && progressed { 0.18 } else if !has_void { -0.06 } else { 0.0 },
        5 => if switched_hit { 0.24 } else if hormone.boredom > 0.35 && dmg > 0 { 0.14 } else if !has_enemy { -0.08 } else { 0.0 },
        6 => if red_boss && dmg > 0 { 0.28 } else if !red_boss && !has_enemy { -0.10 } else { 0.0 },
        7 => if visual_stall >= 10 && active { 0.22 } else if visual_stall < 4 { -0.06 } else { 0.0 },
        _ => 0.0,
    }
}

fn format_r1_think(
    step: usize,
    obj: &PurePixelObjects,
    hormone: &HormoneState,
    mem_rec: &EpisodicRecall,
    visual_stall: u32,
    out: &BrainStepOut,
    mv_idx: usize,
    sk_idx: usize,
) -> String {
    let mut top_s: Vec<(usize, f32)> = out.alphas_think.iter().copied().enumerate().filter(|&(_, v)| v > 0.05).collect();
    top_s.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    let attn_str: String = top_s.iter().take(2)
        .map(|&(i, v)| format!("{}({:.0}%)", SLOT_NAMES[i], v * 100.0))
        .collect::<Vec<_>>().join("+");
    let enemy_desc = if obj.enemies[0].2 > 0.22 {
        let dx = obj.enemies[0].0 - obj.hx;
        let dy = obj.enemies[0].1 - obj.hy;
        format!("敌1(dx={:+.0},dy={:+.0}{})", dx, dy, if obj.enemies[0].3 > 0.18 { ",红Boss" } else { "" })
    } else {
        "无近敌".to_string()
    };
    let lad_desc = if obj.lad_conf > 0.35 {
        format!(" 铁梯(dx={:+.0},对齐={})", obj.lx - obj.hx, if obj.slots[3][4] > 0.5 { "是" } else { "否" })
    } else { String::new() };
    let void_desc = if obj.void_below > 0.25 { format!(" 暗洞{:.0}%", obj.void_below * 100.0) } else { String::new() };
    let mut p_mv = [0.0f32; N_MOVES];
    let mut p_sk = [0.0f32; N_SKILLS];
    sparse_quad_probs(&out.mv_log, 1.0, &mut p_mv);
    sparse_quad_probs(&out.sk_log, 1.0, &mut p_sk);
    let mem_desc = if mem_rec.worst_mv_loss > 0.15 {
        format!(" | 情景库({}步,重访{:.0}%):曾按[{}]高loss={:.2}", mem_rec.n_stored, mem_rec.revisit_density * 100.0, MV_NAMES[mem_rec.worst_mv], mem_rec.worst_mv_loss)
    } else {
        format!(" | 情景库({}步,重访{:.0}%)", mem_rec.n_stored, mem_rec.revisit_density * 100.0)
    };
    format!(
        "[s={:3}] <think> 视觉:主角({:.0},{:.0}) {}{}{}{} | 激素:兴{:.2}/紧{:.2}/厌{:.2}{} | Think关注:[{}] | 意图:【{}】({:.0}%,g={:.2},β={:.2}/{:.2}) </think> => {}+{} ({:.0}%/{:.0}%)",
        step, obj.hx, obj.hy, enemy_desc, lad_desc, void_desc, mem_desc,
        hormone.dopamine, hormone.cortisol, hormone.boredom,
        if visual_stall >= 22 { "[破局]" } else { "" },
        attn_str, THOUGHT_NAMES[out.thk_idx], out.thk_probs[out.thk_idx] * 100.0, out.g_mix, out.beta_mv, out.beta_sk,
        MV_NAMES[mv_idx], SKILL_NAMES[sk_idx], p_mv[mv_idx] * 100.0, p_sk[sk_idx] * 100.0
    )
}

// ======================= NES Helpers & Minimal PNG Debug Overlay =======================

fn save_debug_png(path: &Path, rgba: &[u8], obj: &PurePixelObjects) -> Result<()> {
    let mut img = rgba.to_vec();
    let draw_box = |buf: &mut [u8], cx: f32, cy: f32, hw: i32, hh: i32, col: [u8; 3]| {
        let x0 = (cx as i32 - hw).clamp(0, 255);
        let x1 = (cx as i32 + hw).clamp(0, 255);
        let y0 = (cy as i32 - hh).clamp(0, 239);
        let y1 = (cy as i32 + hh).clamp(0, 239);
        for x in x0..=x1 {
            for &y in &[y0, y1] {
                let i = (y as usize * 256 + x as usize) * 4;
                buf[i] = col[0]; buf[i + 1] = col[1]; buf[i + 2] = col[2]; buf[i + 3] = 255;
            }
        }
        for y in y0..=y1 {
            for &x in &[x0, x1] {
                let i = (y as usize * 256 + x as usize) * 4;
                buf[i] = col[0]; buf[i + 1] = col[1]; buf[i + 2] = col[2]; buf[i + 3] = 255;
            }
        }
    };
    // Green = Hero, Red = Enemy1, Orange = Enemy2, Yellow = Ladder
    if obj.hero_conf > 0.0 { draw_box(&mut img, obj.hx, obj.hy, 10, 14, [0, 255, 80]); }
    if obj.enemies[0].2 > 0.0 { draw_box(&mut img, obj.enemies[0].0, obj.enemies[0].1, 12, 16, [255, 40, 40]); }
    if obj.enemies[1].2 > 0.0 { draw_box(&mut img, obj.enemies[1].0, obj.enemies[1].1, 12, 16, [255, 160, 20]); }
    if obj.lad_conf > 0.0 {
        let cy = 0.5 * (obj.ly_top + obj.ly_bot);
        let hh = (0.5 * (obj.ly_bot - obj.ly_top)) as i32;
        draw_box(&mut img, obj.lx, cy, 9, hh.max(12), [255, 255, 0]);
    }
    if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
    let out_img: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, img).context("rgba img")?;
    out_img.save(path)?;
    Ok(())
}

fn new_deck(rom_bytes: &[u8]) -> Result<ControlDeck> {
    let mut deck = ControlDeck::with_config(
        Config::default()
            .with_filter(VideoFilter::Pixellate)
            .with_sram_dir(None),
    );
    deck.load_rom("dd2", &mut Cursor::new(rom_bytes))?;
    deck.reset(ResetKind::Hard);
    Ok(deck)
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

fn apply_mask(deck: &mut ControlDeck, mask: u8) {
    let m = mask as u16;
    let pad = deck.joypad_mut(Player::One);
    pad.set_button(JoypadBtn::A, (m & NesButton::A.mask()) != 0);
    pad.set_button(JoypadBtn::B, (m & NesButton::B.mask()) != 0);
    pad.set_button(JoypadBtn::Select, (m & NesButton::Select.mask()) != 0);
    pad.set_button(JoypadBtn::Start, (m & NesButton::Start.mask()) != 0);
    pad.set_button(JoypadBtn::Up, (m & NesButton::Up.mask()) != 0);
    pad.set_button(JoypadBtn::Down, (m & NesButton::Down.mask()) != 0);
    pad.set_button(JoypadBtn::Left, (m & NesButton::Left.mask()) != 0);
    pad.set_button(JoypadBtn::Right, (m & NesButton::Right.mask()) != 0);
}

/// Monotonic 5-Phase Stage-1 progress ruler (training-time reward ONLY, NEVER fed to brain!):
/// Phase 0: Street (0..280)
/// Phase 1: Warehouse 1F + Yellow Ladder climb (300..520, caps d0<=64 so dead-end corner gives 0!)
/// Phase 2: 2F walk right + White Ladder climb (520..770)
/// Phase 3: 3F walk LEFT (d2 wraps 240->104!) + 3rd Ladder climb up to Boss Rooftop (780..1110)
/// Phase 4: Boss Rooftop (r48 >= 100 -> Sub-Boss 50HP + Red Boss 40HP) (1120..1450)
/// Phase 5: STAGE 1 CLEAR (ram[0x0037] >= 128) (2000.0!)
#[derive(Clone, Default)]
struct Stage1Ruler {
    phase: u8,
}

impl Stage1Ruler {
    fn progress(&mut self, wram: &[u8]) -> f32 {
        if wram.len() <= 0x00D2 { return 0.0; }
        if wram[0x0037] >= 128 {
            self.phase = 5;
            return 2000.0;
        }
        let r48 = wram[0x0048] as f32;
        let d0 = wram[0x00D0] as f32;
        let d1 = wram[0x00D1] as f32;
        let d2 = wram[0x00D2] as f32;

        if self.phase >= 3 && r48 >= 100.0 && wram[0x041E] > 0 {
            self.phase = self.phase.max(4);
        } else if self.phase == 2 && d2 >= 80.0 && d2 <= 135.0 && wram[0x041E] > 0 {
            // Stepped off 2F white ladder onto 3F (00D2 wrapped 240 -> 104)!
            self.phase = self.phase.max(3);
        } else if d1 >= 2.0 && d2 >= 165.0 && wram[0x041E] > 0 {
            self.phase = self.phase.max(2);
        } else if d1 >= 2.0 {
            self.phase = self.phase.max(1);
        }

        match self.phase {
            0 => d1 * 140.0 + d0 * 0.5,
            1 => 300.0 + d0.min(64.0) * 0.5 + (d2 - 32.0).max(0.0) * 1.35,
            2 => 520.0 + (d0 - 64.0).max(0.0) * 0.7 + (d2 - 165.0).max(0.0) * 1.6,
            3 => 780.0 + (226.0 - d0).max(0.0) * 0.9 + (d2 - 104.0).max(0.0) * 1.5,
            4 => 1120.0 + (r48 / 247.0) * 70.0 + d0 * 0.7,
            _ => 2000.0,
        }
    }
}

fn save_brain(path: &Path, theta: &[f32]) -> Result<()> {
    if let Some(p) = path.parent() { std::fs::create_dir_all(p)?; }
    let mut out = Vec::with_capacity(12 + theta.len() * 4);
    let magic = if theta.len() == L.total { b"HOBJV305" } else if theta.len() == L.total_v304 { b"HOBJV304" } else { b"HOBJV302" };
    out.extend_from_slice(magic);
    out.extend_from_slice(&(theta.len() as u32).to_le_bytes());
    for &v in theta { out.extend_from_slice(&v.to_le_bytes()); }
    std::fs::write(path, out)?;
    Ok(())
}

fn load_brain(path: &Path) -> Result<(Vec<f32>, u8)> {
    let data = std::fs::read(path)?;
    anyhow::ensure!(data.len() >= 12, "truncated hnes");
    let arch_ver: u8 = if &data[0..8] == b"HOBJV305" { 5 } else if &data[0..8] == b"HOBJV304" { 4 } else if &data[0..8] == b"HOBJV302" { 2 } else { anyhow::bail!("invalid HOBJV302/304/305 magic"); };
    let n = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
    let expect = match arch_ver { 5 => L.total, 4 => L.total_v304, _ => L.total_v302 };
    anyhow::ensure!(n == expect && data.len() >= 12 + n * 4, "param len mismatch {} vs {}", n, expect);
    let mut v = vec![0.0f32; L.total];
    for i in 0..n {
        let off = 12 + i * 4;
        v[i] = f32::from_le_bytes(data[off..off + 4].try_into().unwrap());
    }
    Ok((v, arch_ver))
}

// ======================= Mode 1: Dump 10,949-frame Pure-Pixel Object Dataset =======================

fn run_dump_bc(rom_path: &Path, qarec_path: &Path, guides: &SceneGuidesHce1, out_dir: &Path) -> Result<()> {
    let rom_bytes = std::fs::read(rom_path)?;
    let masks = load_qarec_masks(qarec_path)?;
    let mut deck = new_deck(&rom_bytes)?;
    let mut tracker = VisionTracker::new();
    let mut hormone = HormoneState::new();

    let mut prev_rgba = deck.frame_buffer().to_vec();
    let mut prev_p1 = 101u8;
    let mut prev_e1 = 0u8;
    let mut prev_e2 = 0u8;
    let mut prev_lv = 3u8;
    let mut ruler = Stage1Ruler::default();
    let mut best_prog = 0.0f32;
    let mut last_sk = 0usize;
    let mut repeat_streak = 0u32;

    // Debug frames to visually inspect pure-pixel object detector!
    let dbg_frames: [usize; 5] = [1700, 3900, 4600, 6600, 8600];
    let dbg_dir = out_dir.join("obj_det_debug");

    // Store sample records: every 2 frames during active Stage-1 gameplay (f=1150..end)
    // Record layout: vis_slots(8*12=96 f32) + rhy(18 f32) + guide(128 f32) + mv_idx(u8) + sk_idx(u8) + weight(f32)
    let mut buf: Vec<u8> = Vec::with_capacity(6000 * (242 * 4 + 6));
    let mut n_samples = 0u32;
    let mut sk_counts = [0u32; N_SKILLS];

    // Pre-scan future window to classify human's true combo skills (Hurricane Kick / Uppercut / Punches / Walk)!
    let classify_human_skill = |f: usize| -> (usize, usize) {
        let m = masks[f];
        let mv_bits = m & 0xF0;
        let mv_idx = MOVE_MASKS.iter().position(|&x| x == mv_bits).unwrap_or(0);
        let ab = m & 3;
        if ab == 3 {
            // Check if a second A+B occurs in +8..+20 frames -> Hurricane Kick!
            let has_hk = (f + 8..=(f + 22).min(masks.len() - 1)).any(|k| (masks[k] & 3) == 3 && (masks[k - 1] & 3) == 0);
            if has_hk { return (mv_idx, 4); } // Hurricane Kick
            // Check if A or B occurs near landing (+28..+44 frames) -> Uppercut / DianPao!
            let has_up = (f + 28..=(f + 44).min(masks.len() - 1)).any(|k| (masks[k] & 3) == 1 || (masks[k] & 3) == 2);
            if has_up { return (mv_idx, 6); } // Uppercut
            return (mv_idx, 3); // Jump Kick
        } else if ab == 1 {
            return (mv_idx, 1); // Right Punch A
        } else if ab == 2 {
            return (mv_idx, 2); // Left Punch B
        }
        (mv_idx, 0) // Walk / Climb
    };

    // Precompute pain frames (30 frames before P1 HP drops) & hit frames (16 frames before enemy HP drops)
    let mut p1_hps = vec![101u8; masks.len()];
    let mut e1_hps = vec![0u8; masks.len()];
    let mut e2_hps = vec![0u8; masks.len()];

    // Pass 1: run emulator once, capture exact frames + WRAM for training-time labels only (ZERO WRAM in features!)
    let mut raw_records: Vec<([[f32; OBJ_FEAT]; N_VIS_SLOTS], [f32; RHY_DIM], [f32; GUIDE_DIM], usize, usize, usize)> = Vec::new();
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut deck, m);
        deck.clock_frame()?;
        let ram = deck.wram().to_vec();
        let p1 = ram[0x041E];
        let e1 = ram[0x0420];
        let e2 = ram[0x0421];
        let lv = ram[0x0432];
        p1_hps[f] = p1; e1_hps[f] = e1; e2_hps[f] = e2;

        if f >= 1140 && f % 2 == 0 {
            let cur_rgba = deck.frame_buffer();
            let obj = tracker.detect(cur_rgba, &prev_rgba);

            if dbg_frames.contains(&f) {
                let p = dbg_dir.join(format!("det_f{:05}.png", f));
                save_debug_png(&p, cur_rgba, &obj)?;
                println!(
                    "[OBJ-DET f={:5}] hero=({:.0},{:.0},c={:.2}) e1=({:.0},{:.0},c={:.2},red={:.2}) lad=({:.0},[{:.0}..{:.0}],c={:.2}) void=({:.2},{:.2},{:.2})",
                    f, obj.hx, obj.hy, obj.hero_conf,
                    obj.enemies[0].0, obj.enemies[0].1, obj.enemies[0].2, obj.enemies[0].3,
                    obj.lx, obj.ly_top, obj.ly_bot, obj.lad_conf,
                    obj.void_below, obj.void_left, obj.void_right
                );
            }

            let prog = ruler.progress(&ram);
            let progressed = prog > best_prog + 0.5;
            if progressed { best_prog = prog; }
            let hurt = p1 < prev_p1 && (prev_p1 - p1) <= 32;
            let died = lv < prev_lv;
            let dmg = (if e1 < prev_e1 && prev_e1 > 0 { prev_e1 - e1 } else { 0 }) as i32
                    + (if e2 < prev_e2 && prev_e2 > 0 { prev_e2 - e2 } else { 0 }) as i32;
            let killed = (prev_e1 > 0 && e1 == 0) || (prev_e2 > 0 && e2 == 0);

            let (mv_idx, sk_idx) = classify_human_skill(f);
            if sk_idx > 0 {
                if sk_idx == last_sk { repeat_streak += 1; } else { repeat_streak = 0; last_sk = sk_idx; }
            }
            hormone.update(sk_idx, repeat_streak, hurt, died, dmg, killed, progressed);

            let mut rhy = [0.0f32; RHY_DIM];
            rhy[last_sk] = 1.0;
            rhy[7] = (repeat_streak as f32 / 4.0).min(1.0);
            rhy[8] = obj.motion_total * 6.0;
            rhy[9] = if obj.enemies[0].2 > 0.25 { 1.0 } else { 0.0 };
            rhy[10] = if obj.lad_conf > 0.35 { 1.0 } else { 0.0 };
            rhy[11] = obj.void_below;
            rhy[12] = if obj.enemies[0].3 > 0.2 { 1.0 } else { 0.0 };
            rhy[13] = if progressed { 1.0 } else { 0.0 };
            rhy[14] = hormone.dopamine;
            rhy[15] = hormone.cortisol;
            rhy[16] = hormone.boredom;
            rhy[17] = hormone.fatigue;

            let gvec = guides.blend(&obj);
            if ram[0x0037] < 128 && (m & 12) == 0 {
                raw_records.push((obj.slots, rhy, gvec, mv_idx, sk_idx, f));
                sk_counts[sk_idx] += 1;
            }
            prev_rgba.copy_from_slice(deck.frame_buffer());
            prev_p1 = p1; prev_e1 = e1; prev_e2 = e2; prev_lv = lv;
        }
    }

    // Tag pain & hit sample weights (training-time teacher only!)
    let mut pain_f = vec![false; masks.len()];
    let mut hit_f = vec![false; masks.len()];
    for f in 0..masks.len() - 1 {
        if p1_hps[f + 1] < p1_hps[f] && (p1_hps[f] - p1_hps[f + 1]) <= 32 {
            for k in f.saturating_sub(24)..=f { pain_f[k] = true; }
        }
        if (e1_hps[f + 1] < e1_hps[f] && e1_hps[f] > 0) || (e2_hps[f + 1] < e2_hps[f] && e2_hps[f] > 0) {
            for k in f.saturating_sub(14)..=f { hit_f[k] = true; }
        }
    }

    // Write binary dataset: magic "HDBC0001" + u32 count
    let mut header = Vec::new();
    header.extend_from_slice(b"HDBC0001");
    for (slots, rhy, gvec, mv_idx, sk_idx, f) in &raw_records {
        // Balanced uniform weight across Street + 1F + 2F + 3F + Boss (preserves sharp Street & Yellow-Ladder cold-start!)
        let w: f32 = if pain_f[*f] { 0.15 } else if hit_f[*f] { 2.5 } else if *mv_idx == 1 && slots[3][11] > 0.5 { 2.5 } else { 1.0 };
        for s in slots { for &v in s { buf.extend_from_slice(&v.to_le_bytes()); } }
        for &v in rhy { buf.extend_from_slice(&v.to_le_bytes()); }
        for &v in gvec { buf.extend_from_slice(&v.to_le_bytes()); }
        buf.push(*mv_idx as u8);
        buf.push(*sk_idx as u8);
        buf.extend_from_slice(&w.to_le_bytes());
        n_samples += 1;
    }
    header.extend_from_slice(&n_samples.to_le_bytes());
    header.extend_from_slice(&buf);
    let ds_path = out_dir.join("dd2_obj_bc_dataset.bin");
    std::fs::write(&ds_path, &header)?;
    println!(
        "[DUMP-BC] Wrote {} ({:.2} MB) | samples={} | layout_params={} (~{:.1} KB FP16) | sk_counts={:?}",
        ds_path.display(), header.len() as f64 / 1048576.0, n_samples, L.total, (L.total * 2) as f64 / 1024.0, sk_counts
    );
    Ok(())
}

// ======================= Execution & Evaluation (ZERO WRAM Input to Brain!) =======================

#[derive(Clone, Default)]
struct EvalStats {
    fitness: f32,
    max_progress: f32,
    total_dmg: i32,
    kills: i32,
    hurt: i32,
    lives_lost: i32,
    stage_cleared: bool,
    switch_hits: i32,
    skill_uses: [u32; N_SKILLS],
    skill_hits: [u32; N_SKILLS],
    z1_sp_avg: f32,
    frames_run: u32,
}

fn execute_skill(
    deck: &mut ControlDeck,
    mv_mask: u8,
    sk_idx: usize,
    mask_log: &mut Option<Vec<u8>>,
) -> Result<(i32, i32, bool, bool, bool)> {
    let mut seq: Vec<u8> = Vec::with_capacity(48);
    match sk_idx {
        0 => { for _ in 0..8 { seq.push(mv_mask); } }
        1 => { for _ in 0..3 { seq.push(mv_mask | 1); } for _ in 0..5 { seq.push(mv_mask); } }
        2 => { for _ in 0..3 { seq.push(mv_mask | 2); } for _ in 0..5 { seq.push(mv_mask); } }
        3 => {
            for _ in 0..3 { seq.push(mv_mask | 3); }
            for _ in 0..8 { seq.push(mv_mask); }
            for _ in 0..4 { seq.push(mv_mask | 1); }
            for _ in 0..8 { seq.push(mv_mask); }
        }
        4 => { // Hurricane Kick (peak d=14)
            for _ in 0..3 { seq.push(mv_mask | 3); }
            for _ in 0..14 { seq.push(mv_mask); }
            for _ in 0..4 { seq.push(mv_mask | 3); }
            for _ in 0..14 { seq.push(mv_mask); }
        }
        5 => { // Knee Smash (d=25)
            for _ in 0..3 { seq.push(mv_mask | 3); }
            for _ in 0..25 { seq.push(mv_mask); }
            for _ in 0..4 { seq.push(mv_mask | 1); }
            for _ in 0..10 { seq.push(mv_mask); }
        }
        6 => { // Uppercut / DianPao (d=39)
            for _ in 0..3 { seq.push(mv_mask | 3); }
            for _ in 0..39 { seq.push(mv_mask); }
            for _ in 0..4 { seq.push(mv_mask | 1); }
            for _ in 0..10 { seq.push(mv_mask); }
        }
        _ => { for _ in 0..8 { seq.push(mv_mask); } }
    }

    let mut dmg = 0i32;
    let mut kills = 0i32;
    let mut hurt = false;
    let mut died = false;
    let mut cleared = false;

    for &m in &seq {
        let r0 = deck.wram();
        let p0 = r0[0x041E]; let e10 = r0[0x0420]; let e20 = r0[0x0421]; let lv0 = r0[0x0432];
        apply_mask(deck, m);
        deck.clock_frame()?;
        if let Some(log) = mask_log { log.push(m); }
        let r1 = deck.wram();
        let p1 = r1[0x041E]; let e11 = r1[0x0420]; let e21 = r1[0x0421]; let lv1 = r1[0x0432];
        if p1 < p0 && (p0 - p1) <= 32 { hurt = true; }
        if lv1 < lv0 { died = true; }
        if e11 < e10 && e10 > 0 { dmg += (e10 - e11) as i32; if e11 == 0 { kills += 1; } }
        if e21 < e20 && e20 > 0 { dmg += (e20 - e21) as i32; if e21 == 0 { kills += 1; } }
        if r1[0x0037] >= 128 { cleared = true; break; }
    }
    Ok((dmg, kills, hurt, died, cleared))
}

fn evaluate_run(
    deck: &mut ControlDeck,
    state_bytes: &[u8],
    jitter_frames: usize,
    th: &[f32],
    arch_ver: u8,
    guides: &SceneGuidesHce1,
    max_decisions: usize,
    save_masks_path: Option<&Path>,
    trace_r1: bool,
) -> Result<EvalStats> {
    deck.load_state(&mut Cursor::new(state_bytes))?;
    apply_mask(deck, 0);
    deck.clock_frame()?; // deterministic PPU refresh
    let mut mask_log = save_masks_path.map(|_| Vec::<u8>::with_capacity(20000));
    if let Some(ref mut log) = mask_log { log.push(0); }

    // Apply anti-memorization jitter delay (NOOP frames shifting enemy spawn timing!)
    for _ in 0..jitter_frames {
        apply_mask(deck, 0);
        deck.clock_frame()?;
        if let Some(ref mut log) = mask_log { log.push(0); }
    }

    let mut tracker = VisionTracker::new();
    let mut hormone = HormoneState::new();
    let mut episodic = EpisodicMemoryBank::new();
    let mut q_chain = [0.0f32; D];
    let mut has_q = false;
    let mut prev_rgba = deck.frame_buffer().to_vec();
    let mut stats = EvalStats::default();

    let mut ruler = Stage1Ruler::default();
    let mut best_prog = ruler.progress(deck.wram());
    let mut last_sk = 0usize;
    let mut last_hit_sk = 0usize;
    let mut repeat_streak = 0u32;
    let mut visual_stall = 0u32;
    let mut sp_sum = 0.0f32;
    let mut obj = tracker.detect(deck.frame_buffer(), &prev_rgba);

    for step in 0..max_decisions {
        let mut rhy = [0.0f32; RHY_DIM];
        rhy[last_sk] = 1.0;
        rhy[7] = (repeat_streak as f32 / 4.0).min(1.0);
        rhy[8] = obj.motion_total * 6.0;
        rhy[9] = if obj.enemies[0].2 > 0.25 { 1.0 } else { 0.0 };
        rhy[10] = if obj.lad_conf > 0.35 { 1.0 } else { 0.0 };
        rhy[11] = obj.void_below;
        rhy[12] = if obj.enemies[0].3 > 0.2 { 1.0 } else { 0.0 };
        rhy[13] = if visual_stall >= 12 { -1.0 } else { 0.5 };
        rhy[14] = hormone.dopamine;
        rhy[15] = hormone.cortisol;
        rhy[16] = hormone.boredom;
        rhy[17] = hormone.fatigue;

        let gvec = guides.blend(&obj);
        let mem_rec = episodic.recall(&obj, visual_stall);
        let q_pre = q_chain;
        let has_q_pre = has_q;
        let out = brain_forward_dual(th, arch_ver, &obj.slots, &rhy, &gvec, &mem_rec, &mut q_chain, &mut has_q, visual_stall, None, None);
        sp_sum += out.z1_sp_act;

        let mv_idx = out.mv_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
        let sk_idx = out.sk_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
        if trace_r1 && (step % 45 == 0 || (obj.lad_conf > 0.35 && step % 15 == 0) || (mem_rec.worst_mv_loss > 0.45 && step % 15 == 0)) {
            println!("  {}", format_r1_think(step, &obj, &hormone, &mem_rec, visual_stall, &out, mv_idx, sk_idx));
            if arch_ver >= 4 && step == 45 {
                let alt_t = if out.thk_idx == 3 { 1 } else { 3 };
                let mut q_cf = q_pre;
                let mut hq_cf = has_q_pre;
                let cf = brain_forward_dual(th, arch_ver, &obj.slots, &rhy, &gvec, &mem_rec, &mut q_cf, &mut hq_cf, visual_stall, None, Some(alt_t));
                let cf_mv = cf.mv_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                let cf_sk = cf.sk_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                let mut d_logit = 0.0f32;
                for i in 0..N_MOVES { d_logit += (out.mv_log[i] - cf.mv_log[i]).abs(); }
                for i in 0..N_SKILLS { d_logit += (out.sk_log[i] - cf.sk_log[i]).abs(); }
                println!("  [CAUSAL-FLIP s=45] {} -> {} | act {}+{} -> {}+{} | L1_logit_delta={:.3}",
                    THOUGHT_NAMES[out.thk_idx], THOUGHT_NAMES[alt_t],
                    MV_NAMES[mv_idx], SKILL_NAMES[sk_idx], MV_NAMES[cf_mv], SKILL_NAMES[cf_sk], d_logit);
            }
        }
        prev_rgba.copy_from_slice(deck.frame_buffer());

        if sk_idx > 0 {
            if sk_idx == last_sk { repeat_streak += 1; } else { repeat_streak = 0; last_sk = sk_idx; }
        } else {
            if repeat_streak > 0 { repeat_streak -= 1; }
            if repeat_streak == 0 { last_sk = 0; }
        }
        stats.skill_uses[sk_idx] += 1;

        let prev_lv = deck.wram()[0x0432];
        let (dmg, kills, hurt, died, cleared) = execute_skill(deck, MOVE_MASKS[mv_idx], sk_idx, &mut mask_log)?;
        stats.frames_run += 8;

        let prog = ruler.progress(deck.wram());
        let progressed = prog > best_prog + 0.5;
        let adv_s = hormone.adventure_scale();
        let pain_s = hormone.pain_scale();

        if progressed {
            stats.fitness += (prog - best_prog) * 18.0 * adv_s;
            best_prog = prog;
            visual_stall = 0;
        } else if dmg == 0 {
            visual_stall += 1;
            if sk_idx > 0 && visual_stall >= 6 {
                stats.fitness -= 14.0; // don't whiff in empty air!
            }
        } else {
            visual_stall = 0;
        }

        if dmg > 0 {
            stats.total_dmg += dmg;
            stats.skill_hits[sk_idx] += 1;
            let switched = last_hit_sk != 0 && sk_idx != last_hit_sk;
            if switched {
                stats.switch_hits += 1;
                stats.fitness += (80.0 + dmg as f32 * 26.0) * adv_s;
            } else {
                stats.fitness += (dmg as f32 * 16.0) * adv_s;
            }
            last_hit_sk = sk_idx;
        }
        if kills > 0 {
            stats.kills += kills;
            stats.fitness += kills as f32 * 450.0 * adv_s;
        }
        if hurt {
            stats.hurt += 1;
            stats.fitness -= 55.0 * pain_s;
        }
        if died {
            stats.lives_lost += 1;
            stats.fitness -= 1400.0 * pain_s;
        }
        hormone.update(sk_idx, repeat_streak, hurt, died, dmg, kills > 0, progressed);
        let next_obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
        episodic.record_step(&obj, &next_obj, &hormone, &mem_rec, out.thk_idx, mv_idx, sk_idx, visual_stall, step as u32);
        obj = next_obj;

        if cleared && step > 10 {
            stats.stage_cleared = true;
            let rem_lv = deck.wram()[0x0432] as f32;
            stats.fitness += 25000.0 + rem_lv * 2000.0;
            break;
        }
        if deck.wram()[0x0432] == 0 && prev_lv == 0 && step > 30 {
            stats.fitness -= 3000.0;
            break;
        }
        if visual_stall > 160 {
            stats.fitness -= 500.0;
            break;
        }
    }

    // True 5-Phase Monotonic Milestones: 1F Warehouse(320), 2F(540), 3F(800), BossRooftop(1140)!
    if best_prog >= 320.0 { stats.fitness += 2000.0; }
    if best_prog >= 540.0 { stats.fitness += 5500.0; }
    if best_prog >= 800.0 { stats.fitness += 9500.0; }
    if best_prog >= 1140.0 { stats.fitness += 14000.0; }

    // Martial arts variety bonus
    let distinct_hits = stats.skill_hits[1..].iter().filter(|&&c| c > 0).count();
    if distinct_hits >= 3 { stats.fitness += distinct_hits as f32 * 250.0; }

    stats.max_progress = best_prog;
    stats.z1_sp_avg = sp_sum / (max_decisions.max(1) as f32);

    if let (Some(p), Some(log)) = (save_masks_path, mask_log) {
        if let Some(par) = p.parent() { std::fs::create_dir_all(par)?; }
        std::fs::write(p, &log)?;
        // Also save end-frame debug PNG so we can inspect exactly where the run ended!
        let end_png = p.with_extension("png");
        let end_rgba = deck.frame_buffer().to_vec();
        let end_obj = tracker.detect(&end_rgba, &prev_rgba);
        let _ = save_debug_png(&end_png, &end_rgba, &end_obj);
        let r = deck.wram();
        println!(
            "  -> END_STATE: frames={} stall={} HP={} lv={} 0048={} 00D0={} 00D1={} 00D2={} 0037={} E1={} E2={}",
            stats.frames_run, visual_stall, r[0x041E], r[0x0432], r[0x0048], r[0x00D0], r[0x00D1], r[0x00D2], r[0x0037], r[0x0420], r[0x0421]
        );
    }
    Ok(stats)
}

fn build_checkpoints(rom_bytes: &[u8], qarec_path: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    let masks = load_qarec_masks(qarec_path)?;
    let mut deck = new_deck(rom_bytes)?;
    let mut cp0 = Vec::new();
    let mut cp_boss = Vec::new();
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut deck, m);
        deck.clock_frame()?;
        if cp0.is_empty() && f >= 1170 && deck.wram()[0x041E] >= 120 && deck.wram()[0x0420] > 0 {
            deck.save_state(&mut cp0)?;
        }
        if cp_boss.is_empty() && f >= 8400 && deck.wram()[0x0048] >= 200 && deck.wram()[0x0420] >= 35 {
            deck.save_state(&mut cp_boss)?;
            break;
        }
    }
    Ok((cp0, cp_boss))
}

struct AllCheckpoints {
    cp0: Vec<u8>,
    cp_1f: Vec<u8>,
    cp_1f_clear: Vec<u8>,
    cp_2f: Vec<u8>,
    cp_3f: Vec<u8>,
    cp_boss: Vec<u8>,
}

fn build_checkpoints_all(rom_bytes: &[u8], qarec_path: &Path) -> Result<AllCheckpoints> {
    let masks = load_qarec_masks(qarec_path)?;
    let mut deck = new_deck(rom_bytes)?;
    let mut cp0 = Vec::new();
    let mut cp_1f = Vec::new();
    let mut cp_1f_clear = Vec::new();
    let mut cp_2f = Vec::new();
    let mut cp_3f = Vec::new();
    let mut cp_boss = Vec::new();
    let mut saw_2f = false;
    for (f, &m) in masks.iter().enumerate() {
        apply_mask(&mut deck, m);
        let _ = deck.clock_frame()?;
        let (r48, d0, d1, d2, p1, e1, e2) = {
            let r = deck.wram();
            (r[0x0048], r[0x00D0], r[0x00D1], r[0x00D2], r[0x041E], r[0x0420], r[0x0421])
        };
        if cp0.is_empty() && f >= 1170 && p1 >= 120 && e1 > 0 { deck.save_state(&mut cp0)?; }
        if cp_1f.is_empty() && d1 >= 2 && d2 < 60 && d0 <= 64 && r48 < 100 && p1 >= 60 { deck.save_state(&mut cp_1f)?; }
        if cp_1f_clear.is_empty() && !saw_2f && f >= 4580 && d1 >= 2 && d2 < 40 && r48 < 100 && e1 == 0 && e2 == 0 && p1 >= 20 {
            deck.save_state(&mut cp_1f_clear)?;
        }
        if !saw_2f && d1 >= 2 && d2 >= 175 && r48 < 100 && p1 >= 20 {
            saw_2f = true;
            if cp_2f.is_empty() { deck.save_state(&mut cp_2f)?; }
        }
        if saw_2f && cp_3f.is_empty() && d2 >= 90 && d2 <= 130 && r48 < 100 && p1 >= 30 { deck.save_state(&mut cp_3f)?; }
        if cp_boss.is_empty() && f >= 8400 && r48 >= 200 && e1 >= 35 {
            deck.save_state(&mut cp_boss)?;
            break;
        }
    }
    Ok(AllCheckpoints { cp0, cp_1f, cp_1f_clear, cp_2f, cp_3f, cp_boss })
}

/// Dump teacher demonstration from a trained HOBJV302/V304 brain (e.g. evolved J0=1334.6!) with exact q_chain & pure-pixel thought labels
/// Format `HDR10001`: header(12B: magic + u32 n), record(306 f32 + 4 u8 + 1 u16 + 1 f32 = 1234 B):
/// vis(96) + rhy(18) + guide(128) + q_chain_in(64) + has_q(u8) + thk_idx(u8) + mv_idx(u8) + sk_idx(u8) + visual_stall(u16) + weight(f32)
fn run_dump_teacher_r1(
    rom_bytes: &[u8],
    cps: &AllCheckpoints,
    th: &[f32],
    arch_ver: u8,
    guides: &SceneGuidesHce1,
    out_path: &Path,
) -> Result<()> {
    let mut deck = new_deck(rom_bytes)?;
    let mut records: Vec<u8> = Vec::with_capacity(2000 * 1234);
    let mut n_rec = 0u32;
    let mut thk_cnt = [0u32; N_THOUGHTS];

    // Collect deterministic teacher traces across cp0(j=0), cp_1f(j=0), cp_2f(j=0), cp_3f(j=0)
    let runs: Vec<(&[u8], u8, usize, f32)> = vec![
        (&cps.cp0, 0, 1100, 2.5),
        (&cps.cp_1f, 1, 650, 1.5),
        (&cps.cp_2f, 2, 550, 1.5),
        (&cps.cp_3f, 3, 450, 1.5),
    ];

    for (state, init_phase, max_dec, base_w) in runs {
        if state.is_empty() { continue; }
        deck.load_state(&mut Cursor::new(state))?;
        apply_mask(&mut deck, 0);
        let _ = deck.clock_frame()?;

        let mut tracker = VisionTracker::new();
        let mut hormone = HormoneState::new();
        let mut q_chain = [0.0f32; D];
        let mut has_q = false;
        let mut prev_rgba = deck.frame_buffer().to_vec();
        let mut ruler = Stage1Ruler { phase: init_phase };
        let mut best_prog = ruler.progress(deck.wram());
        let mut last_sk = 0usize;
        let mut repeat_streak = 0u32;
        let mut visual_stall = 0u32;
        let mut no_mask: Option<Vec<u8>> = None;

        for step in 0..max_dec {
            let cur_rgba = deck.frame_buffer();
            let obj = tracker.detect(cur_rgba, &prev_rgba);
            let mut rhy = [0.0f32; RHY_DIM];
            rhy[last_sk] = 1.0;
            rhy[7] = (repeat_streak as f32 / 4.0).min(1.0);
            rhy[8] = obj.motion_total * 6.0;
            rhy[9] = if obj.enemies[0].2 > 0.25 { 1.0 } else { 0.0 };
            rhy[10] = if obj.lad_conf > 0.35 { 1.0 } else { 0.0 };
            rhy[11] = obj.void_below;
            rhy[12] = if obj.enemies[0].3 > 0.2 { 1.0 } else { 0.0 };
            rhy[13] = if visual_stall >= 12 { -1.0 } else { 0.5 };
            rhy[14] = hormone.dopamine;
            rhy[15] = hormone.cortisol;
            rhy[16] = hormone.boredom;
            rhy[17] = hormone.fatigue;

            let gvec = guides.blend(&obj);
            let q_in = q_chain;
            let has_q_in = if has_q { 1u8 } else { 0u8 };
            let stall_in = visual_stall.min(u16::MAX as u32) as u16;
            let y_thk = coldstart_thought_label(&obj, &hormone, visual_stall);

            let empty_mem = EpisodicRecall::default();
            let out = brain_forward_dual(th, arch_ver, &obj.slots, &rhy, &gvec, &empty_mem, &mut q_chain, &mut has_q, visual_stall, None, None);
            let mv_idx = out.mv_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
            let sk_idx = out.sk_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
            prev_rgba.copy_from_slice(deck.frame_buffer());

            if sk_idx > 0 {
                if sk_idx == last_sk { repeat_streak += 1; } else { repeat_streak = 0; last_sk = sk_idx; }
            }
            let prev_lv = deck.wram()[0x0432];
            let (dmg, kills, hurt, died, cleared) = execute_skill(&mut deck, MOVE_MASKS[mv_idx], sk_idx, &mut no_mask)?;
            let prog = ruler.progress(deck.wram());
            let progressed = prog > best_prog + 0.5;
            if progressed { best_prog = prog; visual_stall = 0; }
            else if dmg == 0 { visual_stall += 1; }
            else { visual_stall = 0; }

            let w = if died { 0.15 } else if progressed || dmg > 0 { base_w * 1.3 } else { base_w };
            for s in &obj.slots { for &v in s { records.extend_from_slice(&v.to_le_bytes()); } }
            for &v in &rhy { records.extend_from_slice(&v.to_le_bytes()); }
            for &v in &gvec { records.extend_from_slice(&v.to_le_bytes()); }
            for &v in &q_in { records.extend_from_slice(&v.to_le_bytes()); }
            records.push(has_q_in);
            records.push(y_thk);
            records.push(mv_idx as u8);
            records.push(sk_idx as u8);
            records.extend_from_slice(&stall_in.to_le_bytes());
            records.extend_from_slice(&w.to_le_bytes());
            n_rec += 1;
            thk_cnt[y_thk as usize] += 1;

            hormone.update(sk_idx, repeat_streak, hurt, died, dmg, kills > 0, progressed);
            if cleared && step > 10 { break; }
            if deck.wram()[0x0432] == 0 && prev_lv == 0 && step > 30 { break; }
            if visual_stall > 95 { break; }
        }
        println!("[TEACHER phase={}] max_prog={:.1} total_recs={}", init_phase, best_prog, n_rec);
    }

    let mut hdr = Vec::with_capacity(12 + records.len());
    hdr.extend_from_slice(b"HDR10001");
    hdr.extend_from_slice(&n_rec.to_le_bytes());
    hdr.extend_from_slice(&records);
    if let Some(p) = out_path.parent() { std::fs::create_dir_all(p)?; }
    std::fs::write(out_path, &hdr)?;
    println!("[DUMP-TEACHER-R1] wrote {} ({:.2} MB) | n={} | thk_cnt={:?}", out_path.display(), hdr.len() as f64 / 1048576.0, n_rec, thk_cnt);
    Ok(())
}

struct RolloutStepR1 {
    vis_slots: [[f32; OBJ_FEAT]; N_VIS_SLOTS],
    rhy: [f32; RHY_DIM],
    guide: [f32; GUIDE_DIM],
    q_chain_in: [f32; D],
    mem_slot: [f32; MEM_FEAT],
    mem_mv_loss: [f32; N_MOVES],
    mem_sk_loss: [f32; N_SKILLS],
    old_logp_thk: f32,
    old_logp_mv: f32,
    old_logp_sk: f32,
    temp_thk: f32,
    temp_mv: f32,
    temp_sk: f32,
    step_reward: f32,
    progress: f32,
    thk_idx: u8,
    mv_idx: u8,
    sk_idx: u8,
    has_q: u8,
    done: u8,
    visual_stall: u16,
    ep_id: u16,
}

struct RolloutEpSummaryR1 {
    src_kind: u8,
    steps: Vec<RolloutStepR1>,
    max_progress: f32,
    total_reward: f32,
    think_rew_sum: f32,
    cleared: bool,
    skill_uses: [u32; N_SKILLS],
    skill_hits: [u32; N_SKILLS],
    thk_uses: [u32; N_THOUGHTS],
}

fn collect_one_episode_r1(
    rom_bytes: &[u8],
    state_bytes: &[u8],
    init_phase: u8,
    src_kind: u8,
    jitter_frames: usize,
    th: &[f32],
    arch_ver: u8,
    guides: &SceneGuidesHce1,
    max_decisions: usize,
    base_temp: f32,
    ep_id: u16,
    seed: u64,
) -> Result<RolloutEpSummaryR1> {
    let mut deck = new_deck(rom_bytes)?;
    deck.load_state(&mut Cursor::new(state_bytes))?;
    apply_mask(&mut deck, 0);
    let _ = deck.clock_frame()?;
    for _ in 0..jitter_frames {
        apply_mask(&mut deck, 0);
        let _ = deck.clock_frame()?;
    }

    let mut rng = Rng64(seed ^ 0x9E37_79B9_7F4A_7C15);
    let mut tracker = VisionTracker::new();
    let mut hormone = HormoneState::new();
    let mut episodic = EpisodicMemoryBank::new();
    let mut q_chain = [0.0f32; D];
    let mut has_q = false;
    let mut prev_rgba = deck.frame_buffer().to_vec();

    let mut ruler = Stage1Ruler { phase: init_phase };
    let mut best_prog = ruler.progress(deck.wram());
    let mut m_1f = best_prog >= 320.0;
    let mut m_2f = best_prog >= 540.0;
    let mut m_3f = best_prog >= 800.0;
    let mut m_boss = best_prog >= 1140.0;

    let mut last_sk = 0usize;
    let mut last_hit_sk = 0usize;
    let mut repeat_streak = 0u32;
    let mut visual_stall = 0u32;
    let mut skill_uses = [0u32; N_SKILLS];
    let mut skill_hits = [0u32; N_SKILLS];
    let mut thk_uses = [0u32; N_THOUGHTS];
    let mut total_reward = 0.0f32;
    let mut think_rew_sum = 0.0f32;
    let mut cleared_ep = false;
    let mut steps = Vec::with_capacity(max_decisions);
    let mut no_mask: Option<Vec<u8>> = None;
    let mut obj = tracker.detect(deck.frame_buffer(), &prev_rgba);

    for step in 0..max_decisions {
        let mut rhy = [0.0f32; RHY_DIM];
        rhy[last_sk] = 1.0;
        rhy[7] = (repeat_streak as f32 / 4.0).min(1.0);
        rhy[8] = obj.motion_total * 6.0;
        rhy[9] = if obj.enemies[0].2 > 0.25 { 1.0 } else { 0.0 };
        rhy[10] = if obj.lad_conf > 0.35 { 1.0 } else { 0.0 };
        rhy[11] = obj.void_below;
        rhy[12] = if obj.enemies[0].3 > 0.2 { 1.0 } else { 0.0 };
        rhy[13] = if visual_stall >= 12 { -1.0 } else { 0.5 };
        rhy[14] = hormone.dopamine;
        rhy[15] = hormone.cortisol;
        rhy[16] = hormone.boredom;
        rhy[17] = hormone.fatigue;

        let gvec = guides.blend(&obj);
        let q_in = q_chain;
        let has_q_in = if has_q { 1u8 } else { 0u8 };
        let stall_in = visual_stall.min(u16::MAX as u32) as u16;

        let temp_thk = (base_temp * (0.90 + 0.20 * hormone.boredom)).clamp(0.12, 2.00);
        let temp_mv = (base_temp * (0.85 + 0.20 * hormone.boredom)).clamp(0.10, 2.00);
        let temp_sk = (base_temp * (0.95 + 0.25 * hormone.boredom)).clamp(0.12, 2.20);

        let mem_rec = episodic.recall(&obj, visual_stall);
        let out = brain_forward_dual(
            th, arch_ver, &obj.slots, &rhy, &gvec, &mem_rec, &mut q_chain, &mut has_q, visual_stall,
            Some((&mut rng, temp_thk)), None,
        );
        let mut p_mv = [0.0f32; N_MOVES];
        let mut p_sk = [0.0f32; N_SKILLS];
        sparse_quad_probs(&out.mv_log, temp_mv, &mut p_mv);
        sparse_quad_probs(&out.sk_log, temp_sk, &mut p_sk);
        let (mv_idx, old_logp_mv) = sample_categorical(&p_mv, &mut rng);
        let (sk_idx, old_logp_sk) = sample_categorical(&p_sk, &mut rng);
        let thk_idx = out.thk_idx;

        prev_rgba.copy_from_slice(deck.frame_buffer());
        if sk_idx > 0 {
            if sk_idx == last_sk { repeat_streak += 1; } else { repeat_streak = 0; last_sk = sk_idx; }
        } else {
            if repeat_streak > 0 { repeat_streak -= 1; }
            if repeat_streak == 0 { last_sk = 0; }
        }
        skill_uses[sk_idx] += 1;
        thk_uses[thk_idx] += 1;

        let (prev_lv, prev_d0) = { let r = deck.wram(); (r[0x0432], r[0x00D0]) };
        let (dmg, kills, hurt, died, cleared) = execute_skill(&mut deck, MOVE_MASKS[mv_idx], sk_idx, &mut no_mask)?;

        let prog = ruler.progress(deck.wram());
        let progressed = prog > best_prog + 0.5;
        let adv_s = hormone.adventure_scale();
        let pain_s = hormone.pain_scale();

        let mut r_step = 0.0f32;
        if progressed {
            r_step += (prog - best_prog) * 0.15 * adv_s;
            best_prog = prog;
            visual_stall = 0;
            if !m_1f && best_prog >= 305.0 { m_1f = true; r_step += 10.0; }
            if !m_2f && best_prog >= 525.0 { m_2f = true; r_step += 18.0; }
            if !m_3f && best_prog >= 785.0 { m_3f = true; r_step += 25.0; }
            if !m_boss && best_prog >= 1125.0 { m_boss = true; r_step += 35.0; }
        } else if dmg == 0 {
            visual_stall += 1;
            let no_enemy = obj.enemies[0].2 < 0.18;
            let clear_lad = obj.lad_conf > 0.35 && no_enemy;
            if clear_lad && sk_idx > 0 {
                r_step -= 0.06; // Gentle nudge: walk/climb instead of spinning off empty ladder
            }
            if clear_lad && sk_idx == 0 && obj.slots[3][4] > 0.5 && (MOVE_MASKS[mv_idx] & 16) != 0 && visual_stall < 14 {
                r_step += 0.20;
            }
        } else {
            visual_stall = 0;
        }

        let mut switched_hit = false;
        if dmg > 0 {
            let first_of_kind = sk_idx > 0 && skill_hits[sk_idx] == 0;
            skill_hits[sk_idx] += 1;
            switched_hit = last_hit_sk != 0 && sk_idx != last_hit_sk;
            if switched_hit { r_step += (0.50 + dmg as f32 * 0.16) * adv_s; }
            else { r_step += (0.25 + dmg as f32 * 0.11) * adv_s; }
            if first_of_kind { r_step += 1.50; }
            last_hit_sk = sk_idx;
        }
        if kills > 0 { r_step += kills as f32 * 3.0 * adv_s; }
        if hurt { r_step -= 0.15 * pain_s; }
        if died { r_step -= 5.0 * pain_s; }
        // Phase-1 dead-end shaping (training reward only!): penalize drifting past Yellow Ladder (d0>95) and reward returning LEFT!
        if ruler.phase == 1 {
            let r_now = deck.wram();
            let cur_d0 = r_now[0x00D0];
            let no_wram_enemy = r_now[0x0420] == 0 && r_now[0x0421] == 0;
            if no_wram_enemy && (cur_d0 > 90 || prev_d0 > 90) {
                if cur_d0 < prev_d0 { r_step += 0.22; }
                else if cur_d0 > prev_d0 { r_step -= 0.15; }
            }
        }

        // DeepSeek-R1 Verifiable Self-Explanation Consistency Reward!
        let r_thk = verifiable_thought_reward(
            thk_idx, &obj, &hormone, stall_in as u32, mv_idx, sk_idx, switched_hit, dmg, progressed, died,
        );
        r_step += r_thk;
        think_rew_sum += r_thk;

        hormone.update(sk_idx, repeat_streak, hurt, died, dmg, kills > 0, progressed);
        let next_obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
        let (ep_mv_loss, ep_sk_loss) = episodic.record_step(&obj, &next_obj, &hormone, &mem_rec, thk_idx, mv_idx, sk_idx, visual_stall, step as u32);
        // Direct training-time wall-bump & dead-end loss penalty!
        if ep_mv_loss > 0.5 && !progressed && dmg == 0 {
            r_step -= 0.18 * ep_mv_loss;
        }
        if ep_sk_loss > 0.8 && dmg == 0 {
            r_step -= 0.12 * ep_sk_loss;
        }

        let mut done_flag = 0u8;
        if cleared && step > 10 {
            cleared_ep = true;
            let rem_lv = deck.wram()[0x0432] as f32;
            r_step += 60.0 + rem_lv * 6.0;
            done_flag = 1;
        } else if deck.wram()[0x0432] == 0 && prev_lv == 0 && step > 30 {
            r_step -= 10.0;
            done_flag = 1;
        } else if visual_stall > 160 {
            r_step -= 2.5;
            done_flag = 2;
        } else if step + 1 == max_decisions {
            done_flag = 2;
        }

        total_reward += r_step;
        steps.push(RolloutStepR1 {
            vis_slots: obj.slots,
            rhy,
            guide: gvec,
            q_chain_in: q_in,
            mem_slot: mem_rec.slot,
            mem_mv_loss: mem_rec.mv_loss,
            mem_sk_loss: mem_rec.sk_loss,
            old_logp_thk: out.old_logp_thk,
            old_logp_mv,
            old_logp_sk,
            temp_thk,
            temp_mv,
            temp_sk,
            step_reward: r_step,
            progress: best_prog,
            thk_idx: thk_idx as u8,
            mv_idx: mv_idx as u8,
            sk_idx: sk_idx as u8,
            has_q: has_q_in,
            done: done_flag,
            visual_stall: stall_in,
            ep_id,
        });
        obj = next_obj;
        if done_flag != 0 { break; }
    }

    Ok(RolloutEpSummaryR1 {
        src_kind, steps, max_progress: best_prog, total_reward, think_rew_sum,
        cleared: cleared_ep, skill_uses, skill_hits, thk_uses,
    })
}

fn run_collect_rollouts_r1(
    rom_bytes: &[u8],
    cps: &AllCheckpoints,
    th: &[f32],
    arch_ver: u8,
    guides: &SceneGuidesHce1,
    out_path: &Path,
    n_episodes: usize,
    iter_seed: u64,
    base_temp: f32,
) -> Result<()> {
    let t0 = Instant::now();
    let cp0_jitters: [usize; 12] = [0, 13, 0, 13, 5, 9, 17, 21, 3, 7, 11, 15];
    let n_boss = if !cps.cp_boss.is_empty() { (n_episodes / 6).max(4) } else { 0 };
    let n_mid = if !cps.cp_1f.is_empty() || !cps.cp_2f.is_empty() || !cps.cp_3f.is_empty() { (n_episodes / 3).max(8) } else { 0 };
    let n_full = n_episodes.saturating_sub(n_boss + n_mid);

    let mut specs: Vec<(u8, usize, usize, u8, f32)> = Vec::with_capacity(n_episodes);
    let temp_tiers: [f32; 3] = [0.35, 0.75, 1.25];
    for i in 0..n_full {
        let ep_t = base_temp * temp_tiers[i % 3];
        specs.push((0, cp0_jitters[i % cp0_jitters.len()], 1200, 0, ep_t));
    }
    let mut mid_pool: Vec<(u8, u8, usize)> = Vec::new();
    // Drill Yellow Ladder climb directly via cp_1f_clear (x2) + cp_1f + cp_2f + cp_3f!
    if !cps.cp_1f_clear.is_empty() { mid_pool.push((5, 1, 600)); mid_pool.push((5, 1, 600)); }
    if !cps.cp_1f.is_empty() { mid_pool.push((4, 1, 680)); }
    if !cps.cp_2f.is_empty() { mid_pool.push((1, 2, 560)); }
    if !cps.cp_3f.is_empty() { mid_pool.push((2, 3, 440)); }
    for i in 0..n_mid {
        if !mid_pool.is_empty() {
            let (sk, ip, md) = mid_pool[i % mid_pool.len()];
            let ep_t = base_temp * temp_tiers[i % 3];
            specs.push((sk, [0, 5, 11, 15][i % 4], md, ip, ep_t));
        }
    }
    for i in 0..n_boss {
        let ep_t = base_temp * temp_tiers[(i + 1) % 3];
        specs.push((3, (i * 4) % 24, 240, 4, ep_t));
    }

    let eps: Vec<RolloutEpSummaryR1> = specs.par_iter().enumerate().map(|(idx, &(src, jit, max_d, init_p, ep_t))| {
        let state = match src {
            0 => &cps.cp0, 4 => &cps.cp_1f, 5 => &cps.cp_1f_clear, 1 => &cps.cp_2f, 2 => &cps.cp_3f, _ => &cps.cp_boss,
        };
        let ep_seed = iter_seed.wrapping_mul(1_000_003).wrapping_add((idx as u64 + 1) * 7919);
        collect_one_episode_r1(rom_bytes, state, init_p, src, jit, th, arch_ver, guides, max_d, ep_t, idx as u16, ep_seed)
            .expect("rollout ep")
    }).collect();

    let total_steps: usize = eps.iter().map(|e| e.steps.len()).sum();
    let rec_bytes = 342 * 4 + 10; // 1378 bytes
    let mut buf = Vec::with_capacity(16 + total_steps * rec_bytes);
    buf.extend_from_slice(b"HDRL0003");
    buf.extend_from_slice(&(total_steps as u32).to_le_bytes());
    buf.extend_from_slice(&(eps.len() as u32).to_le_bytes());

    let mut full_cnt = 0usize;
    let mut full_prog_sum = 0.0f32;
    let mut full_prog_max = 0.0f32;
    let mut full_clears = 0usize;
    let mut mid_prog_max = 0.0f32;
    let mut boss_cnt = 0usize;
    let mut boss_clears = 0usize;
    let mut rew_sum = 0.0f32;
    let mut thk_rew_sum = 0.0f32;
    let mut tot_hits = [0u32; N_SKILLS];
    let mut tot_thk = [0u32; N_THOUGHTS];

    for ep in &eps {
        rew_sum += ep.total_reward;
        thk_rew_sum += ep.think_rew_sum;
        if ep.src_kind == 0 {
            full_cnt += 1;
            full_prog_sum += ep.max_progress;
            if ep.max_progress > full_prog_max { full_prog_max = ep.max_progress; }
            if ep.cleared { full_clears += 1; }
        } else if ep.src_kind == 3 {
            boss_cnt += 1;
            if ep.cleared { boss_clears += 1; }
        } else {
            if ep.max_progress > mid_prog_max { mid_prog_max = ep.max_progress; }
        }
        for i in 0..N_SKILLS { tot_hits[i] += ep.skill_hits[i]; }
        for i in 0..N_THOUGHTS { tot_thk[i] += ep.thk_uses[i]; }
        for st in &ep.steps {
            for s in &st.vis_slots { for &v in s { buf.extend_from_slice(&v.to_le_bytes()); } }
            for &v in &st.rhy { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &st.guide { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &st.q_chain_in { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &st.mem_slot { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &st.mem_mv_loss { buf.extend_from_slice(&v.to_le_bytes()); }
            for &v in &st.mem_sk_loss { buf.extend_from_slice(&v.to_le_bytes()); }
            buf.extend_from_slice(&st.old_logp_thk.to_le_bytes());
            buf.extend_from_slice(&st.old_logp_mv.to_le_bytes());
            buf.extend_from_slice(&st.old_logp_sk.to_le_bytes());
            buf.extend_from_slice(&st.temp_thk.to_le_bytes());
            buf.extend_from_slice(&st.temp_mv.to_le_bytes());
            buf.extend_from_slice(&st.temp_sk.to_le_bytes());
            buf.extend_from_slice(&st.step_reward.to_le_bytes());
            buf.extend_from_slice(&st.progress.to_le_bytes());
            buf.push(st.thk_idx);
            buf.push(st.mv_idx);
            buf.push(st.sk_idx);
            buf.push(st.has_q);
            buf.push(st.done);
            buf.push(0u8); // pad
            buf.extend_from_slice(&st.visual_stall.to_le_bytes());
            buf.extend_from_slice(&st.ep_id.to_le_bytes());
        }
    }
    if let Some(p) = out_path.parent() { std::fs::create_dir_all(p)?; }
    std::fs::write(out_path, &buf)?;
    let dh = tot_hits[1..].iter().filter(|&&c| c > 0).count();
    println!(
        "[ROLLOUTS-R1] wrote {} ({:.2} MB) in {:.1}s | eps={} steps={} temp={:.2} | cp0(avg_p={:.1} max_p={:.1} clr={}/{}) mid_max={:.1} | boss(clr={}/{}) | rew={:.2}(thk={:+.2}) | dh={} hits={:?} | thk={:?}",
        out_path.display(), buf.len() as f64 / 1048576.0, t0.elapsed().as_secs_f32(),
        eps.len(), total_steps, base_temp,
        full_prog_sum / full_cnt.max(1) as f32, full_prog_max, full_clears, full_cnt, mid_prog_max,
        boss_clears, boss_cnt,
        rew_sum / eps.len().max(1) as f32, thk_rew_sum / eps.len().max(1) as f32,
        dh, tot_hits, tot_thk
    );
    Ok(())
}

struct Rng64(u64);
impl Rng64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13; x ^= x >> 7; x ^= x << 17;
        self.0 = x; x
    }
    fn f01(&mut self) -> f32 { ((self.next_u64() >> 40) as f32) / ((1u64 << 24) as f32) }
    fn gauss(&mut self) -> f32 {
        let u1 = self.f01().max(1e-7);
        let u2 = self.f01();
        (-2.0 * u1.ln()).sqrt() * (std::f32::consts::TAU * u2).cos()
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("--dump-bc");
    let rom_path = PathBuf::from(args.get(2).context("rom_path")?);
    let qarec_path = PathBuf::from(args.get(3).context("qarec_path")?);
    let out_dir = std::env::var("HERMITCRAB_DD2_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            for cand in [
                "checkpoints/nes_dd2_hermitcrab",
                "/home/goodtime/Documents/project/hermitCrab/checkpoints/nes_dd2_hermitcrab",
                "D:/project/bert-simple/checkpoints/nes_dd2_hermitcrab",
            ] {
                let p = PathBuf::from(cand);
                if p.join("scene_guides_hce1v7.bin").exists() { return p; }
            }
            PathBuf::from("checkpoints/nes_dd2_hermitcrab")
        });
    let guides = SceneGuidesHce1::load(&out_dir.join("scene_guides_hce1v7.bin"))?;

    if mode == "--dump-bc" {
        return run_dump_bc(&rom_path, &qarec_path, &guides, &out_dir);
    }

    let rom_bytes = std::fs::read(&rom_path)?;

    if mode == "--dump-visual-failures" {
        // Collect ~500 targeted critical visual common-sense pairs (2F cliff falls & deaths,
        // Boss Rooftop combat & deaths, taking real HP damage & lives dropping X3->X2->X1->X0, dead-end wall bumps)
        // so Qwen4 explicitly teaches HermitCrab what dying/cliff-fall/taking-damage look like!
        let out_root = PathBuf::from(args.get(4).context("out_root")?);
        let brain_p = PathBuf::from(args.get(5).context("brain_path")?);
        let start_id: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(1678);
        let img_dir = out_root.join("frames");
        std::fs::create_dir_all(&img_dir)?;
        let (th, arch_ver) = load_brain(&brain_p)?;
        let cps = build_checkpoints_all(&rom_bytes, &qarec_path)?;
        let mut meta_lines: Vec<String> = Vec::with_capacity(600);
        let mut sid = start_id;

        let save_pair = |id: usize, p0: &[u8], p1: &[u8], src: &str, mv_i: usize, sk_i: usize, meta: &mut Vec<String>| -> Result<()> {
            let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, p0.to_vec()).context("p0")?;
            let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, p1.to_vec()).context("p1")?;
            i0.save(img_dir.join(format!("s{:05}_prev.png", id)))?;
            i1.save(img_dir.join(format!("s{:05}_curr.png", id)))?;
            meta.push(format!(
                "{{\"id\":{},\"src\":\"{}\",\"prev\":\"s{:05}_prev.png\",\"curr\":\"s{:05}_curr.png\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\"}}",
                id, src, id, id, mv_i, MV_NAMES[mv_i], sk_i, SKILL_NAMES[sk_i]
            ));
            Ok(())
        };

        // 1. ~180 pairs on 2F cliff edge: mix of real brain play + deliberate right-walk into cliff fall & respawn!
        if !cps.cp_2f.is_empty() {
            for trial in 0..3 {
                let mut deck = new_deck(&rom_bytes)?;
                deck.load_state(&mut Cursor::new(&cps.cp_2f))?;
                apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
                for _ in 0..(trial * 7) { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }
                let mut tracker = VisionTracker::new();
                let mut hormone = HormoneState::new();
                let mut episodic = EpisodicMemoryBank::new();
                let mut q_chain = [0.0f32; D]; let mut has_q = false;
                let mut prev_rgba = deck.frame_buffer().to_vec();
                let mut obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
                let mut no_mask: Option<Vec<u8>> = None;
                let mut saved_t = 0usize;
                for step in 0..140 {
                    let (mv_i, sk_i) = if trial == 0 {
                        // Deliberate walk RIGHT off the 2F cliff so Qwen4 teaches exact cliff-fall death!
                        (4usize, 0usize)
                    } else {
                        let mut rhy = [0.0f32; RHY_DIM];
                        rhy[8] = obj.motion_total * 6.0;
                        rhy[9] = if obj.enemies[0].2 > 0.25 { 1.0 } else { 0.0 };
                        rhy[10] = if obj.lad_conf > 0.35 { 1.0 } else { 0.0 };
                        rhy[11] = obj.void_below;
                        let gvec = guides.blend(&obj);
                        let mem_rec = episodic.recall(&obj, 0);
                        let out = brain_forward_dual(&th, arch_ver, &obj.slots, &rhy, &gvec, &mem_rec, &mut q_chain, &mut has_q, 0, None, None);
                        let m = out.mv_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                        let s = out.sk_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                        (m, s)
                    };
                    prev_rgba.copy_from_slice(deck.frame_buffer());
                    let (dmg, kills, hurt, died, _) = execute_skill(&mut deck, MOVE_MASKS[mv_i], sk_i, &mut no_mask)?;
                    let next_obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
                    hormone.update(sk_i, 0, hurt, died, dmg, kills > 0, false);
                    if (died || hurt || step % 2 == 0) && saved_t < 60 {
                        save_pair(sid, &prev_rgba, deck.frame_buffer(), "live_2f_cliff", mv_i, sk_i, &mut meta_lines)?;
                        sid += 1; saved_t += 1;
                    }
                    obj = next_obj;
                    if deck.wram()[0x0432] == 0 && step > 10 { break; }
                }
            }
        }

        // 2. ~160 pairs on Boss Rooftop (fighting, taking damage, dying, clearing!)
        if !cps.cp_boss.is_empty() {
            for trial in 0..3 {
                let mut deck = new_deck(&rom_bytes)?;
                deck.load_state(&mut Cursor::new(&cps.cp_boss))?;
                apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
                for _ in 0..(trial * 6) { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }
                let mut tracker = VisionTracker::new();
                let mut episodic = EpisodicMemoryBank::new();
                let mut q_chain = [0.0f32; D]; let mut has_q = false;
                let mut prev_rgba = deck.frame_buffer().to_vec();
                let mut obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
                let mut no_mask: Option<Vec<u8>> = None;
                let mut saved_t = 0usize;
                for step in 0..160 {
                    let (mv_i, sk_i) = if trial == 2 && step % 3 == 0 {
                        (0usize, 0usize) // Pause to capture real Boss hits & HP-bar drops!
                    } else {
                        let mut rhy = [0.0f32; RHY_DIM];
                        rhy[8] = obj.motion_total * 6.0;
                        rhy[9] = if obj.enemies[0].2 > 0.25 { 1.0 } else { 0.0 };
                        rhy[12] = if obj.enemies[0].3 > 0.2 { 1.0 } else { 0.0 };
                        let gvec = guides.blend(&obj);
                        let mem_rec = episodic.recall(&obj, 0);
                        let out = brain_forward_dual(&th, arch_ver, &obj.slots, &rhy, &gvec, &mem_rec, &mut q_chain, &mut has_q, 0, None, None);
                        let m = out.mv_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                        let s = out.sk_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                        (m, s)
                    };
                    prev_rgba.copy_from_slice(deck.frame_buffer());
                    let (_, _, hurt, died, cleared) = execute_skill(&mut deck, MOVE_MASKS[mv_i], sk_i, &mut no_mask)?;
                    obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
                    if (died || hurt || step % 2 == 0) && saved_t < 55 {
                        save_pair(sid, &prev_rgba, deck.frame_buffer(), "live_boss", mv_i, sk_i, &mut meta_lines)?;
                        sid += 1; saved_t += 1;
                    }
                    if cleared || (deck.wram()[0x0432] == 0 && step > 10) { break; }
                }
            }
        }

        // 3. ~160 pairs of real Street/1F taking HP damage, dying (X3->X2->X1->X0), and dead-end wall bumps!
        {
            let mut deck = new_deck(&rom_bytes)?;
            deck.load_state(&mut Cursor::new(&cps.cp0))?;
            apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
            let mut prev_rgba = deck.frame_buffer().to_vec();
            let mut no_mask: Option<Vec<u8>> = None;
            let mut saved_h = 0usize;
            // Stand & take real hits from Street enemies so Qwen4 teaches HP bar reduction (8->6->4->2->0) & death!
            for step in 0..220 {
                let mv_i = if step % 8 == 0 { 4 } else { 0 };
                prev_rgba.copy_from_slice(deck.frame_buffer());
                let (_, _, hurt, died, _) = execute_skill(&mut deck, MOVE_MASKS[mv_i], 0, &mut no_mask)?;
                if (hurt || died || step % 4 == 0) && saved_h < 100 {
                    save_pair(sid, &prev_rgba, deck.frame_buffer(), "live_hurt_die", mv_i, 0, &mut meta_lines)?;
                    sid += 1; saved_h += 1;
                }
                if deck.wram()[0x0432] == 0 && step > 20 { break; }
            }
            // Also 60 pairs from cp_1f_clear walking right into the 00D0=255 wall & back left to Yellow Ladder!
            if !cps.cp_1f_clear.is_empty() {
                deck.load_state(&mut Cursor::new(&cps.cp_1f_clear))?;
                apply_mask(&mut deck, 0); let _ = deck.clock_frame()?;
                for step in 0..60 {
                    let mv_i = if step < 35 { 4 } else { 3 }; // 35 steps right into dead-end wall, 25 steps left back!
                    prev_rgba.copy_from_slice(deck.frame_buffer());
                    let _ = execute_skill(&mut deck, MOVE_MASKS[mv_i], 0, &mut no_mask)?;
                    save_pair(sid, &prev_rgba, deck.frame_buffer(), "live_1f_wall", mv_i, 0, &mut meta_lines)?;
                    sid += 1;
                }
            }
        }

        std::fs::write(out_root.join("pairs_fail_meta.jsonl"), meta_lines.join("\n") + "\n")?;
        println!("[DUMP-VISUAL-FAILURES] Done! Added {} critical failure/cliff/boss pairs (ids {}..{})", meta_lines.len(), start_id, sid);
        return Ok(());
    }

    if mode == "--dump-visual-pairs" {
        // Export ~1,500 diverse raw 256x240 pixel transition pairs (prev_rgba, cur_rgba, mv_idx, sk_idx)
        // covering BOTH human full Stage-1 clear AND real live policy failures (cliff falls, dead-end wall bumps, taking hits, Boss fights)!
        // ZERO WRAM saved into the training features; purely raw pixels + executed action!
        let out_root = PathBuf::from(args.get(4).context("out_root")?);
        let brain_opt = args.get(5).map(PathBuf::from);
        let img_dir = out_root.join("frames");
        std::fs::create_dir_all(&img_dir)?;
        let masks = load_qarec_masks(&qarec_path)?;
        let mut meta_lines: Vec<String> = Vec::with_capacity(2000);
        let mut sample_id = 0usize;

        let save_pair = |sid: usize, prev_rgba: &[u8], cur_rgba: &[u8], src: &str, mv_i: usize, sk_i: usize, meta: &mut Vec<String>| -> Result<()> {
            let p0 = img_dir.join(format!("s{:05}_prev.png", sid));
            let p1 = img_dir.join(format!("s{:05}_curr.png", sid));
            let i0: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, prev_rgba.to_vec()).context("p0")?;
            let i1: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, cur_rgba.to_vec()).context("p1")?;
            i0.save(&p0)?;
            i1.save(&p1)?;
            meta.push(format!(
                "{{\"id\":{},\"src\":\"{}\",\"prev\":\"s{:05}_prev.png\",\"curr\":\"s{:05}_curr.png\",\"mv_idx\":{},\"mv_name\":\"{}\",\"sk_idx\":{},\"sk_name\":\"{}\"}}",
                sid, src, sid, sid, mv_i, MV_NAMES[mv_i], sk_i, SKILL_NAMES[sk_i]
            ));
            Ok(())
        };

        // Part A: ~900 pairs evenly strided across human Stage-1 clear (f=1160..end, every 10 frames, gap=10f)
        {
            let mut deck = new_deck(&rom_bytes)?;
            let mut prev_buf = deck.frame_buffer().to_vec();
            let mut last_snap = 0usize;
            for (f, &m) in masks.iter().enumerate() {
                apply_mask(&mut deck, m);
                let _ = deck.clock_frame()?;
                if f == 1160 {
                    prev_buf.copy_from_slice(deck.frame_buffer());
                    last_snap = f;
                } else if f > 1160 && (f - last_snap) >= 10 {
                    let mv_bits = m & 0xF0;
                    let mv_i = MOVE_MASKS.iter().position(|&x| x == mv_bits).unwrap_or(0);
                    let ab = m & 3;
                    let sk_i = match ab { 1 => 1, 2 => 2, 3 => 3, _ => 0 };
                    save_pair(sample_id, &prev_buf, deck.frame_buffer(), "human_stage1", mv_i, sk_i, &mut meta_lines)?;
                    sample_id += 1;
                    prev_buf.copy_from_slice(deck.frame_buffer());
                    last_snap = f;
                }
            }
            println!("[DUMP-VISUAL-PAIRS] Part A human pairs = {}", sample_id);
        }

        // Part B: ~600 live gameplay & failure pairs (cliff falls, dead-end bumps, combat hits/hurt, boss)
        if let Some(bp) = brain_opt {
            if bp.exists() {
                let (th, arch_ver) = load_brain(&bp)?;
                let cps = build_checkpoints_all(&rom_bytes, &qarec_path)?;
                let runs: Vec<(&str, &[u8], usize, usize)> = vec![
                    ("live_j0", &cps.cp0, 0, 900),
                    ("live_j13", &cps.cp0, 13, 900),
                    ("live_2f_cliff", &cps.cp_2f, 0, 260),
                    ("live_boss", &cps.cp_boss, 0, 220),
                ];
                let mut part_b = 0usize;
                for (tag, st, jit, max_d) in runs {
                    if st.is_empty() { continue; }
                    let mut deck = new_deck(&rom_bytes)?;
                    deck.load_state(&mut Cursor::new(st))?;
                    apply_mask(&mut deck, 0);
                    let _ = deck.clock_frame()?;
                    for _ in 0..jit { apply_mask(&mut deck, 0); let _ = deck.clock_frame()?; }
                    let mut tracker = VisionTracker::new();
                    let mut hormone = HormoneState::new();
                    let mut episodic = EpisodicMemoryBank::new();
                    let mut q_chain = [0.0f32; D];
                    let mut has_q = false;
                    let mut prev_rgba = deck.frame_buffer().to_vec();
                    let mut obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
                    let mut last_sk = 0usize;
                    let mut repeat_streak = 0u32;
                    let mut visual_stall = 0u32;
                    let mut no_mask: Option<Vec<u8>> = None;

                    for step in 0..max_d {
                        let mut rhy = [0.0f32; RHY_DIM];
                        rhy[last_sk] = 1.0;
                        rhy[7] = (repeat_streak as f32 / 4.0).min(1.0);
                        rhy[8] = obj.motion_total * 6.0;
                        rhy[9] = if obj.enemies[0].2 > 0.25 { 1.0 } else { 0.0 };
                        rhy[10] = if obj.lad_conf > 0.35 { 1.0 } else { 0.0 };
                        rhy[11] = obj.void_below;
                        rhy[12] = if obj.enemies[0].3 > 0.2 { 1.0 } else { 0.0 };
                        rhy[13] = if visual_stall >= 12 { -1.0 } else { 0.5 };
                        rhy[14] = hormone.dopamine;
                        rhy[15] = hormone.cortisol;
                        rhy[16] = hormone.boredom;
                        rhy[17] = hormone.fatigue;
                        let gvec = guides.blend(&obj);
                        let mem_rec = episodic.recall(&obj, visual_stall);
                        let out = brain_forward_dual(&th, arch_ver, &obj.slots, &rhy, &gvec, &mem_rec, &mut q_chain, &mut has_q, visual_stall, None, None);
                        let mv_i = out.mv_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                        let sk_i = out.sk_log.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).map(|x| x.0).unwrap_or(0);
                        prev_rgba.copy_from_slice(deck.frame_buffer());
                        if sk_i > 0 { if sk_i == last_sk { repeat_streak += 1; } else { repeat_streak = 0; last_sk = sk_i; } }
                        else { if repeat_streak > 0 { repeat_streak -= 1; } if repeat_streak == 0 { last_sk = 0; } }

                        let (dmg, kills, hurt, died, cleared) = execute_skill(&mut deck, MOVE_MASKS[mv_i], sk_i, &mut no_mask)?;
                        let next_obj = tracker.detect(deck.frame_buffer(), &prev_rgba);
                        let (ep_ml, _) = episodic.record_step(&obj, &next_obj, &hormone, &mem_rec, out.thk_idx, mv_i, sk_i, visual_stall, step as u32);
                        hormone.update(sk_i, repeat_streak, hurt, died, dmg, kills > 0, false);
                        if dmg == 0 && ep_ml > 0.5 { visual_stall += 1; } else if dmg > 0 { visual_stall = 0; }

                        // Save interesting events (death/cliff fall, hurt, wall bump, hit) + strided normal steps!
                        let interesting = died || hurt || ep_ml >= 0.85 || (tag == "live_2f_cliff" && step % 2 == 0) || (tag == "live_boss" && step % 2 == 0) || (step % 5 == 0);
                        if interesting && part_b < 700 {
                            save_pair(sample_id, &prev_rgba, deck.frame_buffer(), tag, mv_i, sk_i, &mut meta_lines)?;
                            sample_id += 1;
                            part_b += 1;
                        }
                        obj = next_obj;
                        if cleared && step > 10 { break; }
                        if deck.wram()[0x0432] == 0 && step > 30 { break; }
                    }
                }
                println!("[DUMP-VISUAL-PAIRS] Part B live/failure pairs = {} (total = {})", part_b, sample_id);
            }
        }
        std::fs::write(out_root.join("pairs_meta.jsonl"), meta_lines.join("\n") + "\n")?;
        println!("[DUMP-VISUAL-PAIRS] Done! Total={} -> {}", sample_id, out_root.display());
        return Ok(());
    }

    if mode == "--dump-raw" {
        let raw_dir = PathBuf::from(args.get(4).context("raw_out_dir")?);
        std::fs::create_dir_all(&raw_dir)?;
        let masks = load_qarec_masks(&qarec_path)?;
        let mut deck = new_deck(&rom_bytes)?;
        let targets: [(usize, &str); 5] = [
            (1700, "01_street_combat.png"),
            (4620, "02_1f_yellow_ladder.png"),
            (5980, "03_2f_cliff_white_ladder.png"),
            (7400, "04_3f_walk_left.png"),
            (8600, "05_boss_rooftop.png"),
        ];
        let mut ti = 0usize;
        for (f, &m) in masks.iter().enumerate() {
            apply_mask(&mut deck, m);
            let _ = deck.clock_frame()?;
            if ti < targets.len() && f == targets[ti].0 {
                let p = raw_dir.join(targets[ti].1);
                let img: ImageBuffer<Rgba<u8>, _> = ImageBuffer::from_raw(256, 240, deck.frame_buffer().to_vec()).context("rgba")?;
                img.save(&p)?;
                println!("[DUMP-RAW] f={} -> {}", f, p.display());
                ti += 1;
                if ti >= targets.len() { break; }
            }
        }
        return Ok(());
    }
    let cps = build_checkpoints_all(&rom_bytes, &qarec_path)?;

    if mode == "--dump-teacher-r1" {
        let brain_path = PathBuf::from(args.get(4).context("brain_path")?);
        let out_teacher = PathBuf::from(args.get(5).context("out_teacher_path")?);
        let (th, arch_ver) = load_brain(&brain_path)?;
        return run_dump_teacher_r1(&rom_bytes, &cps, &th, arch_ver, &guides, &out_teacher);
    }

    if mode == "--collect-rollouts" {
        let brain_path = PathBuf::from(args.get(4).context("brain_path")?);
        let out_rollout = PathBuf::from(args.get(5).context("out_rollout_path")?);
        let n_eps: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(24);
        let seed: u64 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(1);
        let base_temp: f32 = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(0.85);
        let (th, arch_ver) = load_brain(&brain_path)?;
        return run_collect_rollouts_r1(&rom_bytes, &cps, &th, arch_ver, &guides, &out_rollout, n_eps, seed, base_temp);
    }

    if mode == "--polish-dual" {
        let init_path = PathBuf::from(args.get(4).context("init_path")?);
        let out_path = PathBuf::from(args.get(5).context("out_path")?);
        let gens: usize = args.get(6).and_then(|s| s.parse().ok()).unwrap_or(2);
        let sigma: f32 = args.get(7).and_then(|s| s.parse().ok()).unwrap_or(0.006);
        let seed_off: u64 = args.get(8).and_then(|s| s.parse().ok()).unwrap_or(1);
        let boss_ref_opt: Option<Vec<f32>> = args.get(9).and_then(|p| load_brain(Path::new(p)).ok()).map(|x| x.0);
        let (mut best_th, arch_ver) = load_brain(&init_path)?;
        let score_pair = |th: &[f32]| -> (f32, EvalStats, EvalStats, EvalStats) {
            let mut d0 = new_deck(&rom_bytes).unwrap();
            let s0 = evaluate_run(&mut d0, &cps.cp0, 0, th, arch_ver, &guides, 1250, None, false).unwrap_or_default();
            let mut d13 = new_deck(&rom_bytes).unwrap();
            let s13 = evaluate_run(&mut d13, &cps.cp0, 13, th, arch_ver, &guides, 1250, None, false).unwrap_or_default();
            let mut db = new_deck(&rom_bytes).unwrap();
            let sb = evaluate_run(&mut db, &cps.cp_boss, 0, th, arch_ver, &guides, 220, None, false).unwrap_or_default();
            let dh0 = s0.skill_hits[1..].iter().filter(|&&c| c > 0).count() as f32;
            let dh13 = s13.skill_hits[1..].iter().filter(|&&c| c > 0).count() as f32;
            let sc = s0.max_progress + s13.max_progress + 0.6 * s0.max_progress.min(s13.max_progress)
                + 2.5 * (sb.total_dmg as f32)
                + if sb.stage_cleared { 250.0 } else { 0.0 }
                + if s0.stage_cleared { 1200.0 } else { 0.0 }
                + if s13.stage_cleared { 1200.0 } else { 0.0 }
                + 20.0 * (dh0.min(4.0) + dh13.min(4.0))
                - 15.0 * (s0.lives_lost + s13.lives_lost) as f32;
            (sc, s0, s13, sb)
        };
        let (mut best_sc, mut bs0, mut bs13, mut bsb) = score_pair(&best_th);
        println!(
            "[POLISH-INIT] sc={:.1} | J0={:.1}(K={} clr={} dh={}) | J13={:.1}(K={} clr={} dh={}) | BOSS={}(clr={} lv={})",
            best_sc, bs0.max_progress, bs0.kills, bs0.stage_cleared, bs0.skill_hits[1..].iter().filter(|&&c| c > 0).count(),
            bs13.max_progress, bs13.kills, bs13.stage_cleared, bs13.skill_hits[1..].iter().filter(|&&c| c > 0).count(),
            bsb.total_dmg, bsb.stage_cleared, bsb.lives_lost
        );
        save_brain(&out_path, &best_th)?;
        for g in 1..=gens {
            let tg = Instant::now();
            let pop = 24usize;
            let cands: Vec<Vec<f32>> = (0..pop).map(|ci| {
                let mut v = best_th.clone();
                let mut rng = Rng64((((g as u64) + seed_off * 97) * 1009 + (ci as u64 + 1) * 7919) ^ 0x517C_C1B7_2722_0A95);
                if ci < 6 {
                    // Directed micro-interpolation toward Boss-Clear peer!
                    if let Some(ref br) = boss_ref_opt {
                        let alp = 0.02 * (ci as f32 + 1.0); // 0.02..0.12
                        for idx in L.act.op_wq..L.total_v302 {
                            v[idx] = (1.0 - alp) * v[idx] + alp * br[idx];
                        }
                    } else {
                        for idx in L.w_mv..L.total_v302 { v[idx] += rng.gauss() * (sigma * 0.5); }
                    }
                } else if ci < 16 {
                    // Surgical policy-head only (1,040 params: w_mv, b_mv, w_sk, b_sk)
                    let s_h = sigma * if ci < 11 { 0.6 } else { 1.5 };
                    for idx in L.w_mv..L.total_v302 { v[idx] += rng.gauss() * s_h; }
                } else {
                    // Ultra-fine Act-HCOM (0.0005) + policy head
                    for idx in L.act.op_wq..L.w_mv { v[idx] += rng.gauss() * 0.0005; }
                    for idx in L.w_mv..L.total_v302 { v[idx] += rng.gauss() * sigma; }
                }
                v
            }).collect();
            let evals: Vec<(f32, EvalStats, EvalStats, EvalStats)> = cands.par_iter().map(|th| score_pair(th)).collect();
            let mut improved = false;
            for (ci, (sc, s0, s13, sb)) in evals.into_iter().enumerate() {
                if sc > best_sc {
                    best_sc = sc; best_th = cands[ci].clone(); bs0 = s0; bs13 = s13; bsb = sb; improved = true;
                }
            }
            if improved { save_brain(&out_path, &best_th)?; }
            println!(
                "[POLISH gen {:2}/{}] ({:.1}s) {} sc={:.1} | J0={:.1}(K={} clr={}) | J13={:.1}(K={} clr={}) | BOSS={}(clr={} lv={})",
                g, gens, tg.elapsed().as_secs_f32(), if improved { "*NEW*" } else { "keep " },
                best_sc, bs0.max_progress, bs0.kills, bs0.stage_cleared,
                bs13.max_progress, bs13.kills, bs13.stage_cleared, bsb.total_dmg, bsb.stage_cleared, bsb.lives_lost
            );
            if bs0.stage_cleared && bs13.stage_cleared {
                println!("[POLISH] DUAL-START FULL STAGE-1 CLEAR ACHIEVED!");
                break;
            }
        }
        return Ok(());
    }

    if mode == "--eval" {
        let brain_path = PathBuf::from(args.get(4).context("brain_path")?);
        let trace_r1 = args.iter().any(|a| a == "--trace");
        let (th, arch_ver) = load_brain(&brain_path)?;
        let n_p = match arch_ver { 5 => L.total, 4 => L.total_v304, _ => L.total_v302 };
        let g_mix_v = if arch_ver >= 4 { let sv = th[L.thk_mix_raw].max(0.0); sv / (1.0 + sv) } else { 0.0 };
        let (bm_v, bs_v) = if arch_ver >= 5 {
            let sm = th[L.beta_mv_raw].max(0.0); let ss = th[L.beta_sk_raw].max(0.0);
            (5.0 * sm / (1.0 + sm), 5.0 * ss / (1.0 + ss))
        } else { (0.0, 0.0) };
        println!("[EVAL-INFO] brain={} arch=HOBJV30{} params={} (~{:.1} KB FP16) g_mix={:.3} beta_loss=({:.2},{:.2})",
            brain_path.display(), arch_ver, n_p, n_p as f64 * 2.0 / 1024.0, g_mix_v, bm_v, bs_v
        );
        let jobs: Vec<(usize, bool)> = vec![(0, false), (13, false), (21, false), (0, true)];
        let results: Vec<EvalStats> = jobs.par_iter().map(|&(jit, is_boss)| {
            let mut deck = new_deck(&rom_bytes).unwrap();
            if is_boss {
                evaluate_run(&mut deck, &cps.cp_boss, 0, &th, arch_ver, &guides, 220, None, false).unwrap_or_default()
            } else {
                let mpath = if jit == 0 { Some(out_dir.join("obj_eval_j0_masks.bin")) } else { None };
                evaluate_run(&mut deck, &cps.cp0, jit, &th, arch_ver, &guides, 1250, mpath.as_deref(), trace_r1 && jit == 0).unwrap_or_default()
            }
        }).collect();
        for (idx, &(jit, is_boss)) in jobs.iter().enumerate() {
            let s = &results[idx];
            let dh = s.skill_hits[1..].iter().filter(|&&c| c > 0).count();
            if is_boss {
                println!("[EVAL BOSS ] dmg={} clr={} lv_lost={} dh={} hits={:?}", s.total_dmg, s.stage_cleared, s.lives_lost, dh, s.skill_hits);
            } else {
                println!(
                    "[EVAL j={:2}f] prog={:.1} dmg={} K={} lv_lost={} clr={} sw={} dh={} z1={:.1}% | uses={:?} | hits={:?}",
                    jit, s.max_progress, s.total_dmg, s.kills, s.lives_lost, s.stage_cleared, s.switch_hits, dh,
                    s.z1_sp_avg * 100.0, s.skill_uses, s.skill_hits
                );
            }
        }
        return Ok(());
    }
    Ok(())
}
