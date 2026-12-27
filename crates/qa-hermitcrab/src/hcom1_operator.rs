//! HermitCrab True `64D / 8×8` Operator-Matrix Multi-Layer Reasoning Layer (`HCOM1`).
//!
//! Pure-CPU Rust inference matching `scripts/train_hcom1_8x8_a100.py` BIT-FOR-BIT:
//!   - Unified `64D = 8×8` dual-face currency (`D64 = 64, S = 8`).
//!   - ZERO Softmax, ZERO blind residual (`x + Attn(x)`), ZERO giant Transformer FFN!
//!   - `L` stacked layers of **Sparse `ReLU²` QK Routing + Non-Commutative `8×8` Bilinear Matrix Action**:
//!       * `Y_L = M_eff_L @ X_i`          (forward composition / rule action)
//!       * `Y_R = X_i @ M_eff_R`          (history cancellation / inverse / reverse-order discrimination)
//!       * `Y_C = (I_8 - M_eff_L) @ X_i`  (subspace complement / negation / residual gap `q_gap`)
//!   - Outputs simultaneously:
//!       1. `decision`: `ACT_DIRECT` | `ACT_PREREQ` | `BLOCK_CONFLICT` | `ANSWER_TEXT` | `ASK_TEACHER`
//!       2. `q_visual_target` (`128D` unit vector via sparse `ReLU²` visual pointer + `q_gap`!)
//!       3. `q_gap` (`128D` unit vector — masked unknown-term recovery for Hippocampus retrieval!)
//!       4. `q_mouth_conclusion` (`128D` unit vector for Mouth Hippocampus!)
//!       5. `slot_scores` + per-layer sparse operator traces `(w_l, w_r)` -> **explicit nested `q` expression tree readout**!

use crate::reasoning_layer::{EvidenceSlot, DECISION_NAMES, ROLE_GOAL, ROLE_VISION_OBJ};
use std::fs::File;
use std::io::{BufReader, Read};
#[cfg(test)]
use std::io::Write;
use std::path::Path;

pub const HCOM1_MAGIC: &[u8; 4] = b"HCM1";
pub const HCOM1_VERSION: u32 = 1;
const S: usize = 8;
const D64: usize = 64;
const RMS_EPS: f32 = 1e-6;
const SPARSE_QK_OFFSET: f32 = 0.20;
const PTR_OFFSET: f32 = 0.10;
const PTR_FALLBACK_ALPHA: f32 = 0.10;
const OP_SOFT_CAP: f32 = 3.0;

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
    r.read_exact(&mut b).map_err(|e| format!("HCM1 read u32: {e}"))?;
    Ok(u32::from_le_bytes(b))
}

fn read_f16_vec<R: Read>(r: &mut R, n: usize) -> Result<Vec<f32>, String> {
    let mut raw = vec![0u8; n * 2];
    r.read_exact(&mut raw)
        .map_err(|e| format!("HCM1 read {n} fp16 elems: {e}"))?;
    let mut out = Vec::with_capacity(n);
    for ch in raw.chunks_exact(2) {
        out.push(f16_to_f32(u16::from_le_bytes([ch[0], ch[1]])));
    }
    Ok(out)
}

#[inline]
fn soft_cap64_inplace(v: &mut [f32; D64]) {
    let mut f2 = 0.0f32;
    for &x in v.iter() {
        f2 += x * x;
    }
    let inv = 1.0 / (1.0 + f2 / (OP_SOFT_CAP * OP_SOFT_CAP)).sqrt();
    for x in v.iter_mut() {
        *x *= inv;
    }
}

#[inline]
fn mat8_mul(a: &[f32; D64], b: &[f32; D64]) -> [f32; D64] {
    let mut c = [0.0f32; D64];
    for i in 0..S {
        let arow = &a[i * S..(i + 1) * S];
        let crow = &mut c[i * S..(i + 1) * S];
        for k in 0..S {
            let aik = arow[k];
            if aik == 0.0 {
                continue;
            }
            let brow = &b[k * S..(k + 1) * S];
            for j in 0..S {
                crow[j] += aik * brow[j];
            }
        }
    }
    c
}

#[inline]
fn rms_norm64(x: &[f32; D64], w: &[f32], out: &mut [f32; D64]) {
    let mut s2 = 0.0f32;
    for &v in x.iter() {
        s2 += v * v;
    }
    let inv = 1.0 / (s2 / (D64 as f32) + RMS_EPS).sqrt();
    for i in 0..D64 {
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
        for &v in self.w.iter().step_by(29) {
            *h ^= v.to_bits() as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
        for &v in &self.b {
            *h ^= v.to_bits() as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
    }
}

struct OperatorLayer {
    wq_l: Linear,
    wk_l: Linear,
    w_ml: Linear,
    wq_r: Linear,
    wk_r: Linear,
    w_mr: Linear,
    mix_val: Linear,
    mix_gate: Linear,
    out_norm: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct Hcom1Output {
    pub decision_id: usize,
    pub decision: &'static str,
    pub decision_logits: [f32; 5],
    pub q_visual_target: Vec<f32>,
    pub q_gap: Vec<f32>,
    pub q_mouth_conclusion: Vec<f32>,
    pub slot_scores: Vec<f32>,
    /// Per-layer sparse left/right operator coupling from node 0 (GOAL) to slots `0..N`.
    pub layer_op_traces_l: Vec<Vec<f32>>,
    pub layer_op_traces_r: Vec<Vec<f32>>,
    /// Human-readable nested `q` expression tree reconstructed directly from sparse `8×8` operator traces!
    pub nested_q_expr: String,
}

/// Frozen read-only `HCOM1` `64D / 8×8` Operator-Matrix Multi-Layer Reasoning Engine.
pub struct Hcom1OperatorReasoner {
    pub in_dim: usize,
    pub meta_dim: usize,
    pub d_model: usize,
    pub num_layers: usize,
    pub num_heads: usize,
    pub head_dim: usize,
    pub num_roles: usize,
    pub num_decisions: usize,
    role_projs: Vec<Linear>,
    layers: Vec<OperatorLayer>,
    decision_head: Linear,
    q_gap_head: Linear,
    mouth_head: Linear,
    slot_q_head: Linear,
    slot_k_head: Linear,
    ptr_q_head: Linear,
    ptr_k_head: Linear,
    frozen_ck: u64,
}

impl Hcom1OperatorReasoner {
    pub fn load_hcom1<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let f = File::open(path.as_ref())
            .map_err(|e| format!("open HCOM1 {}: {e}", path.as_ref().display()))?;
        let mut r = BufReader::new(f);
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic).map_err(|e| format!("HCM1 magic: {e}"))?;
        if &magic != HCOM1_MAGIC {
            return Err(format!("invalid HCM1 magic: {:?}", magic));
        }
        let version = read_u32(&mut r)?;
        if version != HCOM1_VERSION {
            return Err(format!("unsupported HCM1 version: {version}"));
        }
        let in_dim = read_u32(&mut r)? as usize;
        let meta_dim = read_u32(&mut r)? as usize;
        let d_model = read_u32(&mut r)? as usize;
        let num_layers = read_u32(&mut r)? as usize;
        let num_heads = read_u32(&mut r)? as usize;
        let num_roles = read_u32(&mut r)? as usize;
        let num_decisions = read_u32(&mut r)? as usize;
        if d_model != D64 {
            return Err(format!("HCOM1 requires d_model=64 (8x8), got {d_model}"));
        }
        let head_dim = d_model / num_heads;

        let mut role_projs = Vec::with_capacity(num_roles);
        for _ in 0..num_roles {
            role_projs.push(Linear::read(&mut r)?);
        }
        let mut layers = Vec::with_capacity(num_layers);
        for _ in 0..num_layers {
            layers.push(OperatorLayer {
                wq_l: Linear::read(&mut r)?,
                wk_l: Linear::read(&mut r)?,
                w_ml: Linear::read(&mut r)?,
                wq_r: Linear::read(&mut r)?,
                wk_r: Linear::read(&mut r)?,
                w_mr: Linear::read(&mut r)?,
                mix_val: Linear::read(&mut r)?,
                mix_gate: Linear::read(&mut r)?,
                out_norm: read_f16_vec(&mut r, d_model)?,
            });
        }
        let decision_head = Linear::read(&mut r)?;
        let q_gap_head = Linear::read(&mut r)?;
        let mouth_head = Linear::read(&mut r)?;
        let slot_q_head = Linear::read(&mut r)?;
        let slot_k_head = Linear::read(&mut r)?;
        let ptr_q_head = Linear::read(&mut r)?;
        let ptr_k_head = Linear::read(&mut r)?;

        let mut m = Self {
            in_dim,
            meta_dim,
            d_model,
            num_layers,
            num_heads,
            head_dim,
            num_roles,
            num_decisions,
            role_projs,
            layers,
            decision_head,
            q_gap_head,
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
        for l in &self.layers {
            l.wq_l.fnv(&mut h);
            l.wk_l.fnv(&mut h);
            l.w_ml.fnv(&mut h);
            l.wq_r.fnv(&mut h);
            l.wk_r.fnv(&mut h);
            l.w_mr.fnv(&mut h);
            l.mix_val.fnv(&mut h);
            l.mix_gate.fnv(&mut h);
        }
        self.decision_head.fnv(&mut h);
        self.q_gap_head.fnv(&mut h);
        self.mouth_head.fnv(&mut h);
        self.slot_q_head.fnv(&mut h);
        self.slot_k_head.fnv(&mut h);
        self.ptr_q_head.fnv(&mut h);
        self.ptr_k_head.fnv(&mut h);
        h
    }

    pub fn verify_frozen_0bit(&self) -> bool {
        self.checksum() == self.frozen_ck
    }

    fn project_slot(&self, role: usize, vec_128d: &[f32], meta: &[f32; 4]) -> [f32; D64] {
        let mut inp = vec![0.0f32; self.in_dim + self.meta_dim];
        let cn = self.in_dim.min(vec_128d.len());
        inp[..cn].copy_from_slice(&vec_128d[..cn]);
        for i in 0..self.meta_dim.min(4) {
            inp[self.in_dim + i] = meta[i];
        }
        let mut out = [0.0f32; D64];
        let r_idx = role.min(self.num_roles - 1);
        self.role_projs[r_idx].forward_into(&inp, &mut out);
        let mut s2 = 0.0f32;
        for &v in &out {
            s2 += v * v;
        }
        let inv = 1.0 / (s2 / (D64 as f32) + RMS_EPS).sqrt();
        for v in &mut out {
            *v *= inv;
        }
        out
    }

    fn sparse_route_8x8(
        &self,
        wq: &Linear,
        wk: &Linear,
        w_op: &Linear,
        x: &[[f32; D64]],
    ) -> (Vec<[f32; D64]>, Vec<f32>) {
        let m = x.len();
        let nh = self.num_heads;
        let hd = self.head_dim;
        let inv_sqrt_hd = 1.0 / (hd as f32).sqrt();

        let mut q_all = vec![[0.0f32; D64]; m];
        let mut k_all = vec![[0.0f32; D64]; m];
        let mut op_all = vec![[0.0f32; D64]; m];
        for i in 0..m {
            wq.forward_into(&x[i], &mut q_all[i]);
            wk.forward_into(&x[i], &mut k_all[i]);
            w_op.forward_into(&x[i], &mut op_all[i]);
            soft_cap64_inplace(&mut op_all[i]);
        }

        let mut m_eff = vec![[0.0f32; D64]; m];
        let mut goal_trace = vec![0.0f32; m.saturating_sub(1)];
        let mut w_pair = vec![0.0f32; m];
        let mut w_head = vec![0.0f32; m];

        for i in 0..m {
            w_pair.fill(0.0);
            for head in 0..nh {
                let off = head * hd;
                let qh = &q_all[i][off..off + hd];
                let mut sum_w = 0.0f32;
                for j in 0..m {
                    let kh = &k_all[j][off..off + hd];
                    let mut dot = 0.0f32;
                    for k_i in 0..hd {
                        dot += qh[k_i] * kh[k_i];
                    }
                    let s = (dot * inv_sqrt_hd - SPARSE_QK_OFFSET).max(0.0);
                    let w = s * s;
                    w_head[j] = w;
                    sum_w += w;
                }
                let inv_den = 1.0 / (sum_w + 1.0);
                let inv_nh = 1.0 / (nh as f32);
                for j in 0..m {
                    w_pair[j] += (w_head[j] * inv_den) * inv_nh;
                }
            }
            if i == 0 {
                for j in 1..m {
                    goal_trace[j - 1] = w_pair[j];
                }
            }
            let acc = &mut m_eff[i];
            for j in 0..m {
                let w = w_pair[j];
                if w > 0.0 {
                    let opj = &op_all[j];
                    for d_i in 0..D64 {
                        acc[d_i] += w * opj[d_i];
                    }
                }
            }
            soft_cap64_inplace(acc);
        }
        (m_eff, goal_trace)
    }

    pub fn reason(&self, goal_128d: &[f32], slots: &[EvidenceSlot]) -> Hcom1Output {
        let n = slots.len();
        let m = n + 1;
        let mut x_init = Vec::with_capacity(m);
        x_init.push(self.project_slot(ROLE_GOAL, goal_128d, &[0.0; 4]));
        for s in slots {
            x_init.push(self.project_slot(s.role, &s.vec_128d, &s.meta));
        }

        let mut x = x_init.clone();
        let mut x_next = vec![[0.0f32; D64]; m];
        let mut layer_op_traces_l = Vec::with_capacity(self.num_layers);
        let mut layer_op_traces_r = Vec::with_capacity(self.num_layers);
        let mut cat = [0.0f32; 5 * D64];
        let mut val = [0.0f32; D64];
        let mut gate = [0.0f32; D64];
        let mut gv = [0.0f32; D64];

        for lyr in &self.layers {
            let (m_eff_l, tr_l) = self.sparse_route_8x8(&lyr.wq_l, &lyr.wk_l, &lyr.w_ml, &x);
            let (m_eff_r, tr_r) = self.sparse_route_8x8(&lyr.wq_r, &lyr.wk_r, &lyr.w_mr, &x);
            layer_op_traces_l.push(tr_l);
            layer_op_traces_r.push(tr_r);

            for i in 0..m {
                // 1) Left action:  M_eff_L @ X_i
                let mut y_l = mat8_mul(&m_eff_l[i], &x[i]);
                soft_cap64_inplace(&mut y_l);
                // 2) Right action: X_i @ M_eff_R
                let mut y_r = mat8_mul(&x[i], &m_eff_r[i]);
                soft_cap64_inplace(&mut y_r);
                // 3) Complement:   (I_8 - M_eff_L) @ X_i
                let mut inv_ml = [0.0f32; D64];
                for d_i in 0..D64 {
                    inv_ml[d_i] = -m_eff_l[i][d_i];
                }
                for diag in 0..S {
                    inv_ml[diag * S + diag] += 1.0;
                }
                let mut y_c = mat8_mul(&inv_ml, &x[i]);
                soft_cap64_inplace(&mut y_c);

                cat[0..D64].copy_from_slice(&x[i]);
                cat[D64..2 * D64].copy_from_slice(&y_l);
                cat[2 * D64..3 * D64].copy_from_slice(&y_r);
                cat[3 * D64..4 * D64].copy_from_slice(&y_c);
                cat[4 * D64..5 * D64].copy_from_slice(&x_init[i]);

                lyr.mix_val.forward_into(&cat, &mut val);
                lyr.mix_gate.forward_into(&cat, &mut gate);
                for d_i in 0..D64 {
                    let g_raw = if gate[d_i] > 0.0 { 0.5 * gate[d_i] * gate[d_i] } else { 0.0 };
                    let g = g_raw / (1.0 + g_raw);
                    gv[d_i] = g * val[d_i];
                }
                rms_norm64(&gv, &lyr.out_norm, &mut x_next[i]);
            }
            std::mem::swap(&mut x, &mut x_next);
        }

        let h_goal = &x[0];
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

        let mut q_gap = vec![0.0f32; self.in_dim];
        self.q_gap_head.forward_into(h_goal, &mut q_gap);
        let gn = 1.0 / (q_gap.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut q_gap {
            *v *= gn;
        }

        let mut q_mouth_conclusion = vec![0.0f32; self.in_dim];
        self.mouth_head.forward_into(h_goal, &mut q_mouth_conclusion);
        let mn = 1.0 / (q_mouth_conclusion.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut q_mouth_conclusion {
            *v *= mn;
        }

        let mut sq = [0.0f32; D64];
        self.slot_q_head.forward_into(h_goal, &mut sq);
        let sqn = 1.0 / (sq.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut sq {
            *v *= sqn;
        }
        let mut sk = [0.0f32; D64];
        let mut slot_scores = Vec::with_capacity(n);
        for i in 0..n {
            self.slot_k_head.forward_into(&x[i + 1], &mut sk);
            let skn = 1.0 / (sk.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
            let mut dot = 0.0f32;
            for j in 0..D64 {
                dot += sq[j] * (sk[j] * skn);
            }
            let s = (dot - PTR_OFFSET).max(0.0);
            slot_scores.push(s * s);
        }

        let mut pq = [0.0f32; D64];
        self.ptr_q_head.forward_into(h_goal, &mut pq);
        let pqn = 1.0 / (pq.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut pq {
            *v *= pqn;
        }
        let mut pk = [0.0f32; D64];
        let mut q_vis = vec![0.0f32; self.in_dim];
        for i in 0..n {
            if slots[i].role != ROLE_VISION_OBJ {
                continue;
            }
            self.ptr_k_head.forward_into(&x[i + 1], &mut pk);
            let pkn = 1.0 / (pk.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
            let mut dot = 0.0f32;
            for j in 0..D64 {
                dot += pq[j] * (pk[j] * pkn);
            }
            let s = (dot - PTR_OFFSET).max(0.0);
            let pw = s * s;
            if pw > 0.0 {
                for k_i in 0..self.in_dim.min(slots[i].vec_128d.len()) {
                    q_vis[k_i] += pw * slots[i].vec_128d[k_i];
                }
            }
        }
        for k_i in 0..self.in_dim {
            q_vis[k_i] += PTR_FALLBACK_ALPHA * q_gap[k_i];
        }
        let vn = 1.0 / (q_vis.iter().map(|v| v * v).sum::<f32>() + 1e-8).sqrt();
        for v in &mut q_vis {
            *v *= vn;
        }

        // Reconstruct explicit nested `q` expression directly from per-layer sparse left/right operator traces!
        let mut expr = "q_goal".to_string();
        for l_idx in 0..self.num_layers {
            let mut best_l: Option<(usize, f32)> = None;
            let mut best_r: Option<(usize, f32)> = None;
            for j in 0..n {
                let wl = layer_op_traces_l[l_idx][j];
                let wr = layer_op_traces_r[l_idx][j];
                if wl > 0.08 && best_l.map_or(true, |(_, bw)| wl > bw) {
                    best_l = Some((j, wl));
                }
                if wr > 0.08 && best_r.map_or(true, |(_, bw)| wr > bw) {
                    best_r = Some((j, wr));
                }
            }
            if let Some((jl, _)) = best_l {
                let lbl: String = slots[jl].label.chars().take(12).collect();
                expr = format!("M_L[{lbl}]({expr})");
            }
            if let Some((jr, _)) = best_r {
                let lbl: String = slots[jr].label.chars().take(12).collect();
                expr = format!("({expr} ⊖ M_R[{lbl}])");
            }
        }

        Hcom1Output {
            decision_id,
            decision: DECISION_NAMES.get(decision_id).copied().unwrap_or("ASK_TEACHER"),
            decision_logits,
            q_visual_target: q_vis,
            q_gap,
            q_mouth_conclusion,
            slot_scores,
            layer_op_traces_l,
            layer_op_traces_r,
            nested_q_expr: expr,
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
    fn hcom1_8x8_binary_roundtrip_smoke() {
        let tmp = std::env::temp_dir().join(format!("test_hcom1_{}.hcom1", std::process::id()));
        let (in_d, meta_d, d, nlayers, nheads, nroles, ndec) = (16, 4, D64, 3, 4, 4, 5);
        {
            let mut f = File::create(&tmp).unwrap();
            f.write_all(HCOM1_MAGIC).unwrap();
            write_u32(&mut f, HCOM1_VERSION);
            for v in [in_d, meta_d, d, nlayers, nheads, nroles, ndec] {
                write_u32(&mut f, v as u32);
            }
            for _ in 0..nroles {
                write_lin(&mut f, d, in_d + meta_d);
            }
            for _ in 0..nlayers {
                for _ in 0..6 {
                    write_lin(&mut f, d, d);
                }
                write_lin(&mut f, d, 5 * d);
                write_lin(&mut f, d, 5 * d);
                write_f16_slice(&mut f, &vec![1.0f32; d]);
            }
            write_lin(&mut f, ndec, d);
            write_lin(&mut f, in_d, d);
            write_lin(&mut f, in_d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
        }
        let m = Hcom1OperatorReasoner::load_hcom1(&tmp).expect("load hcom1");
        assert!(m.verify_frozen_0bit());
        let goal = vec![0.25f32; in_d];
        let slots = vec![
            EvidenceSlot { role: 1, vec_128d: vec![0.25f32; in_d], meta: [0.0; 4], label: "rule".into() },
            EvidenceSlot { role: 2, vec_128d: vec![-0.25f32; in_d], meta: [0.3, 0.3, 0.1, 0.1], label: "btn".into() },
        ];
        let out = m.reason(&goal, &slots);
        assert_eq!(out.q_visual_target.len(), in_d);
        assert_eq!(out.q_gap.len(), in_d);
        assert!(m.verify_frozen_0bit());
        let _ = std::fs::remove_file(&tmp);
    }
}
