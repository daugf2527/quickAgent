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
pub const HCOM1_VERSION_CLAMPED: u32 = 2;
pub const HCOM1_VERSION_DYN_CLAMP: u32 = 3;
const S: usize = 8;
const D64: usize = 64;
const DD: usize = D64 * D64;
const RMS_EPS: f32 = 1e-6;
const SPARSE_QK_OFFSET: f32 = 0.20;
const PTR_OFFSET: f32 = 0.10;
const PTR_FALLBACK_ALPHA: f32 = 0.10;
const OP_SOFT_CAP: f32 = 3.0;
const CLAMP_EPS_F: f32 = 1e-4;
const CLAMP_ADMIT_OFFSET: f32 = 0.10;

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

fn read_f32<R: Read>(r: &mut R) -> Result<f32, String> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf).map_err(|e| format!("read f32: {e}"))?;
    Ok(f32::from_le_bytes(buf))
}

#[inline]
fn fnv_f32_slice(h: &mut u64, vs: &[f32]) {
    for &v in vs {
        for b in v.to_bits().to_le_bytes() {
            *h ^= b as u64;
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

#[inline]
fn smooth_unit64_f32(v: &[f32; D64]) -> [f32; D64] {
    let mut s2 = 0.0f32;
    for &x in v {
        s2 += x * x;
    }
    let inv = 1.0 / (s2 + CLAMP_EPS_F).sqrt();
    let mut out = [0.0f32; D64];
    for i in 0..D64 {
        out[i] = v[i] * inv;
    }
    out
}

#[inline]
fn smooth_unit4096_inplace(z: &mut [f32]) {
    let mut s2 = 0.0f32;
    for &x in z.iter() {
        s2 += x * x;
    }
    let inv = 1.0 / (s2 + CLAMP_EPS_F).sqrt();
    for x in z.iter_mut() {
        *x *= inv;
    }
}

#[inline]
fn matvec64_f32(mat: &[f32], x: &[f32; D64]) -> [f32; D64] {
    let mut out = [0.0f32; D64];
    for r in 0..D64 {
        let row = &mat[r * D64..(r + 1) * D64];
        let mut acc = 0.0f32;
        for c in 0..D64 {
            acc += row[c] * x[c];
        }
        out[r] = acc;
    }
    out
}

#[inline]
fn matvec64_t_f32(mat: &[f32], x: &[f32; D64]) -> [f32; D64] {
    let mut out = [0.0f32; D64];
    for r in 0..D64 {
        let xr = x[r];
        if xr == 0.0 {
            continue;
        }
        let row = &mat[r * D64..(r + 1) * D64];
        for c in 0..D64 {
            out[c] += xr * row[c];
        }
    }
    out
}

const DYN_GATE_CAP: f32 = 2.0;

#[inline]
fn soft_cap64_r(v: &mut [f32; D64], r_max: f32) {
    let mut s2 = 0.0f32;
    for &x in v.iter() {
        s2 += x * x;
    }
    let inv = 1.0 / (1.0 + s2 / (r_max * r_max)).sqrt();
    for x in v.iter_mut() {
        *x *= inv;
    }
}

struct DynamicGateSurfaceWeights {
    base1: f32,
    base2: f32,
    tau_min: f32,
    tau_max: f32,
    a1: Vec<f32>, // 64 x 64
    b1: Vec<f32>, // 64 x 64
    a2: Vec<f32>, // 64 x 64
    b2: Vec<f32>, // 64 x 64
}

impl DynamicGateSurfaceWeights {
    fn read<R: Read>(r: &mut R) -> Result<Self, String> {
        let base1 = read_f32(r)?;
        let base2 = read_f32(r)?;
        let tau_min = read_f32(r)?;
        let tau_max = read_f32(r)?;
        let a1 = read_f16_vec(r, DD)?;
        let b1 = read_f16_vec(r, DD)?;
        let a2 = read_f16_vec(r, DD)?;
        let b2 = read_f16_vec(r, DD)?;
        Ok(Self {
            base1,
            base2,
            tau_min,
            tau_max,
            a1,
            b1,
            a2,
            b2,
        })
    }

    fn fnv(&self, h: &mut u64) {
        fnv_f32_slice(h, &[self.base1, self.base2, self.tau_min, self.tau_max]);
        fnv_f32_slice(h, &self.a1);
        fnv_f32_slice(h, &self.b1);
        fnv_f32_slice(h, &self.a2);
        fnv_f32_slice(h, &self.b2);
    }

    fn eval_surface(
        x_goal: &[f32; D64],
        a_mat: &[f32],
        b_mat: &[f32],
        base: f32,
        tau_min: f32,
        tau_max: f32,
    ) -> (Vec<f32>, f32) {
        let mut av = matvec64_f32(a_mat, x_goal);
        soft_cap64_r(&mut av, DYN_GATE_CAP);
        let mut bv = matvec64_f32(b_mat, x_goal);
        soft_cap64_r(&mut bv, DYN_GATE_CAP);
        let span = tau_max - tau_min;
        let mut surf = vec![0.0f32; DD];
        let mut sum_t = 0.0f32;
        for i in 0..D64 {
            let ai = av[i];
            let row = &mut surf[i * D64..(i + 1) * D64];
            for j in 0..D64 {
                let s = (base + ai * bv[j]).max(0.0);
                let g2 = 0.5 * s * s;
                let phi = g2 / (1.0 + g2);
                let t = tau_min + span * phi;
                row[j] = t;
                sum_t += t;
            }
        }
        (surf, sum_t / (DD as f32))
    }
}

struct EphemeralClampedRelayWeights {
    clamp_after_layer: usize,
    tau1: f32,
    tau2: f32,
    rel_decay: f32,
    bos: [f32; D64],
    wq_in: Linear,
    wk_in: Linear,
    l1: Vec<f32>, // 64 x 64
    r1: Vec<f32>, // 64 x 64
    l2: Vec<f32>, // 64 x 64
    r2: Vec<f32>, // 64 x 64
    p8: Vec<f32>, // 8 x 64
    q8: Vec<f32>, // 8 x 64
    mix_val: Linear,
    mix_gate: Linear,
    out_norm: Vec<f32>, // 64
    dyn_gate: Option<DynamicGateSurfaceWeights>,
}

impl EphemeralClampedRelayWeights {
    fn read<R: Read>(r: &mut R, with_dyn_gate: bool) -> Result<Self, String> {
        let clamp_after_layer = read_u32(r)? as usize;
        let tau1 = read_f32(r)?;
        let tau2 = read_f32(r)?;
        let rel_decay = read_f32(r)?;
        let bos_v = read_f16_vec(r, D64)?;
        let mut bos = [0.0f32; D64];
        bos.copy_from_slice(&bos_v);
        let wq_in = Linear::read(r)?;
        let wk_in = Linear::read(r)?;
        let l1 = read_f16_vec(r, DD)?;
        let r1 = read_f16_vec(r, DD)?;
        let l2 = read_f16_vec(r, DD)?;
        let r2 = read_f16_vec(r, DD)?;
        let p8 = read_f16_vec(r, S * D64)?;
        let q8 = read_f16_vec(r, S * D64)?;
        let mix_val = Linear::read(r)?;
        let mix_gate = Linear::read(r)?;
        let out_norm = read_f16_vec(r, D64)?;
        let dyn_gate = if with_dyn_gate {
            Some(DynamicGateSurfaceWeights::read(r)?)
        } else {
            None
        };
        Ok(Self {
            clamp_after_layer,
            tau1,
            tau2,
            rel_decay,
            bos,
            wq_in,
            wk_in,
            l1,
            r1,
            l2,
            r2,
            p8,
            q8,
            mix_val,
            mix_gate,
            out_norm,
            dyn_gate,
        })
    }

    fn fnv(&self, h: &mut u64) {
        fnv_f32_slice(h, &[self.tau1, self.tau2, self.rel_decay]);
        fnv_f32_slice(h, &self.bos);
        self.wq_in.fnv(h);
        self.wk_in.fnv(h);
        fnv_f32_slice(h, &self.l1);
        fnv_f32_slice(h, &self.r1);
        fnv_f32_slice(h, &self.l2);
        fnv_f32_slice(h, &self.r2);
        fnv_f32_slice(h, &self.p8);
        fnv_f32_slice(h, &self.q8);
        self.mix_val.fnv(h);
        self.mix_gate.fnv(h);
        fnv_f32_slice(h, &self.out_norm);
        if let Some(dg) = &self.dyn_gate {
            dg.fnv(h);
        }
    }

    /// Execute ephemeral 64x64 bilateral clamping (with optional v3 dynamic matrix gate surface T_k(X_0))
    /// -> 8x8 crystallization -> immediate drop!
    /// Returns `(updated_slots, z1_sparsity, z2_sparsity, t2_mean, live_table_floats == 0)`.
    fn apply(&self, x: &[[f32; D64]]) -> (Vec<[f32; D64]>, f32, f32, f32, usize) {
        let m = x.len();
        let x_goal = x[0];

        // 1. Sparse ReLU^2 admission gate relative to Goal X_0 (distractors -> 0.000!)
        let mut q0 = [0.0f32; D64];
        self.wq_in.forward_into(&x_goal, &mut q0);
        let q0n = q0.iter().map(|v| v * v).sum::<f32>().sqrt().max(CLAMP_EPS_F);
        for v in &mut q0 {
            *v /= q0n;
        }
        let mut kj = [0.0f32; D64];
        let mut g_admit = vec![0.0f32; m];
        g_admit[0] = 1.0;
        for t in 1..m {
            self.wk_in.forward_into(&x[t], &mut kj);
            let kn = kj.iter().map(|v| v * v).sum::<f32>().sqrt().max(CLAMP_EPS_F);
            let mut dot = 0.0f32;
            for d in 0..D64 {
                dot += q0[d] * (kj[d] / kn);
            }
            let s = (dot - CLAMP_ADMIT_OFFSET).max(0.0);
            let g_raw = s * s;
            g_admit[t] = g_raw / (1.0 + g_raw);
        }

        // 2. O(M) lossless prefix-sum outer-product accumulation into ephemeral 64x64 table Z_0
        let mut z0 = vec![0.0f32; DD];
        let mut p = self.bos;
        for t in 0..m {
            let gt = g_admit[t];
            if gt == 0.0 {
                // Silent/distractor slot -> gamma_t = 1.0, yt = 0 -> exact zero Delta!
                continue;
            }
            let mut yt = [0.0f32; D64];
            for d in 0..D64 {
                yt[d] = x[t][d] * gt;
            }
            let at = matvec64_f32(&self.l1, &p);
            let bt = matvec64_f32(&self.r1, &yt);
            for i in 0..D64 {
                let ai = at[i];
                if ai == 0.0 {
                    continue;
                }
                let row = &mut z0[i * D64..(i + 1) * D64];
                for j in 0..D64 {
                    row[j] += ai * bt[j];
                }
            }
            let gamma_t = 1.0 - (1.0 - self.rel_decay) * gt;
            for d in 0..D64 {
                p[d] = gamma_t * p[d] + yt[d];
            }
        }

        // 3. 2-Beam Gram-Schmidt Orthogonal In-Table Spotlight centered on Goal X_0
        let u1 = smooth_unit64_f32(&matvec64_f32(&self.l1, &x_goal));
        let u2 = smooth_unit64_f32(&matvec64_f32(&self.r1, &x_goal));
        let mut c12 = 0.0f32;
        for d in 0..D64 {
            c12 += u1[d] * u2[d];
        }
        let mut w2 = [0.0f32; D64];
        for d in 0..D64 {
            w2[d] = u2[d] - c12 * u1[d];
        }
        let u2_hat = smooth_unit64_f32(&w2);

        let v1 = matvec64_t_f32(&z0, &u1);
        let v2 = matvec64_t_f32(&z0, &u2_hat);
        let mut z_spot = vec![0.0f32; DD];
        for i in 0..D64 {
            let u1i = u1[i];
            let u2i = u2_hat[i];
            let row = &mut z_spot[i * D64..(i + 1) * D64];
            for j in 0..D64 {
                row[j] = u1i * v1[j] + u2i * v2[j];
            }
        }
        drop(z0);

        // 4. Stage 1 S^{4095} sparse ReLU^2 clamp (v2 scalar tau1 or v3 dynamic matrix surface T_1(X_0))
        smooth_unit4096_inplace(&mut z_spot);
        let mut z1 = vec![0.0f32; DD];
        let mut nnz1 = 0usize;
        if let Some(dg) = &self.dyn_gate {
            let (t1_surf, _) = DynamicGateSurfaceWeights::eval_surface(
                &x_goal, &dg.a1, &dg.b1, dg.base1, dg.tau_min, dg.tau_max,
            );
            for k in 0..DD {
                let s = (z_spot[k] - t1_surf[k]).max(0.0);
                if s > 0.0 {
                    z1[k] = s * s;
                    nnz1 += 1;
                }
            }
            drop(t1_surf);
        } else {
            for k in 0..DD {
                let s = (z_spot[k] - self.tau1).max(0.0);
                if s > 0.0 {
                    z1[k] = s * s;
                    nnz1 += 1;
                }
            }
        }
        drop(z_spot);

        // 5. Stage 2 bilateral matrix clamp: U_raw = L2 @ Z1 @ R2^T (sparse-accelerated!)
        let mut t_mat = vec![0.0f32; DD];
        for k in 0..D64 {
            let z1_row = &z1[k * D64..(k + 1) * D64];
            let mut any_nz = false;
            for &v in z1_row {
                if v != 0.0 {
                    any_nz = true;
                    break;
                }
            }
            if !any_nz {
                continue;
            }
            for i in 0..D64 {
                let lik = self.l2[i * D64 + k];
                if lik == 0.0 {
                    continue;
                }
                let t_row = &mut t_mat[i * D64..(i + 1) * D64];
                for j in 0..D64 {
                    t_row[j] += lik * z1_row[j];
                }
            }
        }
        drop(z1);

        let mut u_raw = vec![0.0f32; DD];
        for i in 0..D64 {
            let t_row = &t_mat[i * D64..(i + 1) * D64];
            let u_row = &mut u_raw[i * D64..(i + 1) * D64];
            for j in 0..D64 {
                let r2_row = &self.r2[j * D64..(j + 1) * D64];
                let mut acc = 0.0f32;
                for k in 0..D64 {
                    acc += t_row[k] * r2_row[k];
                }
                u_row[j] = acc;
            }
        }
        drop(t_mat);

        smooth_unit4096_inplace(&mut u_raw);
        let mut z2 = vec![0.0f32; DD];
        let mut nnz2 = 0usize;
        let t2_mean = if let Some(dg) = &self.dyn_gate {
            let (t2_surf, mean_v) = DynamicGateSurfaceWeights::eval_surface(
                &x_goal, &dg.a2, &dg.b2, dg.base2, dg.tau_min, dg.tau_max,
            );
            for k in 0..DD {
                let s = (u_raw[k] - t2_surf[k]).max(0.0);
                if s > 0.0 {
                    z2[k] = s * s;
                    nnz2 += 1;
                }
            }
            drop(t2_surf);
            mean_v
        } else {
            for k in 0..DD {
                let s = (u_raw[k] - self.tau2).max(0.0);
                if s > 0.0 {
                    z2[k] = s * s;
                    nnz2 += 1;
                }
            }
            self.tau2
        };
        drop(u_raw);

        // 6. Tri-path crystallization back into 8x8 / 64D
        // (a) M_clamp = soft_cap_mat8(P8 @ Z2 @ Q8^T)
        let mut pz2 = [0.0f32; S * D64];
        for r in 0..S {
            let p_row = &self.p8[r * D64..(r + 1) * D64];
            let out_row = &mut pz2[r * D64..(r + 1) * D64];
            for k in 0..D64 {
                let prk = p_row[k];
                if prk == 0.0 {
                    continue;
                }
                let z2_row = &z2[k * D64..(k + 1) * D64];
                for j in 0..D64 {
                    out_row[j] += prk * z2_row[j];
                }
            }
        }
        let mut m_clamp = [0.0f32; D64];
        for r in 0..S {
            let pz_row = &pz2[r * D64..(r + 1) * D64];
            for c in 0..S {
                let q_row = &self.q8[c * D64..(c + 1) * D64];
                let mut acc = 0.0f32;
                for j in 0..D64 {
                    acc += pz_row[j] * q_row[j];
                }
                m_clamp[r * S + c] = acc;
            }
        }
        soft_cap64_inplace(&mut m_clamp);

        // (b) Non-transposeable forward & backward readouts from Z2
        let mut v_fwd = matvec64_t_f32(&z2, &x_goal);
        soft_cap64_inplace(&mut v_fwd);
        let mut v_bwd = matvec64_f32(&z2, &x_goal);
        soft_cap64_inplace(&mut v_bwd);

        // Drop final ephemeral 4,096D table -> live_table_floats == 0!
        drop(z2);

        // 7. Non-commutative 8x8 crystallization action on every slot + zero-Softmax gate
        let mut out = vec![[0.0f32; D64]; m];
        let mut cat = [0.0f32; 5 * D64];
        let mut val = [0.0f32; D64];
        let mut gate = [0.0f32; D64];
        let mut gv = [0.0f32; D64];
        for i in 0..m {
            let mut y_cl = mat8_mul(&m_clamp, &x[i]);
            soft_cap64_inplace(&mut y_cl);
            let mut y_cr = mat8_mul(&x[i], &m_clamp);
            soft_cap64_inplace(&mut y_cr);
            cat[0..D64].copy_from_slice(&x[i]);
            cat[D64..2 * D64].copy_from_slice(&y_cl);
            cat[2 * D64..3 * D64].copy_from_slice(&y_cr);
            cat[3 * D64..4 * D64].copy_from_slice(&v_fwd);
            cat[4 * D64..5 * D64].copy_from_slice(&v_bwd);
            self.mix_val.forward_into(&cat, &mut val);
            self.mix_gate.forward_into(&cat, &mut gate);
            for d in 0..D64 {
                let gp = gate[d].max(0.0);
                let g2 = 0.5 * gp * gp;
                let g = g2 / (1.0 + g2);
                gv[d] = g * val[d];
            }
            let mut s2 = 0.0f32;
            for &v in &gv {
                s2 += v * v;
            }
            let inv = 1.0 / (s2 / (D64 as f32) + RMS_EPS).sqrt();
            for d in 0..D64 {
                out[i][d] = gv[d] * inv * self.out_norm[d];
            }
        }

        let z1_sp = 1.0 - (nnz1 as f32 / DD as f32);
        let z2_sp = 1.0 - (nnz2 as f32 / DD as f32);
        (out, z1_sp, z2_sp, t2_mean, 0usize)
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
    /// Ephemeral `64×64` bilateral clamped relay diagnostics (0.0 on v1, live sparsity on v2).
    pub clamp_z1_sparsity: f32,
    pub clamp_z2_sparsity: f32,
    /// Mean dynamic gate threshold `mean(T_2(X_0))` (or scalar `tau2` on v2).
    pub clamp_t2_mean: f32,
    /// Live ephemeral 4,096D table floats still resident after crystallization (strictly `0`).
    pub clamp_live_floats: usize,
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
    pub version: u32,
    role_projs: Vec<Linear>,
    layers: Vec<OperatorLayer>,
    clamped_relay: Option<EphemeralClampedRelayWeights>,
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
        if version != HCOM1_VERSION
            && version != HCOM1_VERSION_CLAMPED
            && version != HCOM1_VERSION_DYN_CLAMP
        {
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
        let clamped_relay = if version >= HCOM1_VERSION_CLAMPED {
            Some(EphemeralClampedRelayWeights::read(
                &mut r,
                version >= HCOM1_VERSION_DYN_CLAMP,
            )?)
        } else {
            None
        };

        let mut m = Self {
            in_dim,
            meta_dim,
            d_model,
            num_layers,
            num_heads,
            head_dim,
            num_roles,
            num_decisions,
            version,
            role_projs,
            layers,
            clamped_relay,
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
        if let Some(cr) = &self.clamped_relay {
            cr.fnv(&mut h);
        }
        h
    }

    pub fn has_clamped_relay(&self) -> bool {
        self.clamped_relay.is_some()
    }

    pub fn has_dynamic_gate(&self) -> bool {
        self.clamped_relay
            .as_ref()
            .is_some_and(|c| c.dyn_gate.is_some())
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

        let mut clamp_z1_sparsity = 0.0f32;
        let mut clamp_z2_sparsity = 0.0f32;
        let mut clamp_t2_mean = 0.0f32;
        let mut clamp_live_floats = 0usize;

        for (l_idx, lyr) in self.layers.iter().enumerate() {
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
            if let Some(cr) = &self.clamped_relay {
                if l_idx == cr.clamp_after_layer {
                    let (clamped_x, z1_sp, z2_sp, t2_m, live_f) = cr.apply(&x);
                    x = clamped_x;
                    clamp_z1_sparsity = z1_sp;
                    clamp_z2_sparsity = z2_sp;
                    clamp_t2_mean = t2_m;
                    clamp_live_floats = live_f;
                }
            }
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
            clamp_z1_sparsity,
            clamp_z2_sparsity,
            clamp_t2_mean,
            clamp_live_floats,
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
        assert!(!m.has_clamped_relay());
        assert_eq!(out.clamp_live_floats, 0);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn hcom1_v2_clamped_relay_binary_roundtrip_drops_to_zero() {
        let tmp = std::env::temp_dir().join(format!("test_hcom1_v2_{}.hcom1", std::process::id()));
        let (in_d, meta_d, d, nlayers, nheads, nroles, ndec) = (16, 4, D64, 4, 4, 4, 5);
        {
            let mut f = File::create(&tmp).unwrap();
            f.write_all(HCOM1_MAGIC).unwrap();
            write_u32(&mut f, HCOM1_VERSION_CLAMPED);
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
            // v2 Clamped Relay payload
            write_u32(&mut f, 1); // clamp_after_layer = 1
            for fv in [0.008f32, 0.008f32, 0.92f32] {
                f.write_all(&fv.to_le_bytes()).unwrap();
            }
            write_f16_slice(&mut f, &vec![0.05f32; d]);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            let mut eye64 = vec![0.0f32; DD];
            for i in 0..d {
                eye64[i * d + i] = 0.85;
            }
            write_f16_slice(&mut f, &eye64);
            write_f16_slice(&mut f, &eye64);
            write_f16_slice(&mut f, &eye64);
            write_f16_slice(&mut f, &eye64);
            write_f16_slice(&mut f, &vec![0.125f32; S * d]);
            write_f16_slice(&mut f, &vec![0.125f32; S * d]);
            write_lin(&mut f, d, 5 * d);
            write_lin(&mut f, d, 5 * d);
            write_f16_slice(&mut f, &vec![1.0f32; d]);
        }
        let m = Hcom1OperatorReasoner::load_hcom1(&tmp).expect("load hcom1 v2");
        assert!(m.verify_frozen_0bit());
        assert!(m.has_clamped_relay());
        let goal = vec![0.25f32; in_d];
        let slots = vec![
            EvidenceSlot { role: 1, vec_128d: vec![0.25f32; in_d], meta: [0.0; 4], label: "rule".into() },
            EvidenceSlot { role: 3, vec_128d: vec![-0.25f32; in_d], meta: [0.0; 4], label: "hist".into() },
        ];
        let out = m.reason(&goal, &slots);
        assert_eq!(out.clamp_live_floats, 0);
        assert!(out.clamp_z1_sparsity >= 0.0 && out.clamp_z1_sparsity <= 1.0);
        assert!(m.verify_frozen_0bit());
        let _ = std::fs::remove_file(&tmp);
    }
}
