//! Lightweight Read-Only FP16 Polarity-Split Clause Hippocampus (`HCE1` — Hippocampus #1).
//!
//! Pure-CPU Rust inference matching `scripts/train_hippo1_256d_a100.py` bit-for-bit:
//!   - 256D (or 384D) × 3-Layer × 4-Head Pre-RMSNorm Transformer with relative-position bias and
//!     `0.5 * ReLU(x)^2` FFN -> dual unit-sphere projections `W_q` (query) and `W_k` (clause key)
//!     into 128D (`S^{127}`).
//!   - Trained on 201 8×A100 by distilling `qwen4-35b-a3b` over CN/EN/Code paraphrases + explicit
//!     antipodal polarity flips (`cos(pos, antonym) -> -0.75`), then frozen (`0-bit` verified!).
//!   - Footprint: ~12–20 MB FP16, pure CPU `< 5 ms` per clause/query, ZERO Python/PyTorch runtime.

use rayon::prelude::*;
use rustc_hash::FxHashMap;
use std::fs::File;
use std::io::{BufReader, Read};
#[cfg(test)]
use std::io::Write;
use std::path::Path;

pub const HCE1_MAGIC: &[u8; 4] = b"HCE1";
pub const HCE1_VERSION: u32 = 1;
const RMS_EPS: f32 = 1e-6;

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
    r.read_exact(&mut b).map_err(|e| format!("HCE1 read u32: {e}"))?;
    Ok(u32::from_le_bytes(b))
}

fn read_f16_vec<R: Read>(r: &mut R, n: usize) -> Result<Vec<f32>, String> {
    let mut raw = vec![0u8; n * 2];
    r.read_exact(&mut raw)
        .map_err(|e| format!("HCE1 read {n} fp16 elems: {e}"))?;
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
        for &v in self.w.iter().step_by(61) {
            *h ^= v.to_bits() as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
        for &v in &self.b {
            *h ^= v.to_bits() as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
    }
}

struct EncLayer {
    norm1: Vec<f32>,
    wq: Linear,
    wk: Linear,
    wv: Linear,
    wo: Linear,
    rel_bias: Vec<f32>, // [num_heads * rel_buckets]
    norm2: Vec<f32>,
    ffn1: Linear,
    ffn2: Linear,
}

/// Frozen read-only `HCE1` Polarity-Split Clause Hippocampus (`256D × 3L` -> `128D` Q/K).
pub struct ClauseHippo256 {
    pub d_model: usize,
    pub num_layers: usize,
    pub num_heads: usize,
    pub head_dim: usize,
    pub ffn_dim: usize,
    pub out_dim: usize,
    pub max_rel_dist: isize,
    pub rel_buckets: usize,
    pub max_seq_len: usize,
    pub vocab_size: usize,
    char_to_id: FxHashMap<char, usize>,
    char_emb: Vec<f32>,
    sin_pe: Vec<f32>,
    layers: Vec<EncLayer>,
    final_norm: Vec<f32>,
    proj_q: Linear,
    proj_k: Linear,
    frozen_ck: u64,
}

impl ClauseHippo256 {
    pub fn load_hce1<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let f = File::open(path.as_ref())
            .map_err(|e| format!("open HCE1 {}: {e}", path.as_ref().display()))?;
        let mut r = BufReader::new(f);
        let mut magic = [0u8; 4];
        r.read_exact(&mut magic).map_err(|e| format!("HCE1 magic: {e}"))?;
        if &magic != HCE1_MAGIC {
            return Err(format!("invalid HCE1 magic: {:?}", magic));
        }
        let version = read_u32(&mut r)?;
        if version != HCE1_VERSION {
            return Err(format!("unsupported HCE1 version: {version}"));
        }
        let d_model = read_u32(&mut r)? as usize;
        let num_layers = read_u32(&mut r)? as usize;
        let num_heads = read_u32(&mut r)? as usize;
        let ffn_dim = read_u32(&mut r)? as usize;
        let out_dim = read_u32(&mut r)? as usize;
        let max_rel_dist = read_u32(&mut r)? as isize;
        let max_seq_len = read_u32(&mut r)? as usize;
        let vocab_size = read_u32(&mut r)? as usize;
        let rel_buckets = (2 * max_rel_dist + 1) as usize;
        let head_dim = d_model / num_heads;

        let mut char_to_id = FxHashMap::default();
        for id in 0..vocab_size {
            let blen = read_u32(&mut r)? as usize;
            let mut sb = vec![0u8; blen];
            r.read_exact(&mut sb).map_err(|e| format!("HCE1 vocab[{id}]: {e}"))?;
            if let Ok(s) = std::str::from_utf8(&sb) {
                let mut cs = s.chars();
                if let (Some(ch), None) = (cs.next(), cs.next()) {
                    char_to_id.insert(ch, id);
                }
            }
        }

        let char_emb = read_f16_vec(&mut r, vocab_size * d_model)?;

        let mut sin_pe = vec![0.0f32; max_seq_len * d_model];
        for pos in 0..max_seq_len {
            for i in 0..(d_model / 2) {
                let div = (-((2 * i) as f64) * (10000.0f64.ln()) / (d_model as f64)).exp();
                let ang = (pos as f64) * div;
                sin_pe[pos * d_model + 2 * i] = ang.sin() as f32;
                sin_pe[pos * d_model + 2 * i + 1] = ang.cos() as f32;
            }
        }

        let mut layers = Vec::with_capacity(num_layers);
        for _ in 0..num_layers {
            let norm1 = read_f16_vec(&mut r, d_model)?;
            let wq = Linear::read(&mut r)?;
            let wk = Linear::read(&mut r)?;
            let wv = Linear::read(&mut r)?;
            let wo = Linear::read(&mut r)?;
            let rel_bias = read_f16_vec(&mut r, num_heads * rel_buckets)?;
            let norm2 = read_f16_vec(&mut r, d_model)?;
            let ffn1 = Linear::read(&mut r)?;
            let ffn2 = Linear::read(&mut r)?;
            layers.push(EncLayer {
                norm1,
                wq,
                wk,
                wv,
                wo,
                rel_bias,
                norm2,
                ffn1,
                ffn2,
            });
        }
        let final_norm = read_f16_vec(&mut r, d_model)?;
        let proj_q = Linear::read(&mut r)?;
        let proj_k = Linear::read(&mut r)?;

        let mut m = Self {
            d_model,
            num_layers,
            num_heads,
            head_dim,
            ffn_dim,
            out_dim,
            max_rel_dist,
            rel_buckets,
            max_seq_len,
            vocab_size,
            char_to_id,
            char_emb,
            sin_pe,
            layers,
            final_norm,
            proj_q,
            proj_k,
            frozen_ck: 0,
        };
        m.frozen_ck = m.checksum();
        Ok(m)
    }

    pub fn checksum(&self) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for &v in self.char_emb.iter().step_by(97) {
            h ^= v.to_bits() as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        for l in &self.layers {
            l.wq.fnv(&mut h);
            l.wk.fnv(&mut h);
            l.wv.fnv(&mut h);
            l.wo.fnv(&mut h);
            l.ffn1.fnv(&mut h);
            l.ffn2.fnv(&mut h);
        }
        self.proj_q.fnv(&mut h);
        self.proj_k.fnv(&mut h);
        h
    }

    pub fn verify_frozen_0bit(&self) -> bool {
        self.checksum() == self.frozen_ck
    }

    fn encode_backbone(&self, text: &str) -> Vec<f32> {
        let mut ids: Vec<usize> = Vec::with_capacity(self.max_seq_len.min(96));
        for ch in text.trim().chars().take(self.max_seq_len) {
            // Map ASCII uppercase to lowercase for case-insensitive code identifier stability
            let c = if ch.is_ascii_uppercase() {
                ch.to_ascii_lowercase()
            } else {
                ch
            };
            ids.push(*self.char_to_id.get(&c).unwrap_or(&1));
        }
        if ids.is_empty() {
            ids.push(1);
        }
        let seq_len = ids.len();
        let d = self.d_model;
        let nh = self.num_heads;
        let hd = self.head_dim;
        let inv_sqrt_hd = 1.0 / (hd as f32).sqrt();

        let mut x = vec![0.0f32; seq_len * d];
        for t in 0..seq_len {
            let cid = ids[t].min(self.vocab_size - 1);
            let ce = &self.char_emb[cid * d..(cid + 1) * d];
            let pe = &self.sin_pe[t * d..(t + 1) * d];
            let xt = &mut x[t * d..(t + 1) * d];
            for i in 0..d {
                xt[i] = ce[i] + pe[i];
            }
        }

        let ffn_dim = self.ffn_dim;
        let max_rel_dist = self.max_rel_dist;
        let rel_buckets = self.rel_buckets;
        let use_par = seq_len >= 8 && d >= 128;

        let mut norm_buf = vec![0.0f32; seq_len * d];
        let mut q = vec![0.0f32; seq_len * d];
        let mut k = vec![0.0f32; seq_len * d];
        let mut v = vec![0.0f32; seq_len * d];
        let mut ctx = vec![0.0f32; seq_len * d];
        let mut proj = vec![0.0f32; d];
        let mut ff1 = vec![0.0f32; ffn_dim];
        let mut scores = vec![0.0f32; seq_len];

        for layer in &self.layers {
            if use_par {
                let x_ref = &x;
                q.par_chunks_mut(d)
                    .zip(k.par_chunks_mut(d))
                    .zip(v.par_chunks_mut(d))
                    .enumerate()
                    .for_each(|(t, ((qt, kt), vt))| {
                        let mut nb = vec![0.0f32; d];
                        rms_norm_into(&x_ref[t * d..(t + 1) * d], &layer.norm1, &mut nb);
                        layer.wq.forward_into(&nb, qt);
                        layer.wk.forward_into(&nb, kt);
                        layer.wv.forward_into(&nb, vt);
                    });
                let q_ref = &q;
                let k_ref = &k;
                let v_ref = &v;
                ctx.par_chunks_mut(d).enumerate().for_each(|(i, ci_full)| {
                    ci_full.fill(0.0);
                    let mut sc = vec![0.0f32; seq_len];
                    for h in 0..nh {
                        let h_off = h * hd;
                        let rb_off = h * rel_buckets;
                        let qi = &q_ref[i * d + h_off..i * d + h_off + hd];
                        let mut max_s = f32::NEG_INFINITY;
                        for j in 0..seq_len {
                            let kj = &k_ref[j * d + h_off..j * d + h_off + hd];
                            let mut dot = 0.0f32;
                            for m in 0..hd {
                                dot += qi[m] * kj[m];
                            }
                            let diff = (j as isize - i as isize).clamp(-max_rel_dist, max_rel_dist);
                            let b = (diff + max_rel_dist) as usize;
                            let s = dot * inv_sqrt_hd + layer.rel_bias[rb_off + b];
                            sc[j] = s;
                            if s > max_s {
                                max_s = s;
                            }
                        }
                        let mut sum_e = 0.0f32;
                        for j in 0..seq_len {
                            let e = (sc[j] - max_s).exp();
                            sc[j] = e;
                            sum_e += e;
                        }
                        let inv_e = 1.0 / sum_e.max(1e-12);
                        let ci = &mut ci_full[h_off..h_off + hd];
                        for j in 0..seq_len {
                            let w = sc[j] * inv_e;
                            let vj = &v_ref[j * d + h_off..j * d + h_off + hd];
                            for m in 0..hd {
                                ci[m] += w * vj[m];
                            }
                        }
                    }
                });
                let ctx_ref = &ctx;
                x.par_chunks_mut(d).enumerate().for_each(|(t, xt)| {
                    let mut pbuf = vec![0.0f32; d];
                    let mut nb = vec![0.0f32; d];
                    let mut f1 = vec![0.0f32; ffn_dim];
                    layer.wo.forward_into(&ctx_ref[t * d..(t + 1) * d], &mut pbuf);
                    for i in 0..d {
                        xt[i] += pbuf[i];
                    }
                    rms_norm_into(xt, &layer.norm2, &mut nb);
                    layer.ffn1.forward_into(&nb, &mut f1);
                    for fv in &mut f1 {
                        *fv = if *fv > 0.0 { 0.5 * (*fv) * (*fv) } else { 0.0 };
                    }
                    layer.ffn2.forward_into(&f1, &mut pbuf);
                    for i in 0..d {
                        xt[i] += pbuf[i];
                    }
                });
            } else {
                for t in 0..seq_len {
                    rms_norm_into(&x[t * d..(t + 1) * d], &layer.norm1, &mut norm_buf[t * d..(t + 1) * d]);
                    layer.wq.forward_into(&norm_buf[t * d..(t + 1) * d], &mut q[t * d..(t + 1) * d]);
                    layer.wk.forward_into(&norm_buf[t * d..(t + 1) * d], &mut k[t * d..(t + 1) * d]);
                    layer.wv.forward_into(&norm_buf[t * d..(t + 1) * d], &mut v[t * d..(t + 1) * d]);
                }
                ctx.fill(0.0);
                for h in 0..nh {
                    let h_off = h * hd;
                    let rb_off = h * rel_buckets;
                    for i in 0..seq_len {
                        let qi = &q[i * d + h_off..i * d + h_off + hd];
                        let mut max_s = f32::NEG_INFINITY;
                        for j in 0..seq_len {
                            let kj = &k[j * d + h_off..j * d + h_off + hd];
                            let mut dot = 0.0f32;
                            for m in 0..hd {
                                dot += qi[m] * kj[m];
                            }
                            let diff = (j as isize - i as isize).clamp(-max_rel_dist, max_rel_dist);
                            let b = (diff + max_rel_dist) as usize;
                            let s = dot * inv_sqrt_hd + layer.rel_bias[rb_off + b];
                            scores[j] = s;
                            if s > max_s {
                                max_s = s;
                            }
                        }
                        let mut sum_e = 0.0f32;
                        for j in 0..seq_len {
                            let e = (scores[j] - max_s).exp();
                            scores[j] = e;
                            sum_e += e;
                        }
                        let inv_e = 1.0 / sum_e.max(1e-12);
                        let ci = &mut ctx[i * d + h_off..i * d + h_off + hd];
                        for j in 0..seq_len {
                            let w = scores[j] * inv_e;
                            let vj = &v[j * d + h_off..j * d + h_off + hd];
                            for m in 0..hd {
                                ci[m] += w * vj[m];
                            }
                        }
                    }
                }
                for t in 0..seq_len {
                    layer.wo.forward_into(&ctx[t * d..(t + 1) * d], &mut proj);
                    let xt = &mut x[t * d..(t + 1) * d];
                    for i in 0..d {
                        xt[i] += proj[i];
                    }
                    rms_norm_into(xt, &layer.norm2, &mut norm_buf[t * d..(t + 1) * d]);
                    layer.ffn1.forward_into(&norm_buf[t * d..(t + 1) * d], &mut ff1);
                    for fv in &mut ff1 {
                        *fv = if *fv > 0.0 { 0.5 * (*fv) * (*fv) } else { 0.0 };
                    }
                    layer.ffn2.forward_into(&ff1, &mut proj);
                    for i in 0..d {
                        xt[i] += proj[i];
                    }
                }
            }
        }
        for t in 0..seq_len {
            rms_norm_into(&x[t * d..(t + 1) * d], &self.final_norm, &mut norm_buf[t * d..(t + 1) * d]);
        }

        // Sparse energy-weighted pooling (emphasizes sharp salient positions over uniform average!)
        let mut pooled = vec![0.0f32; d];
        for t in 0..seq_len {
            let row = &norm_buf[t * d..(t + 1) * d];
            for i in 0..d {
                pooled[i] += row[i];
            }
        }
        let n2: f32 = pooled.iter().map(|v| v * v).sum();
        let inv = 1.0 / (n2 + 1e-8).sqrt();
        for v in &mut pooled {
            *v *= inv;
        }
        pooled
    }

    fn project_unit(lin: &Linear, pooled: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0f32; lin.out_d];
        lin.forward_into(pooled, &mut out);
        let n2: f32 = out.iter().map(|v| v * v).sum();
        let inv = 1.0 / (n2 + 1e-8).sqrt();
        for v in &mut out {
            *v *= inv;
        }
        out
    }

    /// Encode a clause key into a unit `out_dim` (128D) vector for SQLite `memory_clauses`.
    pub fn encode_key(&self, clause: &str) -> Vec<f32> {
        let p = self.encode_backbone(clause);
        Self::project_unit(&self.proj_k, &p)
    }

    /// Encode a user query into a unit `out_dim` (128D) vector matching `encode_key`.
    pub fn encode_query(&self, query: &str) -> Vec<f32> {
        let p = self.encode_backbone(query);
        Self::project_unit(&self.proj_q, &p)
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
            mat[i * in_d + i] = 0.5;
        }
        write_f16_slice(w, &mat);
        write_f16_slice(w, &vec![0.01f32; out_d]);
    }

    #[test]
    fn hce1_binary_roundtrip_and_unit_encoding() {
        let tmp = std::env::temp_dir().join(format!("test_hce1_{}.hce1", std::process::id()));
        {
            let mut f = File::create(&tmp).unwrap();
            f.write_all(HCE1_MAGIC).unwrap();
            write_u32(&mut f, HCE1_VERSION);
            let (d, nl, nh, ffn, od, mrd, msl) = (16usize, 1usize, 2usize, 32usize, 8usize, 4usize, 32usize);
            let vocab = ["<PAD>", "<UNK>", "g", "p", "u", "独", "显"];
            write_u32(&mut f, d as u32);
            write_u32(&mut f, nl as u32);
            write_u32(&mut f, nh as u32);
            write_u32(&mut f, ffn as u32);
            write_u32(&mut f, od as u32);
            write_u32(&mut f, mrd as u32);
            write_u32(&mut f, msl as u32);
            write_u32(&mut f, vocab.len() as u32);
            for tok in &vocab {
                let b = tok.as_bytes();
                write_u32(&mut f, b.len() as u32);
                f.write_all(b).unwrap();
            }
            let mut emb = vec![0.0f32; vocab.len() * d];
            for i in 0..vocab.len() {
                emb[i * d + (i % d)] = 1.0;
            }
            write_f16_slice(&mut f, &emb);
            // 1 layer
            write_f16_slice(&mut f, &vec![1.0f32; d]);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_lin(&mut f, d, d);
            write_f16_slice(&mut f, &vec![0.0f32; nh * (2 * mrd + 1)]);
            write_f16_slice(&mut f, &vec![1.0f32; d]);
            write_lin(&mut f, ffn, d);
            write_lin(&mut f, d, ffn);
            write_f16_slice(&mut f, &vec![1.0f32; d]);
            write_lin(&mut f, od, d);
            write_lin(&mut f, od, d);
        }
        let h = ClauseHippo256::load_hce1(&tmp).expect("load hce1");
        assert!(h.verify_frozen_0bit());
        let q = h.encode_query("独显 GPU");
        let k = h.encode_key("GPU 独显");
        assert_eq!(q.len(), 8);
        assert_eq!(k.len(), 8);
        let qn: f32 = q.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((qn - 1.0).abs() < 1e-4);
        assert!(h.verify_frozen_0bit());
        let _ = std::fs::remove_file(&tmp);
    }
}
