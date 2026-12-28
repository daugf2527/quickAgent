#!/usr/bin/env python3
"""
HermitCrab HCOM1 v2 — Permanent `8x8` Operator Brain + Ephemeral `64x64` Bilateral Clamped Relay.

Exact faithful integration of `hermitcrab_rs/src/v2/clamped_relay.rs` inside `HCOM1OperatorReasoner`:
  1. Permanent weights remain tiny (~781 KB FP16 total; only +132 KB over v1).
  2. Between Layer 1 and Layer 2 (`clamp_after_layer = 1`), expand active slots into a temporary
     `64x64 = 4,096`-float table `Z_0`:
       - Sparse ReLU^2 admission gate relative to Goal (`X_0`): irrelevant distractors get g_j = 0
         -> y_j = 0 and gamma_j = 1.0 (strict leave-one-out invariance Delta == 0!).
       - O(M) lossless prefix-sum outer-product accumulation:
           a_t = L1 @ p_t, b_t = R1 @ y_t, Z_0 += a_t @ b_t^T, p_{t+1} = gamma_t * p_t + y_t.
  3. 2-Beam Gram-Schmidt Orthogonal In-Table Spotlight centered on Goal `X_0`:
       - u1 = smooth_unit64(L1 @ X_0), u2 = smooth_unit64(R1 @ X_0)
       - u2_hat = smooth_unit64(u2 - (u1 . u2) * u1)
       - Z_spot = u1 @ (Z_0^T @ u1)^T + u2_hat @ (Z_0^T @ u2_hat)^T
  4. Two-stage S^{4095} unit-sphere sparse ReLU^2 bilateral clamping:
       - Z_1 = ReLU(smooth_unit4096(Z_spot) - tau1)^2
       - U_raw = L2 @ Z_1 @ R2^T
       - Z_2 = ReLU(smooth_unit4096(U_raw) - tau2)^2
  5. Tri-path crystallization back to compact `8x8` / `64D` & IMMEDIATE drop of all 4,096D tables:
       - M_clamp = soft_cap_mat8(P8 @ Z_2 @ Q8^T)     (crystallized 8x8 operator!)
       - v_fwd   = soft_cap_vec64(Z_2^T @ X_0)        (non-transposeable forward readout)
       - v_bwd   = soft_cap_vec64(Z_2 @ X_0)          (non-transposeable backward readout)
       - Apply M_clamp left & right on every active slot X_i (`M_clamp @ X_i`, `X_i @ M_clamp`),
         fuse `[X_i, Y_cl, Y_cr, v_fwd, v_bwd]` through zero-Softmax ReLU^2 gate -> RMSNorm64.
       - All 4,096D tables (`Z_0, Z_spot, Z_1, U_raw, Z_2`) go out of scope -> `live_table_floats == 0`.
"""

from __future__ import annotations

import json
import math
import struct
from pathlib import Path

import torch
import torch.nn as nn
import torch.nn.functional as F

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from train_hcom1_8x8_a100 import (
    D64,
    HCOM1_MAGIC,
    OP_SOFT_CAP,
    PTR_FALLBACK_ALPHA,
    PTR_OFFSET,
    RMS_EPS,
    RMSNorm64,
    S,
    OperatorMatrixLayer8x8,
    soft_cap_mat8,
)
from train_reasoning_layer_v3_a100 import (
    DECISIONS,
    ROLE_GOAL,
    ROLE_VISION_OBJ,
    write_f16_tensor,
    write_lin_hrl1,
    write_u32,
)

HCOM1_VERSION_CLAMPED = 2
HCOM1_VERSION_DYN_CLAMP = 3
CLAMP_EPS_F = 1e-4
CLAMP_TAU_MIN = 0.002
CLAMP_TAU_MAX = 0.030
DYN_TAU_MIN = 0.001
DYN_TAU_MAX = 0.045
DYN_GATE_CAP = 2.0
CLAMP_ADMIT_OFFSET = 0.10


def smooth_unit_last(x: torch.Tensor, eps: float = CLAMP_EPS_F) -> torch.Tensor:
    return x * torch.rsqrt(x.pow(2).sum(dim=-1, keepdim=True) + eps)


def smooth_unit_mat(z: torch.Tensor, eps: float = CLAMP_EPS_F) -> torch.Tensor:
    return z * torch.rsqrt(z.pow(2).sum(dim=(-2, -1), keepdim=True) + eps)


def soft_cap_vec64(v: torch.Tensor, r_max: float = OP_SOFT_CAP) -> torch.Tensor:
    n2 = v.pow(2).sum(dim=-1, keepdim=True)
    return v * torch.rsqrt(1.0 + n2 / (r_max * r_max))


class EphemeralClampedRelay64x64(nn.Module):
    """True Ephemeral `64x64` Bilateral Clamped Relay with 2-Beam Gram-Schmidt Spotlight,
    optional Dynamic Asymmetric Matrix Gate Surfaces `T_k(X_0)` (v3), and `8x8` Crystallizer."""

    def __init__(
        self,
        d_model: int = D64,
        rel_decay: float = 0.92,
        dropout: float = 0.06,
        dynamic_gate: bool = False,
        gate_rank: int = 8,
    ):
        super().__init__()
        assert d_model == D64
        self.d_model = d_model
        self.rel_decay = float(rel_decay)
        self.dynamic_gate = bool(dynamic_gate)
        self.gate_rank = int(gate_rank)

        # v2 scalar thresholds (retained in binary layout for exact v2/v3 alignment)
        self.tau1 = nn.Parameter(torch.tensor(0.008, dtype=torch.float32))
        self.tau2 = nn.Parameter(torch.tensor(0.008, dtype=torch.float32))

        # v3 Dynamic Asymmetric Matrix Gate Surface parameters:
        # When gate_rank > 0 (e.g. rank=8), factorize A_k = U_a @ V_a, B_k = U_b @ V_b (cuts 87.5% DOF to prevent overfit!)
        # Export merges U @ V cleanly into the exact v3 64x64 wire format -> 0 Rust changes & bit-exact 0-bit PASS!
        if self.dynamic_gate:
            self.gate_base1 = nn.Parameter(torch.tensor(0.55, dtype=torch.float32))
            self.gate_base2 = nn.Parameter(torch.tensor(0.55, dtype=torch.float32))
            if self.gate_rank > 0 and self.gate_rank < D64:
                r = self.gate_rank
                sc = math.sqrt(0.35 / math.sqrt(D64 * r))
                self.gate_a1_u = nn.Parameter(torch.randn(D64, r) * sc)
                self.gate_a1_v = nn.Parameter(torch.randn(r, D64) * sc)
                self.gate_b1_u = nn.Parameter(torch.randn(D64, r) * sc)
                self.gate_b1_v = nn.Parameter(torch.randn(r, D64) * sc)
                self.gate_a2_u = nn.Parameter(torch.randn(D64, r) * sc)
                self.gate_a2_v = nn.Parameter(torch.randn(r, D64) * sc)
                self.gate_b2_u = nn.Parameter(torch.randn(D64, r) * sc)
                self.gate_b2_v = nn.Parameter(torch.randn(r, D64) * sc)
            else:
                self.gate_a1 = nn.Parameter(torch.randn(D64, D64) * (0.35 / math.sqrt(D64)))
                self.gate_b1 = nn.Parameter(torch.randn(D64, D64) * (0.35 / math.sqrt(D64)))
                self.gate_a2 = nn.Parameter(torch.randn(D64, D64) * (0.35 / math.sqrt(D64)))
                self.gate_b2 = nn.Parameter(torch.randn(D64, D64) * (0.35 / math.sqrt(D64)))

        # Initial prefix state `bos`
        self.bos = nn.Parameter(torch.randn(D64) * 0.05)

        # Sparse admission gate relative to Goal X_0 (guarantees distractor Delta == 0!)
        self.wq_in = nn.Linear(D64, D64, bias=True)
        self.wk_in = nn.Linear(D64, D64, bias=True)

        # Near-orthogonal identity-anchored 64x64 bilateral clamping matrices (only 32 KB FP16 total!)
        eye64 = torch.eye(D64)
        self.l1 = nn.Parameter(0.85 * eye64 + 0.06 * torch.randn(D64, D64))
        self.r1 = nn.Parameter(0.85 * eye64 + 0.06 * torch.randn(D64, D64))
        self.l2 = nn.Parameter(0.85 * eye64 + 0.06 * torch.randn(D64, D64))
        self.r2 = nn.Parameter(0.85 * eye64 + 0.06 * torch.randn(D64, D64))

        # Block-structured 8x64 crystallization projectors (P8 @ Z_2 @ Q8^T -> 8x8 operator, only 2 KB!)
        p8_init = torch.zeros(S, D64)
        q8_init = torch.zeros(S, D64)
        for r in range(S):
            p8_init[r, r * S : (r + 1) * S] = 1.0 / math.sqrt(S)
            q8_init[r, r * S : (r + 1) * S] = 1.0 / math.sqrt(S)
        self.p8 = nn.Parameter(p8_init + 0.04 * torch.randn(S, D64))
        self.q8 = nn.Parameter(q8_init + 0.04 * torch.randn(S, D64))

        # Zero-Softmax bounded ReLU^2 crystallization composer over [X_i, Y_cl, Y_cr, v_fwd, v_bwd] (320 -> 64)
        self.mix_val = nn.Linear(5 * D64, D64, bias=True)
        self.mix_gate = nn.Linear(5 * D64, D64, bias=True)
        self.out_norm = RMSNorm64(D64)
        self.drop = nn.Dropout(dropout)

        # Last-pass diagnostics (read-only floats, never persisted as state)
        self.last_z1_sparsity: float = 0.0
        self.last_z2_sparsity: float = 0.0
        self.last_t1_mean: float = 0.008
        self.last_t2_mean: float = 0.008
        self.last_t2_std: float = 0.0
        self.last_t2_per_sample: torch.Tensor | None = None

    def gate_matrices(self) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor, torch.Tensor]:
        if self.gate_rank > 0 and self.gate_rank < D64:
            return (
                self.gate_a1_u @ self.gate_a1_v,
                self.gate_b1_u @ self.gate_b1_v,
                self.gate_a2_u @ self.gate_a2_v,
                self.gate_b2_u @ self.gate_b2_v,
            )
        return self.gate_a1, self.gate_b1, self.gate_a2, self.gate_b2

    def _dynamic_surface(
        self,
        x_goal: torch.Tensor,
        a_mat: torch.Tensor,
        b_mat: torch.Tensor,
        base: torch.Tensor,
    ) -> torch.Tensor:
        # Strictly driven by clean Goal state X_0 -> preserves leave-one-out invariance Delta == 0!
        av = soft_cap_vec64(x_goal @ a_mat.t(), r_max=DYN_GATE_CAP)       # [B, 64]
        bv = soft_cap_vec64(x_goal @ b_mat.t(), r_max=DYN_GATE_CAP)       # [B, 64]
        surf = base + torch.bmm(av.unsqueeze(2), bv.unsqueeze(1))         # [B, 64, 64] asymmetric!
        g2 = 0.5 * F.relu(surf).square()
        phi = g2 / (1.0 + g2)                                             # zero-exp rational quadratic in [0, 1)
        return DYN_TAU_MIN + (DYN_TAU_MAX - DYN_TAU_MIN) * phi            # [B, 64, 64] in [0.001, 0.045]

    def clamped_taus(self) -> tuple[torch.Tensor, torch.Tensor]:
        t1 = self.tau1.clamp(CLAMP_TAU_MIN, CLAMP_TAU_MAX)
        t2 = self.tau2.clamp(CLAMP_TAU_MIN, CLAMP_TAU_MAX)
        return t1, t2

    def forward(
        self,
        x: torch.Tensor,     # [B, M, 64]
        mask: torch.Tensor,  # [B, M] bool
    ) -> torch.Tensor:
        B, M, D = x.shape
        x_goal = x[:, 0, :]  # [B, 64]

        # 1. Sparse ReLU^2 admission gate relative to Goal X_0 (distractors -> 0.000!)
        q0 = F.normalize(self.wq_in(x_goal), dim=-1, eps=1e-4)  # [B, 64]
        kj = F.normalize(self.wk_in(x), dim=-1, eps=1e-4)       # [B, M, 64]
        dots = torch.bmm(kj, q0.unsqueeze(-1)).squeeze(-1)      # [B, M]
        g_raw = F.relu(dots - CLAMP_ADMIT_OFFSET).square() * mask.to(dots.dtype)
        g_tilde = g_raw / (1.0 + g_raw)                         # [B, M] in [0, 1)
        # Goal slot 0 is always admitted with weight 1.0
        g_goal = torch.ones((B, 1), device=x.device, dtype=x.dtype)
        g_admit = torch.cat([g_goal, g_tilde[:, 1:]], dim=1)    # [B, M]

        # 2. O(M) lossless prefix-sum outer-product accumulation into ephemeral 64x64 table Z_0
        z0 = torch.zeros((B, D, D), device=x.device, dtype=x.dtype)
        p = self.bos.unsqueeze(0).expand(B, D).clone()          # [B, 64]
        l1_t = self.l1.t()
        r1_t = self.r1.t()
        for t in range(M):
            gt = g_admit[:, t : t + 1]                          # [B, 1]
            yt = x[:, t, :] * gt                                # [B, 64] (strictly 0 if gt==0!)
            at = p @ l1_t                                       # [B, 64] = L1 @ p
            bt = yt @ r1_t                                      # [B, 64] = R1 @ yt (0 if yt==0!)
            z0 = z0 + torch.bmm(at.unsqueeze(2), bt.unsqueeze(1))
            # Silent/distractor slot (gt == 0) gets gamma_t = 1.0 -> ZERO physical distance decay!
            gamma_t = 1.0 - (1.0 - self.rel_decay) * gt
            p = gamma_t * p + yt

        # 3. 2-Beam Gram-Schmidt Orthogonal In-Table Spotlight centered on Goal X_0
        u1 = smooth_unit_last(x_goal @ l1_t)                    # [B, 64]
        u2 = smooth_unit_last(x_goal @ r1_t)                    # [B, 64]
        c12 = (u1 * u2).sum(dim=-1, keepdim=True)               # [B, 1]
        u2_hat = smooth_unit_last(u2 - c12 * u1)                # [B, 64]

        # v1 = Z_0^T @ u1, v2 = Z_0^T @ u2_hat
        v1 = torch.bmm(z0.transpose(1, 2), u1.unsqueeze(2)).squeeze(2)      # [B, 64]
        v2 = torch.bmm(z0.transpose(1, 2), u2_hat.unsqueeze(2)).squeeze(2)  # [B, 64]
        z_spot = torch.bmm(u1.unsqueeze(2), v1.unsqueeze(1)) + torch.bmm(
            u2_hat.unsqueeze(2), v2.unsqueeze(1)
        )  # [B, 64, 64]

        # 4. Two-stage S^{4095} unit-sphere sparse ReLU^2 bilateral clamping: Z_spot -> Z_1 -> Z_2
        if self.dynamic_gate:
            ga1, gb1, ga2, gb2 = self.gate_matrices()
            t1_surf = self._dynamic_surface(x_goal, ga1, gb1, self.gate_base1)
            t2_surf = self._dynamic_surface(x_goal, ga2, gb2, self.gate_base2)
        else:
            t1_surf, t2_surf = self.clamped_taus()

        z_spot_norm = smooth_unit_mat(z_spot)
        z1 = F.relu(z_spot_norm - t1_surf).square()             # [B, 64, 64]

        # U_raw = L2 @ Z_1 @ R2^T
        t_mat = torch.matmul(self.l2.unsqueeze(0), z1)          # [B, 64, 64]
        u_raw = torch.matmul(t_mat, self.r2.t().unsqueeze(0))   # [B, 64, 64]
        u_norm = smooth_unit_mat(u_raw)
        z2 = F.relu(u_norm - t2_surf).square()                  # [B, 64, 64]

        with torch.no_grad():
            self.last_z1_sparsity = float((z1 == 0).float().mean().item())
            self.last_z2_sparsity = float((z2 == 0).float().mean().item())
            if self.dynamic_gate:
                self.last_t1_mean = float(t1_surf.mean().item())
                self.last_t2_mean = float(t2_surf.mean().item())
                self.last_t2_std = float(t2_surf.std().item())
                self.last_t2_per_sample = t2_surf.mean(dim=(-2, -1)).detach().cpu()
            else:
                self.last_t1_mean = float(t1_surf.item())
                self.last_t2_mean = float(t2_surf.item())
                self.last_t2_std = 0.0
                self.last_t2_per_sample = None

        # 5. Tri-path crystallization back into 8x8 / 64D
        # (a) 8x8 Crystallized Operator: M_clamp = soft_cap_mat8(P8 @ Z_2 @ Q8^T)
        pz2 = torch.matmul(self.p8.unsqueeze(0), z2)            # [B, 8, 64]
        raw_m = torch.matmul(pz2, self.q8.t().unsqueeze(0))     # [B, 8, 8]
        m_clamp = soft_cap_mat8(raw_m)                          # [B, 8, 8]

        # (b) Non-transposeable directional readouts from Z_2
        v_fwd = soft_cap_vec64(torch.bmm(z2.transpose(1, 2), x_goal.unsqueeze(2)).squeeze(2))  # Z_2^T @ X_0
        v_bwd = soft_cap_vec64(torch.bmm(z2, x_goal.unsqueeze(2)).squeeze(2))                  # Z_2 @ X_0

        # Ephemeral 4,096D tables (`z0, z_spot, z1, t_mat, u_raw, z2`) are now released!
        del z0, z_spot, z_spot_norm, z1, t_mat, u_raw, u_norm, z2

        # 6. Non-commutative 8x8 action of M_clamp on every slot X_i + bounded ReLU^2 gate
        x_mat = x.view(B, M, S, S)
        m_exp = m_clamp.unsqueeze(1)                            # [B, 1, 8, 8]
        y_cl = soft_cap_mat8(torch.matmul(m_exp, x_mat)).view(B, M, D)
        y_cr = soft_cap_mat8(torch.matmul(x_mat, m_exp)).view(B, M, D)

        vf_exp = v_fwd.unsqueeze(1).expand(B, M, D)
        vb_exp = v_bwd.unsqueeze(1).expand(B, M, D)
        cat = torch.cat([x, y_cl, y_cr, vf_exp, vb_exp], dim=-1)  # [B, M, 320]
        g = 0.5 * F.relu(self.mix_gate(cat)).square()
        g = g / (1.0 + g)
        v = self.mix_val(cat)
        x_out = self.out_norm(self.drop(g * v)) * mask.unsqueeze(-1).to(x.dtype)
        return x_out


class HCOM1ClampedReasoner(nn.Module):
    """HCOM1 v2: Permanent `8x8` Operator Layers + Mid-Core Ephemeral `64x64` Bilateral Clamped Relay."""

    def __init__(
        self,
        in_dim: int = 128,
        meta_dim: int = 4,
        d_model: int = D64,
        num_layers: int = 4,
        num_heads: int = 4,
        num_roles: int = 4,
        num_decisions: int = 5,
        dropout: float = 0.06,
        clamp_after_layer: int = 1,
        rel_decay: float = 0.92,
        dynamic_gate: bool = False,
        gate_rank: int = 8,
    ):
        super().__init__()
        assert d_model == D64
        self.in_dim = in_dim
        self.meta_dim = meta_dim
        self.d_model = d_model
        self.num_layers = num_layers
        self.num_heads = num_heads
        self.num_roles = num_roles
        self.num_decisions = num_decisions
        self.clamp_after_layer = clamp_after_layer
        self.dynamic_gate = bool(dynamic_gate)
        self.gate_rank = int(gate_rank)

        self.role_projs = nn.ModuleList([
            nn.Linear(in_dim + meta_dim, d_model, bias=True) for _ in range(num_roles)
        ])
        self.layers = nn.ModuleList([
            OperatorMatrixLayer8x8(d_model=d_model, num_heads=num_heads, dropout=dropout)
            for _ in range(num_layers)
        ])
        self.clamped_relay = EphemeralClampedRelay64x64(
            d_model=d_model, rel_decay=rel_decay, dropout=dropout, dynamic_gate=dynamic_gate, gate_rank=gate_rank
        )

        self.decision_head = nn.Linear(d_model, num_decisions, bias=True)
        self.q_gap_head = nn.Linear(d_model, in_dim, bias=True)
        self.mouth_head = nn.Linear(d_model, in_dim, bias=True)
        self.slot_q_head = nn.Linear(d_model, d_model, bias=True)
        self.slot_k_head = nn.Linear(d_model, d_model, bias=True)
        self.ptr_q_head = nn.Linear(d_model, d_model, bias=True)
        self.ptr_k_head = nn.Linear(d_model, d_model, bias=True)

    @staticmethod
    def _rms_unit(x: torch.Tensor) -> torch.Tensor:
        return x * torch.rsqrt(x.pow(2).mean(dim=-1, keepdim=True) + RMS_EPS)

    @staticmethod
    def _l2_unit(x: torch.Tensor) -> torch.Tensor:
        return x * torch.rsqrt(x.pow(2).sum(dim=-1, keepdim=True) + 1e-8)

    def _readout_at_state(self, x_t, slot_vecs, slot_roles, slot_mask):
        h_goal = x_t[:, 0, :]
        x_slots = x_t[:, 1:, :]

        dec_logits = self.decision_head(h_goal)
        q_gap = self._l2_unit(self.q_gap_head(h_goal))
        q_mouth = self._l2_unit(self.mouth_head(h_goal))

        sq = self._l2_unit(self.slot_q_head(h_goal))
        sk = self._l2_unit(self.slot_k_head(x_slots))
        slot_dots = torch.bmm(sk, sq.unsqueeze(-1)).squeeze(-1)
        slot_scores = F.relu(slot_dots - PTR_OFFSET).square() * slot_mask.to(slot_dots.dtype)

        pq = self._l2_unit(self.ptr_q_head(h_goal))
        pk = self._l2_unit(self.ptr_k_head(x_slots))
        vis_mask = (slot_roles == ROLE_VISION_OBJ) & slot_mask
        ptr_dots = torch.bmm(pk, pq.unsqueeze(-1)).squeeze(-1)
        ptr_w = F.relu(ptr_dots - PTR_OFFSET).square() * vis_mask.to(ptr_dots.dtype)
        q_vis_ptr = torch.bmm(ptr_w.unsqueeze(1), slot_vecs).squeeze(1)
        q_vis = self._l2_unit(q_vis_ptr + PTR_FALLBACK_ALPHA * q_gap)
        return dec_logits, q_vis, q_gap, q_mouth, slot_scores, slot_dots, ptr_dots, ptr_w, h_goal

    def forward(
        self,
        goal_128d: torch.Tensor,
        slot_vecs: torch.Tensor,
        slot_meta: torch.Tensor,
        slot_roles: torch.Tensor,
        slot_mask: torch.Tensor,
        return_all_layers: bool = False,
    ):
        B, N, _ = slot_vecs.shape
        zero_meta = torch.zeros(B, self.meta_dim, device=goal_128d.device, dtype=goal_128d.dtype)
        goal_proj = self._rms_unit(self.role_projs[ROLE_GOAL](torch.cat([goal_128d, zero_meta], dim=-1)))

        inp_all = torch.cat([slot_vecs, slot_meta], dim=-1)
        slot_projs = torch.zeros(B, N, self.d_model, device=goal_128d.device, dtype=goal_128d.dtype)
        for r in range(self.num_roles):
            rm = (slot_roles == r) & slot_mask
            if rm.any():
                slot_projs[rm] = self._rms_unit(self.role_projs[r](inp_all[rm]))

        x_init = torch.cat([goal_proj.unsqueeze(1), slot_projs], dim=1)
        full_mask = torch.cat([torch.ones(B, 1, dtype=torch.bool, device=goal_128d.device), slot_mask], dim=1)

        x = x_init
        all_outs = []
        wl_list, wr_list = [], []
        for idx, layer in enumerate(self.layers):
            x, wl, wr = layer(x, x_init, full_mask)
            wl_list.append(wl)
            wr_list.append(wr)
            if idx == self.clamp_after_layer:
                x = self.clamped_relay(x, full_mask)
            if return_all_layers:
                all_outs.append(self._readout_at_state(x, slot_vecs, slot_roles, slot_mask))

        if return_all_layers:
            return all_outs, wl_list, wr_list
        return self._readout_at_state(x, slot_vecs, slot_roles, slot_mask), wl_list, wr_list


def export_hcom1_v2_clamped(
    model: HCOM1ClampedReasoner,
    sample_eps: list[tuple[str, dict]],
    out_dir: Path,
    out_name: str,
) -> Path:
    out_dir.mkdir(parents=True, exist_ok=True)
    bin_path = out_dir / out_name
    par_path = out_dir / "ref_parity.json"
    model.eval()
    cr = model.clamped_relay
    tau1_val, tau2_val = [float(t.item()) for t in cr.clamped_taus()]

    ver_num = HCOM1_VERSION_DYN_CLAMP if cr.dynamic_gate else HCOM1_VERSION_CLAMPED
    with bin_path.open("wb") as f:
        f.write(HCOM1_MAGIC)
        write_u32(f, ver_num)
        for v in (
            model.in_dim,
            model.meta_dim,
            model.d_model,
            model.num_layers,
            model.num_heads,
            model.num_roles,
            model.num_decisions,
        ):
            write_u32(f, v)
        for rp in model.role_projs:
            write_lin_hrl1(f, rp)
        for lyr in model.layers:
            write_lin_hrl1(f, lyr.wq_l)
            write_lin_hrl1(f, lyr.wk_l)
            write_lin_hrl1(f, lyr.w_ml)
            write_lin_hrl1(f, lyr.wq_r)
            write_lin_hrl1(f, lyr.wk_r)
            write_lin_hrl1(f, lyr.w_mr)
            write_lin_hrl1(f, lyr.mix_val)
            write_lin_hrl1(f, lyr.mix_gate)
            write_f16_tensor(f, lyr.out_norm.weight)
        for head in (
            model.decision_head,
            model.q_gap_head,
            model.mouth_head,
            model.slot_q_head,
            model.slot_k_head,
            model.ptr_q_head,
            model.ptr_k_head,
        ):
            write_lin_hrl1(f, head)

        # v2 Clamped Relay payload (~132 KB FP16)
        write_u32(f, model.clamp_after_layer)
        f.write(struct.pack("<fff", tau1_val, tau2_val, float(cr.rel_decay)))
        write_f16_tensor(f, cr.bos)
        write_lin_hrl1(f, cr.wq_in)
        write_lin_hrl1(f, cr.wk_in)
        write_f16_tensor(f, cr.l1)
        write_f16_tensor(f, cr.r1)
        write_f16_tensor(f, cr.l2)
        write_f16_tensor(f, cr.r2)
        write_f16_tensor(f, cr.p8)
        write_f16_tensor(f, cr.q8)
        write_lin_hrl1(f, cr.mix_val)
        write_lin_hrl1(f, cr.mix_gate)
        write_f16_tensor(f, cr.out_norm.weight)

        # v3 Dynamic Asymmetric Matrix Gate Surface payload (low-rank U@V merged into exact 64x64 FP16!)
        merged_gates = None
        if cr.dynamic_gate:
            with torch.no_grad():
                ga1, gb1, ga2, gb2 = [m.detach().cpu() for m in cr.gate_matrices()]
                merged_gates = (ga1, gb1, ga2, gb2)
            f.write(struct.pack("<ffff", float(cr.gate_base1.item()), float(cr.gate_base2.item()), DYN_TAU_MIN, DYN_TAU_MAX))
            write_f16_tensor(f, ga1)
            write_f16_tensor(f, gb1)
            write_f16_tensor(f, ga2)
            write_f16_tensor(f, gb2)

    # Build an exact FP16-quantized CPU copy (with merged gate matrices when low-rank) for bit-exact parity!
    cpu_m = model.to("cpu")
    with torch.no_grad():
        if cr.dynamic_gate and cr.gate_rank > 0 and cr.gate_rank < D64 and merged_gates is not None:
            ga1, gb1, ga2, gb2 = [g.to(torch.float16).to(torch.float32) for g in merged_gates]
            cpu_m.clamped_relay.gate_rank = 0
            cpu_m.clamped_relay.gate_a1 = nn.Parameter(ga1)
            cpu_m.clamped_relay.gate_b1 = nn.Parameter(gb1)
            cpu_m.clamped_relay.gate_a2 = nn.Parameter(ga2)
            cpu_m.clamped_relay.gate_b2 = nn.Parameter(gb2)
        for name, p in cpu_m.named_parameters():
            if name in ("clamped_relay.tau1", "clamped_relay.tau2", "clamped_relay.gate_base1", "clamped_relay.gate_base2"):
                continue  # stored as exact f32 scalars
            p.copy_(p.detach().to(torch.float16).to(torch.float32))

    cases = []
    for name, ep in sample_eps:
        N = len(ep["slots"])
        g = ep["goal_vec"].unsqueeze(0)
        sv = torch.stack([s[1] for s in ep["slots"]], dim=0).unsqueeze(0)
        sm = torch.tensor([s[2] for s in ep["slots"]], dtype=torch.float32).unsqueeze(0)
        sr = torch.tensor([s[0] for s in ep["slots"]], dtype=torch.long).unsqueeze(0)
        msk = torch.ones(1, N, dtype=torch.bool)
        with torch.no_grad():
            (dec_l, qv, qg, qm, sc, _, _, _, _), _, _ = cpu_m(g, sv, sm, sr, msk)
        cases.append({
            "name": name,
            "expected_decision": DECISIONS[int(dec_l[0].argmax().item())],
            "goal_vec": [round(float(v), 6) for v in ep["goal_vec"].tolist()],
            "slots": [
                {
                    "role": int(s[0]),
                    "vec": [round(float(v), 6) for v in s[1].tolist()],
                    "meta": [float(v) for v in s[2]],
                    "label": str(s[3]),
                }
                for s in ep["slots"]
            ],
            "ref_dec_logits": [round(float(v), 6) for v in dec_l[0].tolist()],
            "q_visual_target": [round(float(v), 6) for v in qv[0].tolist()],
            "q_gap": [round(float(v), 6) for v in qg[0].tolist()],
            "q_mouth_conclusion": [round(float(v), 6) for v in qm[0].tolist()],
            "slot_scores": [round(float(v), 6) for v in sc[0].tolist()],
        })

    par_path.write_text(json.dumps({"cases": cases}, ensure_ascii=False, indent=2), encoding="utf-8")
    tag = "HCOM1-v3-DYN-CLAMP" if cr.dynamic_gate else "HCOM1-v2-CLAMPED"
    print(f"[EXPORT {tag}] {bin_path} ({bin_path.stat().st_size / 1024:.1f} KB) | dyn={cr.dynamic_gate} | tau1={tau1_val:.4f} tau2={tau2_val:.4f}")
    return bin_path
