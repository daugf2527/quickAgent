//! Unified Cross-Modal Distilled Reasoning Layer (`HCRL1` — Vector Chain-of-Thought).
//!
//! Unifies ALL frozen Hippocampuses (`HCE1` Text Ear, `HCV1` Vision Eye, `HCR3` Mouth, SQLite Memory)
//! purely inside the shared unit sphere `S^{127}` — ZERO vocabulary binding, ZERO Softmax dilution,
//! ZERO blind cross-space residual addition (`x + Attn(x)`):
//!
//!   - Input:
//!       * `goal_128d`: User goal encoded by frozen Text Hippocampus (`HCE1`).
//!       * `slots`: Up to 32 heterogeneous evidence slots `(vec_128d, role_id, meta_4f)` where:
//!           - `role = 0`: `GOAL`
//!           - `role = 1`: `TEXT_RULE_FACT` (Blueprint rule / causal fact / safety constraint)
//!           - `role = 2`: `VISION_OBJ` (visible UI element patch key from frozen `HCV1` + `(cx, cy, w, h)`)
//!           - `role = 3`: `HISTORY_DONE` (already completed action/state for leave-one-out diff!)
//!   - Core Computation (`T = 3` iterative non-residual sparse `ReLU²` thought hops):
//!       * Each slot enters via its own dedicated role projection `W_role[role]` (no cross-space adding).
//!       * At each thought hop `t = 0..T`:
//!           - Multi-head **sparse centered `ReLU²` attention** (`a = ReLU(dot/sqrt(hd) - 0.25)^2`,
//!             normalized by `sum(a) + 1.0`, ZERO Softmax!): irrelevant widgets/distractors/antonyms
//!             stay strictly `0.000` silent!
//!           - Explicit non-residual state transition:
//!             `h_{t+1} = RMSNorm(Cell_t([h_t, rel_readout_t, goal_proj]))` (`0.5 * ReLU(x)^2` FFN).
//!   - Outputs (simultaneously driving Eye `HCV1` AND Mouth `HCR3`):
//!       1. `decision`: `ACT_DIRECT` | `ACT_PREREQ` | `BLOCK_CONFLICT` | `ANSWER_TEXT` | `ASK_TEACHER`
//!       2. `q_visual_target` (`128D` unit vector -> fed directly into `VisionHippo::ground_intent`!)
//!       3. `q_mouth_conclusion` (`128D` unit vector -> for Mouth Hippocampus / keyword readout!)
//!       4. `slot_scores` (per-slot sparse `ReLU²` evidence importance -> selects exact supporting
//!          rules/facts/visual objects to hand to the Mouth Hippocampus!)
//!       5. `hop_traces` (`[T][N]` attention energy per hop -> transparent vector Chain-of-Thought!)

use std::fs::File;
use std::io::{BufReader, Read};
#[cfg(test)]
use std::io::Write;
use std::path::Path;

pub const HCRL1_MAGIC: &[u8; 4] = b"HRL1";
pub const HCRL1_VERSION: u32 = 1;
pub const HCRL1_VERSION_V2: u32 = 2;
const RMS_EPS: f32 = 1e-6;
const SPARSE_ATTN_OFFSET: f32 = 0.25;
const PTR_OFFSET: f32 = 0.10;
const PTR_FALLBACK_ALPHA: f32 = 0.10;

pub const ROLE_GOAL: usize = 0;
pub const ROLE_TEXT_RULE: usize = 1;
pub const ROLE_VISION_OBJ: usize = 2;
pub const ROLE_HISTORY_DONE: usize = 3;

pub const DECISION_NAMES: [&str; 5] = [
    "ACT_DIRECT",
    "ACT_PREREQ",
    "BLOCK_CONFLICT",
    "ANSWER_TEXT",
    "ASK_TEACHER",
];

#[inline]
fn f16_to_f32(bits: u16) -> f32 {
    let sign = ((bits as u32) & 0x8000) << 16;
    let exp = ((bits as u32) >> 10) & 0x1F;
    let mant = (bits as u32) & 0x03FF;
    let f32_bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e = 127 - 14;
            while (m & 0x0400) == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x03FF;
            sign | (e << 23) | (m << 13)
        }
    } else if exp == 31 {
        sign | 0x7F80_0000 | (mant << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (mant << 13)
    };
    f32::from_bits(f32_bits)
}

#[cfg(test)]
fn f32_to_f16(v: f32) -> u16 {
    let bits = v.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    let mant = (bits & 0x007F_FFFF) >> 13;
    if exp <= 0 {
        sign
    } else if exp >= 31 {
        sign | 0x7C00
    } else {
        sign | ((exp as u16) << 10) | (mant as u16)
    }
}

fn read_u32<R: Read>(r: &mut R) -> Result<u32, String> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).map_err(|e| format!("HRL1 read u32: {e}"))?;
    Ok(u32::from_le_bytes(b))
}

fn read_f16_vec<R: Read>(r: &mut R, n: usize) -> Result<Vec<f32>, String> {
    let mut raw = vec![0u8; n * 2];
    r.read_exact(&mut raw)
        .map_err(|e| format!("HRL1 read {n} fp16 elems: {e}"))?;
    let mut out = Vec::with_capacity(n);
    for ch in raw.chunks_exact(2) {
        out.push(f16_to_f32(u16::from_le_bytes([ch[0], ch[1]])));
    }
    Ok(out)
}

fn rms_norm_into(x: &[f32], w: &[f32], out: &mut [f32]) {
    let d = x.len();
    let mut s2 = 0.0f32;
    for &v in x {
        s2 += v * v;
    }
    let inv = 1.0 / (s2 / (d as f32) + RMS_EPS).sqrt();
    for i in 0..d {
        out[i] = x[i] * inv * w[i];
    }
}

struct Linear {
    out_d: usize,
    in_d: usize,
    w: Vec<f32>,
    b: Vec<f32>,
}

impl Linear {
    fn read<R: Read>(r: &mut R) -> Result<Self, String> {
        let out_d = read_u32(r)? as usize;
        let in_d = read_u32(r)? as usize;
        let has_b = read_u32(r)? != 0;
        let w = read_f16_vec(r, out_d * in_d)?;
        let b = if has_b {
            read_f16_vec(r, out_d)?
        } else {
            vec![0.0; out_d]
        };
        Ok(Self { out_d, in_d, w, b })
    }

    #[inline]
    fn forward_into(&self, x: &[f32], out: &mut [f32]) {
        let in_d = self.in_d;
        let n4 = in_d & !3;
        for r in 0..self.out_d {
            let row = &self.w[r * in_d..(r + 1) * in_d];
            let mut s0 = 0.0f32;
            let mut s1 = 0.0f32;
            let mut s2 = 0.0f32;
            let mut s3 = 0.0f32;
            let mut i = 0usize;
            while i < n4 {
                s0 += row[i] * x[i];
                s1 += row[i + 1] * x[i + 1];
                s2 += row[i + 2] * x[i + 2];
                s3 += row[i + 3] * x[i + 3];
                i += 4;
            }
            let mut acc = (s0 + s1) + (s2 + s3);
            while i < in_d {
                acc += row[i] * x[i];
                i += 1;
            }
            out[r] = acc + self.b[r];
        }
    }

    fn fnv(&self, h: &mut u64) {
        for &v in self.w.iter().step_by(53) {
            *h ^= v.to_bits() as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
        for &v in &self.b {
            *h ^= v.to_bits() as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
    }
}

/// One iterative non-residual sparse `ReLU²` reasoning hop (`h_t -> h_{t+1}`).
struct ReasonHop {
    wq: Linear,        // d_r -> d_r
    wk: Linear,        // d_r -> d_r
    wv: Linear,        // d_r -> d_r
    wo: Linear,        // d_r -> d_r
    cell1: Linear,     // (3 * d_r) -> ffn_dim  (takes concat[h_t, rel_readout, goal_proj])
    cell2: Linear,     // ffn_dim -> d_r
    out_norm: Vec<f32>,
}

/// One heterogeneous evidence slot entering the Reasoning Layer.
#[derive(Debug, Clone)]
pub struct EvidenceSlot {
    pub role: usize,      // ROLE_TEXT_RULE (1), ROLE_VISION_OBJ (2), ROLE_HISTORY_DONE (3)
    pub vec_128d: Vec<f32>,
    /// Optional 4D auxiliary metadata (e.g. visual `[cx, cy, bw, bh]` or `[0,0,0,0]` for text).
    pub meta: [f32; 4],
    pub label: String,
}

#[derive(Debug, Clone)]
pub struct ReasoningOutput {
    pub decision_id: usize,
    pub decision: &'static str,
    pub decision_logits: [f32; 5],
    /// Unit `128D` vector sent directly to Vision Hippocampus (`HCV1::ground_intent`)!
    pub q_visual_target: Vec<f32>,
    /// Unit `128D` vector representing the reasoned conclusion for the Mouth Hippocampus!
    pub q_mouth_conclusion: Vec<f32>,
    /// Sparse `ReLU²` importance score for each input evidence slot (`0.0` = distractor/irrelevant).
    pub slot_scores: Vec<f32>,
    /// Per-hop sparse attention weights `[num_hops][num_slots]` (interpretable vector CoT!).
    pub hop_traces: Vec<Vec<f32>>,
}

/// Frozen read-only `HCRL1` Unified Cross-Modal Reasoning Layer (supports v1 & v2!).
pub struct ReasoningLayer {
    pub version: u32,
    pub in_dim: usize,
    pub meta_dim: usize,
    pub d_model: usize,
    pub num_hops: usize,
    pub num_heads: usize,
    pub head_dim: usize,
    pub ffn_dim: usize,
    pub num_roles: usize,
    pub num_decisions: usize,
    role_projs: Vec<Linear>, // [num_roles], each (in_dim + meta_dim) -> d_model
    hops: Vec<ReasonHop>,    // v1: num_hops distinct hops; v2: 1 shared recursive hop!
    decision_head: Linear,   // d_model -> num_decisions
    visual_head: Linear,     // d_model -> in_dim
    mouth_head: Linear,      // d_model -> in_dim
    slot_q_head: Linear,     // d_model -> d_model (scores each slot via sparse ReLU² dot!)
    slot_k_head: Linear,     // d_model -> d_model
    ptr_q_head: Option<Linear>, // v2: explicit sparse ReLU² visual slot pointer!
    ptr_k_head: Option<Linear>, // v2: explicit sparse ReLU² visual slot pointer!
    frozen_ck: u64,
}

impl ReasoningLayer {
    pub fn load_hcrl1<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let f = File::open(path.as_ref())
            .map_err(|e| format!("open HCRL1 {}: {e}", path.as_ref().display()))?;
        let mut r = BufReader::new(f);
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic).map_err(|e| format!("HRL1 magic: {e}"))?;
        if &magic != HCRL1_MAGIC {
            return Err(format!("invalid HRL1 magic: {:?}", magic));
        }
        let version = read_u32(&mut r)?;
        if version != HCRL1_VERSION && version != HCRL1_VERSION_V2 {
            return Err(format!("unsupported HRL1 version: {version}"));
        }
        let in_dim = read_u32(&mut r)? as usize;
        let meta_dim = read_u32(&mut r)? as usize;
        let d_model = read_u32(&mut r)? as usize;
        let num_hops = read_u32(&mut r)? as usize;
        let num_heads = read_u32(&mut r)? as usize;
        let ffn_dim = read_u32(&mut r)? as usize;
        let num_roles = read_u32(&mut r)? as usize;
        let num_decisions = read_u32(&mut r)? as usize;
        let head_dim = d_model / num_heads;

        let mut role_projs = Vec::with_capacity(num_roles);
        for _ in 0..num_roles {
            role_projs.push(Linear::read(&mut r)?);
        }
        let stored_hops = if version == HCRL1_VERSION_V2 { 1 } else { num_hops };
        let mut hops = Vec::with_capacity(stored_hops);
        for _ in 0..stored_hops {
            let wq = Linear::read(&mut r)?;
            let wk = Linear::read(&mut r)?;
            let wv = Linear::read(&mut r)?;
            let wo = Linear::read(&mut r)?;
            let cell1 = Linear::read(&mut r)?;
            let cell2 = Linear::read(&mut r)?;
            let out_norm = read_f16_vec(&mut r, d_model)?;
            hops.push(ReasonHop {
                wq,
                wk,
                wv,
                wo,
                cell1,
                cell2,
                out_norm,
            });
        }
        let decision_head = Linear::read(&mut r)?;
        let visual_head = Linear::read(&mut r)?;
        let mouth_head = Linear::read(&mut r)?;
        let slot_q_head = Linear::read(&mut r)?;
        let slot_k_head = Linear::read(&mut r)?;
        let (ptr_q_head, ptr_k_head) = if version == HCRL1_VERSION_V2 {
            (Some(Linear::read(&mut r)?), Some(Linear::read(&mut r)?))
        } else {
            (None, None)
        };

        let mut m = Self {
            version,
            in_dim,
            meta_dim,
            d_model,
            num_hops,
            num_heads,
            head_dim,
            ffn_dim,
            num_roles,
            num_decisions,
            role_projs,
            hops,
            decision_head,
            visual_head,
            mouth_head,
            slot_q_head,
            slot_k_head,
            ptr_q_head,
            ptr_k_head,
            frozen_ck: 0,
        };
        m.frozen_ck = m.checksum();
        Ok(m)
    }

    pub fn checksum(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for rp in &self.role_projs {
            rp.fnv(&mut h);
        }
        for hop in &self.hops {
            hop.wq.fnv(&mut h);
            hop.wk.fnv(&mut h);
            hop.wv.fnv(&mut h);
            hop.wo.fnv(&mut h);
            hop.cell1.fnv(&mut h);
            hop.cell2.fnv(&mut h);
        }
        self.decision_head.fnv(&mut h);
        self.visual_head.fnv(&mut h);
        self.mouth_head.fnv(&mut h);
        self.slot_q_head.fnv(&mut h);
        self.slot_k_head.fnv(&mut h);
        if let Some(pq) = &self.ptr_q_head {
            pq.fnv(&mut h);
        }
        if let Some(pk) = &self.ptr_k_head {
            pk.fnv(&mut h);
        }
        h
    }

    pub fn verify_frozen_0bit(&self) -> bool {
        self.checksum() == self.frozen_ck
    }

    fn project_slot(&self, role: usize, vec_128d: &[f32], meta: &[f32; 4]) -> Vec<f32> {
        let mut inp = vec![0.0f32; self.in_dim + self.meta_dim];
        let copy_n = self.in_dim.min(vec_128d.len());
        inp[..copy_n].copy_from_slice(&vec_128d[..copy_n]);
        for i in 0..self.meta_dim.min(4) {
            inp[self.in_dim + i] = meta[i];
        }
        let mut out = vec![0.0f32; self.d_model];
        let r_idx = role.min(self.num_roles - 1);
        self.role_projs[r_idx].forward_into(&inp, &mut out);
        // Unit RMS-like stabilization without mixing spaces
        let s2: f32 = out.iter().map(|v| v * v).sum();
        let inv = 1.0 / (s2 / (self.d_model as f32) + RMS_EPS).sqrt();
        for v in &mut out {
            *v *= inv;
        }
        out
    }

    /// Execute `T` non-residual sparse `ReLU²` reasoning hops over heterogeneous evidence slots.
    pub fn reason(&self, goal_128d: &[f32], slots: &[EvidenceSlot]) -> ReasoningOutput {
        if self.version == HCRL1_VERSION_V2 {
            return self.reason_v2(goal_128d, slots);
        }
        let d = self.d_model;
        let nh = self.num_heads;
        let hd = self.head_dim;
        let inv_sqrt_hd = 1.0 / (hd as f32).sqrt();
        let n = slots.len();

        let goal_proj = self.project_slot(ROLE_GOAL, goal_128d, &[0.0; 4]);
        let slot_projs: Vec<Vec<f32>> = slots
            .iter()
            .map(|s| self.project_slot(s.role, &s.vec_128d, &s.meta))
            .collect();

        let mut h = goal_proj.clone();
        let mut q = vec![0.0f32; d];
        let mut k_all = vec![0.0f32; n * d];
        let mut v_all = vec![0.0f32; n * d];
        let mut ctx = vec![0.0f32; d];
        let mut rel_out = vec![0.0f32; d];
        let mut cell_in = vec![0.0f32; 3 * d];
        let mut ff1 = vec![0.0f32; self.ffn_dim];
        let mut next_raw = vec![0.0f32; d];
        let mut hop_traces: Vec<Vec<f32>> = Vec::with_capacity(self.num_hops);

        for hop in &self.hops {
            hop.wq.forward_into(&h, &mut q);
            for i in 0..n {
                hop.wk.forward_into(&slot_projs[i], &mut k_all[i * d..(i + 1) * d]);
                hop.wv.forward_into(&slot_projs[i], &mut v_all[i * d..(i + 1) * d]);
            }
            ctx.fill(0.0);
            let mut slot_trace = vec![0.0f32; n];
            if n > 0 {
                let mut w_buf = vec![0.0f32; n];
                for head in 0..nh {
                    let off = head * hd;
                    let qh = &q[off..off + hd];
                    let mut sum_w = 0.0f32;
                    for i in 0..n {
                        let kh = &k_all[i * d + off..i * d + off + hd];
                        let mut dot = 0.0f32;
                        for m in 0..hd {
                            dot += qh[m] * kh[m];
                        }
                        // ZERO Softmax! Sparse centered ReLU²: irrelevant slots stay strictly 0.0!
                        let s = (dot * inv_sqrt_hd - SPARSE_ATTN_OFFSET).max(0.0);
                        let w = s * s;
                        w_buf[i] = w;
                        sum_w += w;
                    }
                    let inv_denom = 1.0 / (sum_w + 1.0);
                    let ch = &mut ctx[off..off + hd];
                    for i in 0..n {
                        let nw = w_buf[i] * inv_denom;
                        slot_trace[i] += nw / (nh as f32);
                        if nw > 0.0 {
                            let vh = &v_all[i * d + off..i * d + off + hd];
                            for m in 0..hd {
                                ch[m] += nw * vh[m];
                            }
                        }
                    }
                }
            }
            hop_traces.push(slot_trace);
            hop.wo.forward_into(&ctx, &mut rel_out);

            // Explicit non-residual cross-relation state update: concat[h, rel_out, goal_proj]
            cell_in[0..d].copy_from_slice(&h);
            cell_in[d..2 * d].copy_from_slice(&rel_out);
            cell_in[2 * d..3 * d].copy_from_slice(&goal_proj);
            hop.cell1.forward_into(&cell_in, &mut ff1);
            for fv in &mut ff1 {
                *fv = if *fv > 0.0 { 0.5 * (*fv) * (*fv) } else { 0.0 };
            }
            hop.cell2.forward_into(&ff1, &mut next_raw);
            rms_norm_into(&next_raw, &hop.out_norm, &mut h);
        }

        // 1. Decision head
        let mut dec_vec = vec![0.0f32; self.num_decisions];
        self.decision_head.forward_into(&h, &mut dec_vec);
        let mut decision_logits = [0.0f32; 5];
        let mut decision_id = 0usize;
        let mut best_d = f32::NEG_INFINITY;
        for (i, &v) in dec_vec.iter().take(5).enumerate() {
            decision_logits[i] = v;
            if v > best_d {
                best_d = v;
                decision_id = i;
            }
        }

        // 2. Unit 128D visual target & mouth conclusion vectors
        let mut q_visual_target = vec![0.0f32; self.in_dim];
        self.visual_head.forward_into(&h, &mut q_visual_target);
        let vn2: f32 = q_visual_target.iter().map(|v| v * v).sum();
        let vinv = 1.0 / (vn2 + 1e-8).sqrt();
        for v in &mut q_visual_target {
            *v *= vinv;
        }

        let mut q_mouth_conclusion = vec![0.0f32; self.in_dim];
        self.mouth_head.forward_into(&h, &mut q_mouth_conclusion);
        let mn2: f32 = q_mouth_conclusion.iter().map(|v| v * v).sum();
        let minv = 1.0 / (mn2 + 1e-8).sqrt();
        for v in &mut q_mouth_conclusion {
            *v *= minv;
        }

        // 3. Sparse ReLU² evidence slot selector (drives Mouth Hippocampus grounding!)
        let mut sq = vec![0.0f32; d];
        self.slot_q_head.forward_into(&h, &mut sq);
        let sqn = 1.0 / (sq.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut sq {
            *v *= sqn;
        }
        let mut sk = vec![0.0f32; d];
        let mut slot_scores = Vec::with_capacity(n);
        for i in 0..n {
            self.slot_k_head.forward_into(&slot_projs[i], &mut sk);
            let skn = 1.0 / (sk.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
            let mut dot = 0.0f32;
            for j in 0..d {
                dot += sq[j] * (sk[j] * skn);
            }
            let s = (dot - 0.10).max(0.0);
            slot_scores.push(s * s);
        }

        ReasoningOutput {
            decision_id,
            decision: DECISION_NAMES.get(decision_id).copied().unwrap_or("ASK_TEACHER"),
            decision_logits,
            q_visual_target,
            q_mouth_conclusion,
            slot_scores,
            hop_traces,
        }
    }

    /// `HCRL1_VERSION_V2`: Multi-Slot all-to-all sparse `ReLU²` cross-relation + shared recursive hop
    /// + explicit sparse `ReLU²` visual slot pointer (ZERO Softmax, ZERO lookup-table memorization!).
    fn reason_v2(&self, goal_128d: &[f32], slots: &[EvidenceSlot]) -> ReasoningOutput {
        let d = self.d_model;
        let nh = self.num_heads;
        let hd = self.head_dim;
        let inv_sqrt_hd = 1.0 / (hd as f32).sqrt();
        let n = slots.len();
        let m = n + 1; // Node 0 = GOAL, Nodes 1..M = evidence slots

        let mut x_init: Vec<Vec<f32>> = Vec::with_capacity(m);
        x_init.push(self.project_slot(ROLE_GOAL, goal_128d, &[0.0; 4]));
        for s in slots {
            x_init.push(self.project_slot(s.role, &s.vec_128d, &s.meta));
        }

        let mut x = x_init.clone();
        let mut q_all = vec![0.0f32; m * d];
        let mut k_all = vec![0.0f32; m * d];
        let mut v_all = vec![0.0f32; m * d];
        let mut ctx = vec![0.0f32; d];
        let mut rel_out = vec![0.0f32; d];
        let mut cell_in = vec![0.0f32; 3 * d];
        let mut ff1 = vec![0.0f32; self.ffn_dim];
        let mut next_raw = vec![0.0f32; d];
        let mut x_next = vec![vec![0.0f32; d]; m];
        let mut hop_traces: Vec<Vec<f32>> = Vec::with_capacity(self.num_hops);
        let hop = &self.hops[0];

        for _ in 0..self.num_hops {
            for i in 0..m {
                hop.wq.forward_into(&x[i], &mut q_all[i * d..(i + 1) * d]);
                hop.wk.forward_into(&x[i], &mut k_all[i * d..(i + 1) * d]);
                hop.wv.forward_into(&x[i], &mut v_all[i * d..(i + 1) * d]);
            }
            let mut goal_trace = vec![0.0f32; n];
            let mut w_buf = vec![0.0f32; m];
            for i in 0..m {
                ctx.fill(0.0);
                for head in 0..nh {
                    let off = head * hd;
                    let qh = &q_all[i * d + off..i * d + off + hd];
                    let mut sum_w = 0.0f32;
                    for j in 0..m {
                        let kh = &k_all[j * d + off..j * d + off + hd];
                        let mut dot = 0.0f32;
                        for k_i in 0..hd {
                            dot += qh[k_i] * kh[k_i];
                        }
                        let s = (dot * inv_sqrt_hd - SPARSE_ATTN_OFFSET).max(0.0);
                        let w = s * s;
                        w_buf[j] = w;
                        sum_w += w;
                    }
                    let inv_denom = 1.0 / (sum_w + 1.0);
                    let ch = &mut ctx[off..off + hd];
                    for j in 0..m {
                        let nw = w_buf[j] * inv_denom;
                        if i == 0 && j > 0 {
                            goal_trace[j - 1] += nw / (nh as f32);
                        }
                        if nw > 0.0 {
                            let vh = &v_all[j * d + off..j * d + off + hd];
                            for k_i in 0..hd {
                                ch[k_i] += nw * vh[k_i];
                            }
                        }
                    }
                }
                hop.wo.forward_into(&ctx, &mut rel_out);
                cell_in[0..d].copy_from_slice(&x[i]);
                cell_in[d..2 * d].copy_from_slice(&rel_out);
                cell_in[2 * d..3 * d].copy_from_slice(&x_init[i]);
                hop.cell1.forward_into(&cell_in, &mut ff1);
                for fv in &mut ff1 {
                    *fv = if *fv > 0.0 { 0.5 * (*fv) * (*fv) } else { 0.0 };
                }
                hop.cell2.forward_into(&ff1, &mut next_raw);
                rms_norm_into(&next_raw, &hop.out_norm, &mut x_next[i]);
            }
            hop_traces.push(goal_trace);
            std::mem::swap(&mut x, &mut x_next);
        }

        let h_goal = &x[0];
        // 1. Decision head
        let mut dec_vec = vec![0.0f32; self.num_decisions];
        self.decision_head.forward_into(h_goal, &mut dec_vec);
        let mut decision_logits = [0.0f32; 5];
        let mut decision_id = 0usize;
        let mut best_d = f32::NEG_INFINITY;
        for (i, &v) in dec_vec.iter().take(5).enumerate() {
            decision_logits[i] = v;
            if v > best_d {
                best_d = v;
                decision_id = i;
            }
        }

        // 2. Mouth conclusion vector
        let mut q_mouth_conclusion = vec![0.0f32; self.in_dim];
        self.mouth_head.forward_into(h_goal, &mut q_mouth_conclusion);
        let mn2: f32 = q_mouth_conclusion.iter().map(|v| v * v).sum();
        let minv = 1.0 / (mn2 + 1e-8).sqrt();
        for v in &mut q_mouth_conclusion {
            *v *= minv;
        }

        // 3. Sparse ReLU² evidence slot selector (using final contextualized x[1..M]!)
        let mut sq = vec![0.0f32; d];
        self.slot_q_head.forward_into(h_goal, &mut sq);
        let sqn = 1.0 / (sq.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut sq {
            *v *= sqn;
        }
        let mut sk = vec![0.0f32; d];
        let mut slot_scores = Vec::with_capacity(n);
        for i in 0..n {
            self.slot_k_head.forward_into(&x[i + 1], &mut sk);
            let skn = 1.0 / (sk.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
            let mut dot = 0.0f32;
            for j in 0..d {
                dot += sq[j] * (sk[j] * skn);
            }
            let s = (dot - PTR_OFFSET).max(0.0);
            slot_scores.push(s * s);
        }

        // 4. Explicit Sparse ReLU² Visual Slot Pointer -> q_visual_target!
        let mut q_vis_fb = vec![0.0f32; self.in_dim];
        self.visual_head.forward_into(h_goal, &mut q_vis_fb);
        let fbn = 1.0 / (q_vis_fb.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut q_vis_fb {
            *v *= fbn;
        }
        let mut q_vis_acc = vec![0.0f32; self.in_dim];
        if let (Some(ptr_q), Some(ptr_k)) = (&self.ptr_q_head, &self.ptr_k_head) {
            let mut pq = vec![0.0f32; d];
            ptr_q.forward_into(h_goal, &mut pq);
            let pqn = 1.0 / (pq.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
            for v in &mut pq {
                *v *= pqn;
            }
            let mut pk = vec![0.0f32; d];
            for i in 0..n {
                if slots[i].role != ROLE_VISION_OBJ {
                    continue;
                }
                ptr_k.forward_into(&x[i + 1], &mut pk);
                let pkn = 1.0 / (pk.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
                let mut dot = 0.0f32;
                for j in 0..d {
                    dot += pq[j] * (pk[j] * pkn);
                }
                let s = (dot - PTR_OFFSET).max(0.0);
                let pw = s * s;
                if pw > 0.0 {
                    for k_i in 0..self.in_dim.min(slots[i].vec_128d.len()) {
                        q_vis_acc[k_i] += pw * slots[i].vec_128d[k_i];
                    }
                }
            }
        }
        for k_i in 0..self.in_dim {
            q_vis_acc[k_i] += PTR_FALLBACK_ALPHA * q_vis_fb[k_i];
        }
        let vn2: f32 = q_vis_acc.iter().map(|v| v * v).sum();
        let vinv = 1.0 / (vn2 + 1e-8).sqrt();
        for v in &mut q_vis_acc {
            *v *= vinv;
        }

        ReasoningOutput {
            decision_id,
            decision: DECISION_NAMES.get(decision_id).copied().unwrap_or("ASK_TEACHER"),
            decision_logits,
            q_visual_target: q_vis_acc,
            q_mouth_conclusion,
            slot_scores,
            hop_traces,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_u32<W: Write>(w: &mut W, v: u32) {
        w.write_all(&v.to_le_bytes()).unwrap();
    }
    fn write_f16_slice<W: Write>(w: &mut W, vs: &[f32]) {
        for &v in vs {
            w.write_all(&f32_to_f16(v).to_le_bytes()).unwrap();
        }
    }
    fn write_lin<W: Write>(w: &mut W, out_d: usize, in_d: usize) {
        write_u32(w, out_d as u32);
        write_u32(w, in_d as u32);
        write_u32(w, 1);
        let mut mat = vec![0.0f32; out_d * in_d];
        for i in 0..out_d.min(in_d) {
            mat[i * in_d + i] = 0.25;
        }
        write_f16_slice(w, &mat);
        write_f16_slice(w, &vec![0.01f32; out_d]);
    }

    #[test]
    fn hcrl1_binary_roundtrip_and_sparse_reasoning_smoke() {
        let tmp = std::env::temp_dir().join(format!("test_hcrl1_{}.hcrl1", std::process::id()));
        let (in_d, meta_d, d, nhops, nheads, ffn, nroles, ndec) = (16, 4, 32, 3, 4, 64, 4, 5);
        {
            let mut f = File::create(&tmp).unwrap();
            f.write_all(HCRL1_MAGIC).unwrap();
            write_u32(&mut f, HCRL1_VERSION);
            for v in [in_d, meta_d, d, nhops, nheads, ffn, nroles, ndec] {
                write_u32(&mut f, v as u32);
            }
            for _ in 0..nroles {
                write_lin(&mut f, d, in_d + meta_d);
            }
            for _ in 0..nhops {
                write_lin(&mut f, d, d);
                write_lin(&mut f, d, d);
                write_lin(&mut f, d, d);
                write_lin(&mut f, d, d);
                write_lin(&mut f, ffn, 3 * d);
                write_lin(&mut f, d, ffn);
                write_f16_slice(&mut f, &vec![1.0f32; d]);
            }
            write_lin(&mut f, ndec, d);
            write_lin(&mut f, in_d, d);
            write_lin(&mut f, in_d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
        }
        let rl = ReasoningLayer::load_hcrl1(&tmp).expect("load hcrl1");
        assert!(rl.verify_frozen_0bit());
        let goal = vec![0.25f32; in_d];
        let slots = vec![
            EvidenceSlot { role: ROLE_TEXT_RULE, vec_128d: vec![0.25f32; in_d], meta: [0.0; 4], label: "rule".into() },
            EvidenceSlot { role: ROLE_VISION_OBJ, vec_128d: vec![-0.25f32; in_d], meta: [0.5, 0.5, 0.1, 0.1], label: "btn".into() },
        ];
        let out = rl.reason(&goal, &slots);
        assert_eq!(out.hop_traces.len(), 3);
        assert_eq!(out.slot_scores.len(), 2);
        assert_eq!(out.q_visual_target.len(), in_d);
        assert_eq!(out.q_mouth_conclusion.len(), in_d);
        assert!(rl.verify_frozen_0bit());
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn hcrl1_v2_shared_hop_pointer_smoke() {
        let tmp = std::env::temp_dir().join(format!("test_hcrl1_v2_{}.hcrl1", std::process::id()));
        let (in_d, meta_d, d, nhops, nheads, ffn, nroles, ndec) = (16, 4, 32, 4, 4, 64, 4, 5);
        {
            let mut f = File::create(&tmp).unwrap();
            f.write_all(HCRL1_MAGIC).unwrap();
            write_u32(&mut f, HCRL1_VERSION_V2);
            for v in [in_d, meta_d, d, nhops, nheads, ffn, nroles, ndec] {
                write_u32(&mut f, v as u32);
            }
            for _ in 0..nroles {
                write_lin(&mut f, d, in_d + meta_d);
            }
            // Single shared hop
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, ffn, 3 * d);
            write_lin(&mut f, d, ffn);
            write_f16_slice(&mut f, &vec![1.0f32; d]);
            // Heads + visual pointer heads
            write_lin(&mut f, ndec, d);
            write_lin(&mut f, in_d, d);
            write_lin(&mut f, in_d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
        }
        let rl = ReasoningLayer::load_hcrl1(&tmp).expect("load hcrl1 v2");
        assert_eq!(rl.version, HCRL1_VERSION_V2);
        assert!(rl.verify_frozen_0bit());
        let goal = vec![0.25f32; in_d];
        let slots = vec![
            EvidenceSlot { role: ROLE_TEXT_RULE, vec_128d: vec![0.25f32; in_d], meta: [0.0; 4], label: "rule".into() },
            EvidenceSlot { role: ROLE_VISION_OBJ, vec_128d: vec![-0.25f32; in_d], meta: [0.2, 0.2, 0.1, 0.1], label: "btn".into() },
        ];
        let out = rl.reason(&goal, &slots);
        assert_eq!(out.hop_traces.len(), 4);
        assert_eq!(out.slot_scores.len(), 2);
        assert_eq!(out.q_visual_target.len(), in_d);
        assert!(rl.verify_frozen_0bit());
        let _ = std::fs::remove_file(&tmp);
    }
}
