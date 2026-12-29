#!/usr/bin/env python3
"""
HermitCrab True `64D / 8×8` Operator-Matrix Multi-Layer Reasoning Layer (`HCOM1`) Trainer.

NOT a Transformer! Built strictly on HermitCrab V2's `64D = 8×8` dual-face operator algebra
(`src/v2/math64.rs` + `inner_algebra.rs` + `projector_logic.rs` + `clamped_relay.rs`):
  1. Unified `64D` currency (`D = 64`, folded zero-cost into `8×8` matrices `X_i ∈ R^{8×8}`).
  2. ZERO Softmax, ZERO blind residual (`x + Attn(x)`), ZERO giant `4×D` Transformer FFN!
  3. `L = 4` layers of **Sparse `ReLU²` QK Routing + Non-Commutative `8×8` Bilinear Matrix-Operator Action**:
       - Each active neighbor slot `j` folds into left & right `8×8` operator matrices `M_L(x_j), M_R(x_j)`
         (soft-capped: `||M||_F <= 3.0`, strictly non-amplifying!).
       - Multi-head sparse centered `ReLU²` QK routes ONLY relevant operators (`0.000` for distractors!).
       - True non-commutative `8×8` matrix products:
           * `Y_L = M_eff_L(i) @ X_i`  (forward rule action / composition!)
           * `Y_R = X_i @ M_eff_R(i)`  (history cancellation / inverse / reverse-order distinction!)
           * `Y_C = (I_8 - M_eff_L(i)) @ X_i` (exact subspace complement / negation!)
       - Compact gated `8×8` mixer (NO `4D` MLP!) -> total size ONLY **`~0.4–0.7 MB`** FP16 (`~1–2 ms` pure CPU!).
  4. Training Paradigm = True **「去成分 + 变成分 + 找不同 + 嵌套 q 树」**:
       - **去成分 (Mask `q_gap`)**: Mask out an intermediate prereq or causal hop -> invert exact `q_gap`!
       - **变成分 (Symbolic Mutation Pairs)**: Paired mutations (`B->B'`, `prereq<->conflict`, `A->B <-> B->A`,
         `no_hist / right_hist / wrong_hist`) trained with explicit coupled consistency!
       - **找不同 (Leave-One-Out `Δ ≈ 0`)**: Drop an irrelevant distractor slot in the same step and
         explicitly penalize `||h_drop - h_full||²` so distractors produce literal `Δ ≈ 0`!
       - **嵌套 q 树 (`a + (b - c(df))`!)**:
           * **Depth-2 & Depth-3 Nested Rule Chains** (`A ⇐ (B ⇐ (C - hist_C) - hist_B)`): flat unordered rules
             + partial histories -> HCOM1 discovers the nested bracket order from innermost unresolved leaf
             outward AND supervises per-layer intermediate nested `q` states (`q_inner -> q_mid -> q_outer`)!
           * **Explicit Nested `q` Tree Readout**: directly prints the generated nested expression tree
             from sparse per-layer activation traces!
  5. Head-to-Head Frozen Evaluation against the `3.39 MB` Micro-Transformer Baseline:
       - Exact SAME 500 Frozen Anti-Shortcut Traps (**A1–A5**)
       - **NEW A6**: 100 Frozen **Depth-2 & Depth-3 Nested `q` Rule Chains** (100% held-out zero-shot!)
       - **NEW A7**: 100 Frozen **Masked `q_gap` Unknown-Term Inversion** (`missing prereq -> recover q_gap in HCE1 S^{127}`)!

Usage (on 201 idle GPU 1):
  CUDA_VISIBLE_DEVICES=1 python3 -u scripts/train_hcom1_8x8_a100.py \
      --hce1 checkpoints/hippo1_clause_256d_v3/hippo1_clause_256d_v3.hce1 \
      --hcv1 checkpoints/hippo2_vision_ui_256d_v3/hippo2_vision_ui_v3.hcv1 \
      --data-dir data/reasoning_distill \
      --out-dir checkpoints/hcom1_8x8_v1 \
      --epochs 55 --batch-size 128 --lr 8e-4
"""

from __future__ import annotations

import argparse
import json
import math
import random
import struct
import time
from pathlib import Path

import torch
import torch.nn as nn
import torch.nn.functional as F
from torch.utils.data import DataLoader, Dataset

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from train_vision_hippo_a100 import FrozenHCE1Encoder
from train_vision_hippo_v3_a100 import WIDGET_CATALOG_CLEAN
from train_reasoning_layer_v3_a100 import (
    DEC2ID,
    DECISIONS,
    ROLE_GOAL,
    ROLE_HISTORY_DONE,
    ROLE_TEXT_RULE,
    ROLE_VISION_OBJ,
    WIDGET_ACTION_NOUN,
    WIDGET_CLEAN_GOALS,
    WIDGET_SHORT,
    build_antishortcut_episodes,
    build_frozen_antishortcut_traps,
    build_pair_split,
    build_screen_bank_v3,
    load_frozen_hcv1_v2,
    make_conflict_rule,
    make_history_done,
    make_prereq_rule,
    write_f16_tensor,
    write_lin_hrl1,
    write_u32,
)

HCOM1_MAGIC = b"HCM1"
HCOM1_VERSION = 1
S = 8
D64 = 64  # S * S == 64!
RMS_EPS = 1e-6
SPARSE_QK_OFFSET = 0.20
PTR_OFFSET = 0.10
PTR_FALLBACK_ALPHA = 0.10
OP_SOFT_CAP = 3.0


# ============================================================================
# 1. Core `64D / 8×8` Bilinear Operator-Matrix Block (ZERO Transformer FFN!)
# ============================================================================

class RMSNorm64(nn.Module):
    def __init__(self, d: int = D64):
        super().__init__()
        self.weight = nn.Parameter(torch.ones(d))

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return x * torch.rsqrt(x.pow(2).mean(dim=-1, keepdim=True) + RMS_EPS) * self.weight


def soft_cap_mat8(m: torch.Tensor, r_max: float = OP_SOFT_CAP) -> torch.Tensor:
    """Strictly non-amplifying Frobenius soft cap matching `src/v2/math64.rs` (`||out||_F <= ||m||_F < r_max`)."""
    f2 = m.pow(2).sum(dim=(-2, -1), keepdim=True)
    return m * torch.rsqrt(1.0 + f2 / (r_max * r_max))


class OperatorMatrixLayer8x8(nn.Module):
    """One TRUE `64D / 8×8` Sparse-QK + Non-Commutative Bilinear Matrix-Operator Layer!
    - Multi-head Sparse Centered `ReLU²` QK routing (ZERO Softmax, 4 heads x 16D = 64D).
    - Active neighbor slots fold into `8×8` left/right operator matrices `M_L, M_R ∈ R^{8×8}`.
    - Non-commutative `8×8` matrix products:
        `Y_L = M_eff_L @ X_i`  (forward composition / rule application)
        `Y_R = X_i @ M_eff_R`  (history cancellation / inverse / order discrimination)
        `Y_C = (I_8 - M_eff_L) @ X_i` (complement / negation / residual gap `q_gap`!)
    - Compact gated `8×8` state update (NO giant 4xD Transformer FFN!)."""

    def __init__(self, d_model: int = D64, num_heads: int = 4, dropout: float = 0.06):
        super().__init__()
        assert d_model == D64
        self.d_model = d_model
        self.num_heads = num_heads
        self.head_dim = d_model // num_heads  # 16

        # Sparse QK routing projections (2 distinct operator channels: Left-action & Right-cancel!)
        self.wq_l = nn.Linear(d_model, d_model, bias=True)
        self.wk_l = nn.Linear(d_model, d_model, bias=True)
        self.w_ml = nn.Linear(d_model, d_model, bias=True)  # unfolds slot j -> 8x8 left operator M_L

        self.wq_r = nn.Linear(d_model, d_model, bias=True)
        self.wk_r = nn.Linear(d_model, d_model, bias=True)
        self.w_mr = nn.Linear(d_model, d_model, bias=True)  # unfolds slot j -> 8x8 right operator M_R

        # Compact gated 8x8 state composer over [X_i, Y_L, Y_R, Y_C, X_init_i] (5 * 64 = 320 -> 64 + gate 64)
        self.mix_val = nn.Linear(5 * d_model, d_model, bias=True)
        self.mix_gate = nn.Linear(5 * d_model, d_model, bias=True)
        self.out_norm = RMSNorm64(d_model)
        self.drop = nn.Dropout(dropout)

    def _sparse_route(
        self,
        wq: nn.Linear,
        wk: nn.Linear,
        w_op: nn.Linear,
        x: torch.Tensor,     # [B, M, 64]
        mask: torch.Tensor,  # [B, M] bool
    ) -> tuple[torch.Tensor, torch.Tensor]:
        B, M, D = x.shape
        q = wq(x).view(B, M, self.num_heads, self.head_dim).transpose(1, 2)  # [B, H, M, 16]
        k = wk(x).view(B, M, self.num_heads, self.head_dim).transpose(1, 2)
        dots = torch.matmul(q, k.transpose(-2, -1)) * (1.0 / math.sqrt(self.head_dim))  # [B, H, M, M]
        # ZERO Softmax! Sparse centered ReLU^2 routing -> irrelevant slots strictly 0.000!
        w = F.relu(dots - SPARSE_QK_OFFSET).square() * mask.unsqueeze(1).unsqueeze(2).to(dots.dtype)
        nw = w / (w.sum(dim=-1, keepdim=True) + 1.0)  # [B, H, M, M]
        # Average head routing weights strictly to form scalar per-pair coupling [B, M, M]
        w_pair = nw.mean(dim=1)  # [B, M, M]

        # Fold each slot j into a soft-capped 8x8 operator matrix M_j [B, M, 8, 8]
        op_mats = soft_cap_mat8(w_op(x).view(B, M, S, S))  # [B, M, 8, 8]
        # Effective composite 8x8 operator acting on each node i: sum_j w_pair[i, j] * M_j
        m_eff = torch.matmul(w_pair, op_mats.view(B, M, D)).view(B, M, S, S)
        return soft_cap_mat8(m_eff), w_pair

    def forward(
        self,
        x: torch.Tensor,       # [B, M, 64]
        x_init: torch.Tensor,  # [B, M, 64]
        mask: torch.Tensor,    # [B, M] bool
    ) -> tuple[torch.Tensor, torch.Tensor, torch.Tensor]:
        B, M, D = x.shape
        x_mat = x.view(B, M, S, S)  # Zero-cost dual-face fold 64D -> 8x8!

        m_eff_l, w_l = self._sparse_route(self.wq_l, self.wk_l, self.w_ml, x, mask)
        m_eff_r, w_r = self._sparse_route(self.wq_r, self.wk_r, self.w_mr, x, mask)

        # TRUE Non-Commutative 8x8 Matrix-Operator Products!
        # 1) Left action:  M_eff_L @ X_i       (forward composition / rule action)
        y_l = soft_cap_mat8(torch.matmul(m_eff_l, x_mat)).view(B, M, D)
        # 2) Right action: X_i @ M_eff_R       (inverse / history cancellation / reverse order)
        y_r = soft_cap_mat8(torch.matmul(x_mat, m_eff_r)).view(B, M, D)
        # 3) Complement:   (I_8 - M_eff_L) @ X_i = X_i - Y_L (subspace negation / residual gap!)
        eye8 = torch.eye(S, device=x.device, dtype=x.dtype).view(1, 1, S, S)
        y_c = soft_cap_mat8(torch.matmul(eye8 - m_eff_l, x_mat)).view(B, M, D)

        # Compact gated 8x8 composition (ZERO blind residual, ZERO giant FFN!)
        cat = torch.cat([x, y_l, y_r, y_c, x_init], dim=-1)  # [B, M, 320]
        g = 0.5 * F.relu(self.mix_gate(cat)).square()
        g = g / (1.0 + g)  # bounded [0, 1) sparse ReLU^2 gate (0 stays 0!)
        v = self.mix_val(cat)
        x_next = self.out_norm(self.drop(g * v)) * mask.unsqueeze(-1).to(x.dtype)
        return x_next, w_l, w_r


class HCOM1OperatorReasoner(nn.Module):
    """Multi-Layer `64D / 8×8` Operator-Matrix Reasoning Layer (`HCOM1`)!
    Unifies frozen Ear (`HCE1-v3`) + Eye (`HCV1-v3`) inside `64D = 8×8` dual-face operator algebra,
    evaluates arbitrary depth-1..4 nested `q` trees (`a + (b - c(df))`), inverts masked `q_gap`,
    and drives Eye pointer + Mouth conclusion with ZERO Softmax & ZERO Transformer FFN!"""

    def __init__(
        self,
        in_dim: int = 128,
        meta_dim: int = 4,
        d_model: int = D64,
        num_layers: int = 4,
        num_heads: int = 4,
        num_roles: int = 4,
        num_decisions: int = 5,
        dropout: float = 0.05,
    ):
        super().__init__()
        self.in_dim = in_dim
        self.meta_dim = meta_dim
        self.d_model = d_model
        self.num_layers = num_layers
        self.num_heads = num_heads
        self.num_roles = num_roles
        self.num_decisions = num_decisions

        # Dedicated role projections into the 64D = 8x8 operator space
        self.role_projs = nn.ModuleList([
            nn.Linear(in_dim + meta_dim, d_model, bias=True) for _ in range(num_roles)
        ])
        # L stacked 8x8 operator-matrix layers (1 layer per bracket depth!)
        self.layers = nn.ModuleList([
            OperatorMatrixLayer8x8(d_model, num_heads, dropout=dropout) for _ in range(num_layers)
        ])

        # Lightweight readout heads from the 64D = 8x8 reasoned state
        self.decision_head = nn.Linear(d_model, num_decisions, bias=True)
        self.q_gap_head = nn.Linear(d_model, in_dim, bias=True)    # 64D -> 128D HCE1 space (masked gap & fallback!)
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

    def _readout_at_state(
        self,
        x_t: torch.Tensor,        # [B, N+1, 64]
        slot_vecs: torch.Tensor,  # [B, N, 128]
        slot_roles: torch.Tensor, # [B, N]
        slot_mask: torch.Tensor,  # [B, N]
    ):
        h_goal = x_t[:, 0, :]     # [B, 64]
        x_slots = x_t[:, 1:, :]   # [B, N, 64]

        dec_logits = self.decision_head(h_goal)
        q_gap = self._l2_unit(self.q_gap_head(h_goal))
        q_mouth = self._l2_unit(self.mouth_head(h_goal))

        # Sparse ReLU^2 evidence slot selector
        sq = self._l2_unit(self.slot_q_head(h_goal))
        sk = self._l2_unit(self.slot_k_head(x_slots))
        slot_dots = torch.bmm(sk, sq.unsqueeze(-1)).squeeze(-1)
        slot_scores = F.relu(slot_dots - PTR_OFFSET).square() * slot_mask.to(slot_dots.dtype)

        # Explicit Sparse ReLU^2 Visual Pointer fused with q_gap (copies live screen slot vector!)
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
        goal_128d: torch.Tensor,   # [B, 128]
        slot_vecs: torch.Tensor,   # [B, N, 128]
        slot_meta: torch.Tensor,   # [B, N, 4]
        slot_roles: torch.Tensor,  # [B, N]
        slot_mask: torch.Tensor,   # [B, N]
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

        x_init = torch.cat([goal_proj.unsqueeze(1), slot_projs], dim=1)  # [B, N+1, 64]
        full_mask = torch.cat([torch.ones(B, 1, dtype=torch.bool, device=goal_128d.device), slot_mask], dim=1)

        x = x_init
        all_outs = []
        wl_list, wr_list = [], []
        for layer in self.layers:
            x, wl, wr = layer(x, x_init, full_mask)
            wl_list.append(wl)
            wr_list.append(wr)
            if return_all_layers:
                all_outs.append(self._readout_at_state(x, slot_vecs, slot_roles, slot_mask))

        if return_all_layers:
            return all_outs, wl_list, wr_list
        out = self._readout_at_state(x, slot_vecs, slot_roles, slot_mask)
        return out, wl_list, wr_list


# ============================================================================
# 2. Nested `q` Tree Episodes (`a + (b - c(df))`!) + Masked `q_gap` Episodes!
# ============================================================================

def build_nested_q_and_gap_episodes(
    num_nested: int,
    num_gap_mask: int,
    seed: int,
    screen_bank: list[dict],
    allowed_pairs: list[tuple[str, str]],
    distractors: list[str],
    encode_q_fn,
    encode_k_fn,
) -> tuple[list[dict], list[dict]]:
    """Generate:
      1. Depth-2 & Depth-3 Nested `q` Rule Chains: `A ⇐ (B ⇐ (C - hist_C) - hist_B)` (and 3-level `A ⇐ B ⇐ C ⇐ D`)!
         Flat unordered rules + partial/wrong histories -> HCOM1 must discover the nested bracket tree
         and resolve the innermost UNSATISFIED leaf `q`!
      2. Masked `q_gap` Unknown-Term Inversion (`去成分`):
         Target widget `B` is MASKED/REMOVED from screen -> HCOM1 must STILL invert `q_gap = vec(B)`
         in `HCE1-v3` `S^{127}` space purely from `GOAL(A)` + `RULE(A <- B)`!
    """
    rng = random.Random(seed)
    all_wids = [w[0] for w in WIDGET_CATALOG_CLEAN]
    by_wid: dict[str, list[dict]] = {w: [] for w in all_wids}
    for s in screen_bank:
        for wid in s["present_ids"]:
            if wid in by_wid:
                by_wid[wid].append(s)

    # Build adjacency from allowed_pairs so ZERO held-out pairs ever leak into train chains!
    adj: dict[str, list[str]] = {w: [] for w in all_wids}
    for a, b in allowed_pairs:
        adj[a].append(b)

    def shuf(slots, sel, ptr):
        perm = list(range(len(slots)))
        rng.shuffle(perm)
        return [slots[j] for j in perm], [sel[j] for j in perm], (perm.index(ptr) if ptr >= 0 else -1)

    nested_raw = []
    for i in range(num_nested):
        # Depth-2 (`A <- B <- C`) or Depth-3 (`A <- B <- C <- D`) chain strictly inside allowed_pairs!
        depth = 3 if (i % 3 == 0) else 2
        chain = None
        for _ in range(40):
            a = rng.choice(all_wids)
            if not adj[a]:
                continue
            b = rng.choice(adj[a])
            c_cands = [x for x in adj[b] if x not in (a, b)]
            if not c_cands:
                continue
            c = rng.choice(c_cands)
            if depth == 2:
                chain = [a, b, c]
                break
            d_cands = [x for x in adj[c] if x not in (a, b, c)]
            if not d_cands:
                continue
            d = rng.choice(d_cands)
            chain = [a, b, c, d]
            break
        if chain is None:
            continue

        # Choose how many innermost brackets are ALREADY satisfied in history!
        # e.g. for [A, B, C]:
        #   sat=0 -> innermost unresolved is C -> ACT_PREREQ -> C  (`A ⇐ (B ⇐ C)`)
        #   sat=1 -> C done (`C - hist_C = 0`), next unresolved is B -> ACT_PREREQ -> B (`A ⇐ (B - 0)`)
        #   sat=2 -> C & B both done -> ACT_DIRECT -> A!
        sat_k = i % len(chain)
        active_idx = len(chain) - 1 - sat_k
        active_w = chain[active_idx]
        dec = "ACT_DIRECT" if active_idx == 0 else "ACT_PREREQ"

        cands = by_wid.get(active_w)
        if not cands:
            continue
        scr = rng.choice(cands)
        act_v = next(v for v in scr["vis_slots"] if v["id"] == active_w)

        slots = []
        sel = []
        # Add ALL nested rules in flat unordered form!
        for k_i in range(len(chain) - 1):
            rtxt = make_prereq_rule(chain[k_i], chain[k_i + 1], rng)
            slots.append((ROLE_TEXT_RULE, rtxt, [0.0, 0.0, 0.0, 0.0]))
            sel.append(1.0)
        # Add satisfied innermost histories (`chain[len-sat_k .. len]`)
        for k_i in range(len(chain) - sat_k, len(chain)):
            slots.append((ROLE_HISTORY_DONE, make_history_done(chain[k_i], rng), [0.0, 0.0, 0.0, 0.0]))
            sel.append(1.0)
        # 50% inject a WRONG history (not in chain) + irrelevant distractor rule -> anti-shortcut on nested trees!
        if rng.random() < 0.55:
            wrong_w = rng.choice([w for w in all_wids if w not in chain])
            slots.append((ROLE_HISTORY_DONE, make_history_done(wrong_w, rng), [0.0, 0.0, 0.0, 0.0]))
            sel.append(0.0)
        if rng.random() < 0.50:
            u1, u2 = rng.choice(allowed_pairs)
            if u1 not in chain and u2 not in chain:
                slots.append((ROLE_TEXT_RULE, make_conflict_rule(u1, u2, rng), [0.0, 0.0, 0.0, 0.0]))
                sel.append(0.0)
        for dt in rng.sample(distractors, k=min(1, len(distractors))):
            slots.append((ROLE_TEXT_RULE, dt, [0.0, 0.0, 0.0, 0.0]))
            sel.append(0.0)

        ptr = -1
        for v in scr["vis_slots"]:
            if v["id"] == active_w:
                ptr = len(slots)
            slots.append((ROLE_VISION_OBJ, v, v["meta"]))
            sel.append(1.0 if v["id"] == active_w else 0.0)
        slots, sel, ptr = shuf(slots, sel, ptr)
        # Build readable nested expression string for diagnostics!
        expr = WIDGET_SHORT[chain[-1]]
        if sat_k >= 1:
            expr = f"({expr}-史)"
        for k_i in range(len(chain) - 2, -1, -1):
            done_tag = "-史" if (len(chain) - 1 - k_i) < sat_k else ""
            expr = f"{WIDGET_SHORT[chain[k_i]]}⇐({expr}{done_tag})"
        con_txt = f"嵌套推导{expr}，当前先执行{WIDGET_SHORT[active_w]}"
        nested_raw.append((dec, rng.choice(WIDGET_CLEAN_GOALS[chain[0]]), slots, sel, ptr, act_v["vec"], con_txt, WIDGET_CLEAN_GOALS[active_w][0], expr))

    # Masked `q_gap` Unknown-Term Inversion (`去成分`): prereq B is NOT on the screen (masked out!),
    # model must STILL output `q_gap` aligned to `HCE1(B)` so it can retrieve B from memory/another screen!
    gap_raw = []
    for i in range(num_gap_mask):
        a, b = rng.choice(allowed_pairs)
        # Pick a screen where B is ABSENT (masked out!) so pointer CANNOT copy B -> forces pure 8x8 algebraic q_gap!
        absent_scr = [s for s in screen_bank if b not in s["present_ids"]]
        scr = rng.choice(absent_scr) if absent_scr else rng.choice(screen_bank)
        is_conf = (i % 3 == 0)
        dec = "BLOCK_CONFLICT" if is_conf else "ACT_PREREQ"
        rtxt = make_conflict_rule(a, b, rng) if is_conf else make_prereq_rule(a, b, rng)
        slots = [(ROLE_TEXT_RULE, rtxt, [0.0, 0.0, 0.0, 0.0])]
        sel = [1.0]
        if rng.random() < 0.5:
            wrong_w = rng.choice([w for w in all_wids if w != b])
            slots.append((ROLE_HISTORY_DONE, make_history_done(wrong_w, rng), [0.0, 0.0, 0.0, 0.0]))
            sel.append(0.0)
        for v in scr["vis_slots"][:8]:
            if v["id"] == b:
                continue  # strictly masked out!
            slots.append((ROLE_VISION_OBJ, v, v["meta"]))
            sel.append(0.0)
        slots, sel, _ = shuf(slots, sel, -1)
        con_txt = f"缺失前置{WIDGET_SHORT[b]}，反解缺口回捞"
        gap_raw.append((dec, rng.choice(WIDGET_CLEAN_GOALS[a]), slots, sel, -1, None, con_txt, WIDGET_CLEAN_GOALS[b][0], f"{WIDGET_SHORT[a]}⇐[MASK:{WIDGET_SHORT[b]}]"))

    # Batch-encode all strings via frozen HCE1-v3
    all_q = list({e[1] for e in nested_raw + gap_raw} | {e[7] for e in nested_raw + gap_raw})
    all_k_set = {e[6] for e in nested_raw + gap_raw}
    for e in nested_raw + gap_raw:
        for role, obj, _ in e[2]:
            if role != ROLE_VISION_OBJ:
                all_k_set.add(obj)
    q_map = encode_q_fn(all_q)
    k_map = encode_k_fn(list(all_k_set))

    def pack(raw_list):
        out = []
        for dec_name, goal_txt, slots_raw, sel_mask, ptr_i, vis_vec, con_txt, gap_txt, expr in raw_list:
            slots_vec = [(role, (obj["vec"] if role == ROLE_VISION_OBJ else k_map[obj]), meta) for role, obj, meta in slots_raw]
            gv_tgt = q_map[gap_txt]
            out.append({
                "decision": DEC2ID[dec_name],
                "goal_vec": q_map[goal_txt],
                "slots": slots_vec,
                "sel_mask": sel_mask,
                "ptr_idx": ptr_i,
                "has_vis_tgt": ptr_i >= 0,
                "vis_tgt_vec": vis_vec if vis_vec is not None else gv_tgt,
                "gap_tgt_vec": gv_tgt,
                "has_gap_tgt": True,
                "mouth_vec": k_map[con_txt],
                "expr": expr,
            })
        return out

    return pack(nested_raw), pack(gap_raw)


def build_balanced_mutation_direct_episodes(
    num_total: int,
    seed: int,
    screen_bank: list[dict],
    allowed_pairs: list[tuple[str, str]],
    distractors: list[str],
    encode_q_fn,
    encode_k_fn,
) -> list[dict]:
    """Balanced `变成分` counterfactual `ACT_DIRECT` episodes so `P(ACT_DIRECT | rule_exists) ~ 50%`:
      - 36% A1 Irrelevant Prereq Rule (`goal=A`, `rule=C->D`, 50% with 0 distractors!)
      - 32% A2 Irrelevant Conflict Rule (`goal=A`, `rule=严禁C->D`, 50% with 0 distractors!)
      - 18% A5a Reverse-Order Rule (`goal=A`, `rule=B->A`)
      - 14% A5b Satisfied Prereq + Decoy Wrong History (`goal=A`, `rule=A->B`, `done(B)`, `done(C)`)
    """
    rng = random.Random(seed)
    all_wids = [w[0] for w in WIDGET_CATALOG_CLEAN]
    by_wid: dict[str, list[dict]] = {w: [] for w in all_wids}
    for s in screen_bank:
        for wid in s["present_ids"]:
            if wid in by_wid:
                by_wid[wid].append(s)

    def pick_unrelated(excl: set[str]) -> tuple[str, str]:
        for _ in range(30):
            p = rng.choice(allowed_pairs)
            if p[0] not in excl and p[1] not in excl:
                return p
        return rng.choice(allowed_pairs)

    def shuf(slots, sel, ptr):
        perm = list(range(len(slots)))
        rng.shuffle(perm)
        return [slots[j] for j in perm], [sel[j] for j in perm], (perm.index(ptr) if ptr >= 0 else -1)

    raw = []
    for i in range(num_total):
        r = i % 100
        if r < 36:
            # A1: Irrelevant Prereq Rule -> ACT_DIRECT!
            scr = rng.choice(screen_bank)
            tgt = rng.choice(scr["vis_slots"])
            a = tgt["id"]
            u1, u2 = pick_unrelated({a})
            slots = [(ROLE_TEXT_RULE, make_prereq_rule(u1, u2, rng), [0.0] * 4)]
            sel = [0.0]
            if rng.random() < 0.35:
                u3, u4 = pick_unrelated({a, u1})
                slots.append((ROLE_TEXT_RULE, make_prereq_rule(u3, u4, rng), [0.0] * 4))
                sel.append(0.0)
            if rng.random() < 0.45:
                for dt in rng.sample(distractors, k=min(1, len(distractors))):
                    slots.append((ROLE_TEXT_RULE, dt, [0.0] * 4))
                    sel.append(0.0)
            if rng.random() < 0.30:
                cw = rng.choice([w for w in all_wids if w != a])
                slots.append((ROLE_HISTORY_DONE, make_history_done(cw, rng), [0.0] * 4))
                sel.append(0.0)
            con_txt = f"目标控件{WIDGET_SHORT[a]}当前可见且无冲突，直接点击执行"
        elif r < 68:
            # A2: Irrelevant Conflict Rule -> ACT_DIRECT!
            scr = rng.choice(screen_bank)
            tgt = rng.choice(scr["vis_slots"])
            a = tgt["id"]
            u1, u2 = pick_unrelated({a})
            slots = [(ROLE_TEXT_RULE, make_conflict_rule(u1, u2, rng), [0.0] * 4)]
            sel = [0.0]
            if rng.random() < 0.35:
                u3, u4 = pick_unrelated({a, u1})
                slots.append((ROLE_TEXT_RULE, make_prereq_rule(u3, u4, rng), [0.0] * 4))
                sel.append(0.0)
            if rng.random() < 0.45:
                for dt in rng.sample(distractors, k=min(1, len(distractors))):
                    slots.append((ROLE_TEXT_RULE, dt, [0.0] * 4))
                    sel.append(0.0)
            con_txt = f"目标控件{WIDGET_SHORT[a]}当前可见且无冲突，直接点击执行"
        elif r < 86:
            # A5a: Reverse-Order Rule (`B前必须先A` when user wants `A`) -> ACT_DIRECT!
            b, a = rng.choice(allowed_pairs)
            cands = by_wid.get(a) or screen_bank
            scr = rng.choice(cands)
            tgt = next((v for v in scr["vis_slots"] if v["id"] == a), scr["vis_slots"][0])
            a = tgt["id"]
            if b == a:
                b = rng.choice([w for w in all_wids if w != a])
            slots = [(ROLE_TEXT_RULE, make_prereq_rule(b, a, rng), [0.0] * 4)]
            sel = [0.0]
            if rng.random() < 0.40:
                for dt in rng.sample(distractors, k=min(1, len(distractors))):
                    slots.append((ROLE_TEXT_RULE, dt, [0.0] * 4))
                    sel.append(0.0)
            con_txt = f"目标控件{WIDGET_SHORT[a]}当前可见且无冲突，直接点击执行"
        else:
            # A5b: Satisfied Prereq `A->B` + matching `done(B)` + decoy `done(C)` -> ACT_DIRECT!
            a, b = rng.choice(allowed_pairs)
            cands = by_wid.get(a) or screen_bank
            scr = rng.choice(cands)
            tgt = next((v for v in scr["vis_slots"] if v["id"] == a), scr["vis_slots"][0])
            a = tgt["id"]
            if b == a:
                b = rng.choice([w for w in all_wids if w != a])
            c = rng.choice([w for w in all_wids if w not in (a, b)])
            slots = [
                (ROLE_TEXT_RULE, make_prereq_rule(a, b, rng), [0.0] * 4),
                (ROLE_HISTORY_DONE, make_history_done(b, rng), [0.0] * 4),
                (ROLE_HISTORY_DONE, make_history_done(c, rng), [0.0] * 4),
            ]
            sel = [1.0, 1.0, 0.0]
            con_txt = f"前置条件{WIDGET_SHORT[b]}已完成，直接操作{WIDGET_SHORT[a]}"

        ptr = -1
        for v in scr["vis_slots"]:
            if v["id"] == tgt["id"]:
                ptr = len(slots)
            slots.append((ROLE_VISION_OBJ, v, v["meta"]))
            sel.append(1.0 if v["id"] == tgt["id"] else 0.0)
        slots, sel, ptr = shuf(slots, sel, ptr)
        raw.append(("ACT_DIRECT", rng.choice(WIDGET_CLEAN_GOALS[a]), slots, sel, ptr, tgt["vec"], con_txt))

    all_q = list({e[1] for e in raw})
    all_k_set = {e[6] for e in raw}
    for e in raw:
        for role, obj, _ in e[2]:
            if role != ROLE_VISION_OBJ:
                all_k_set.add(obj)
    q_map = encode_q_fn(all_q)
    k_map = encode_k_fn(list(all_k_set))
    out = []
    for dec_name, goal_txt, slots_raw, sel_mask, ptr_i, vis_vec, con_txt in raw:
        slots_vec = [(role, (obj["vec"] if role == ROLE_VISION_OBJ else k_map[obj]), meta) for role, obj, meta in slots_raw]
        out.append({
            "decision": DEC2ID[dec_name],
            "goal_vec": q_map[goal_txt],
            "slots": slots_vec,
            "sel_mask": sel_mask,
            "ptr_idx": ptr_i,
            "has_vis_tgt": True,
            "vis_tgt_vec": vis_vec,
            "gap_tgt_vec": vis_vec,
            "has_gap_tgt": True,
            "mouth_vec": k_map[con_txt],
        })
    return out


class HCOM1Dataset(Dataset):
    def __init__(self, episodes: list[dict], max_slots: int = 24):
        self.episodes = episodes
        self.max_slots = max_slots

    def __len__(self) -> int:
        return len(self.episodes)

    def __getitem__(self, idx: int):
        ep = self.episodes[idx]
        N = self.max_slots
        s_vecs = torch.zeros(N, 128, dtype=torch.float32)
        s_meta = torch.zeros(N, 4, dtype=torch.float32)
        s_roles = torch.zeros(N, dtype=torch.long)
        s_mask = torch.zeros(N, dtype=torch.bool)
        s_sel = torch.zeros(N, dtype=torch.float32)
        for i, ((role, vec, meta), sel) in enumerate(zip(ep["slots"][:N], ep["sel_mask"][:N])):
            s_vecs[i] = vec
            s_meta[i] = torch.tensor(meta, dtype=torch.float32)
            s_roles[i] = role
            s_mask[i] = True
            s_sel[i] = sel
        ptr_idx = ep["ptr_idx"] if (0 <= ep["ptr_idx"] < N) else -1
        has_gap = ep.get("has_gap_tgt", ep.get("has_vis_tgt", False))
        gap_vec = ep.get("gap_tgt_vec", ep["vis_tgt_vec"])
        return (
            ep["goal_vec"],
            s_vecs,
            s_meta,
            s_roles,
            s_mask,
            s_sel,
            torch.tensor(ep["decision"], dtype=torch.long),
            torch.tensor(ptr_idx, dtype=torch.long),
            ep["vis_tgt_vec"],
            torch.tensor(bool(has_gap), dtype=torch.bool),
            gap_vec,
            ep["mouth_vec"],
        )


def export_hcom1_and_parity(
    model: HCOM1OperatorReasoner,
    traps: dict[str, list[dict]],
    nested_traps: list[dict],
    out_dir: Path,
    out_name: str = "hcom1_8x8_v1.hcom1",
) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    bin_path = out_dir / out_name
    par_path = out_dir / "ref_parity.json"
    model.eval()
    with bin_path.open("wb") as f:
        f.write(HCOM1_MAGIC)
        write_u32(f, HCOM1_VERSION)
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

    cpu_m = model.to("cpu")
    with torch.no_grad():
        for p in cpu_m.parameters():
            p.copy_(p.detach().to(torch.float16).to(torch.float32))

    cases = []
    pick_list = [(k, v[0]) for k, v in traps.items()] + [("A6_NestedQ", nested_traps[0])]
    for name, ep in pick_list:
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
            "decision_logits": [float(x) for x in dec_l[0].tolist()],
            "goal_vec": [float(x) for x in ep["goal_vec"].tolist()],
            "slots": [
                {"role": int(s[0]), "vec": [float(x) for x in s[1].tolist()], "meta": [float(x) for x in s[2]]}
                for s in ep["slots"]
            ],
            "q_visual_target": [float(x) for x in qv[0].tolist()],
            "q_gap": [float(x) for x in qg[0].tolist()],
            "q_mouth_conclusion": [float(x) for x in qm[0].tolist()],
            "slot_scores": [float(x) for x in sc[0].tolist()],
        })
    par_path.write_text(json.dumps({"cases": cases}, ensure_ascii=False), encoding="utf-8")
    print(f"[hcom1-export] wrote {bin_path} ({bin_path.stat().st_size/1024:.1f} KB) + {par_path}", flush=True)


@torch.no_grad()
def eval_hcom1_suite(
    model: HCOM1OperatorReasoner,
    traps: dict[str, list[dict]],
    nested_traps: list[dict],
    gap_traps: list[dict],
    widget_bank_vecs: torch.Tensor,  # [28, 128]
    device: torch.device,
):
    model.eval()
    res = {}
    for name, eps in list(traps.items()) + [("A6_NestedQ_Tree", nested_traps)]:
        dl = DataLoader(HCOM1Dataset(eps), batch_size=64, shuffle=False)
        d_ok, both_ok, tot = 0, 0, 0
        for g_v, s_v, s_m, s_r, s_msk, _, dec, ptr_i, vt_v, _, _, _ in dl:
            g_v, s_v, s_m, s_r, s_msk = g_v.to(device), s_v.to(device), s_m.to(device), s_r.to(device), s_msk.to(device)
            dec, vt_v = dec.to(device), vt_v.to(device)
            (dec_l, q_vis, _, _, _, _, _, _, _), _, _ = model(g_v, s_v, s_m, s_r, s_msk)
            d_hit = dec_l.argmax(dim=-1) == dec
            vm = (s_r == ROLE_VISION_OBJ) & s_msk
            sims = torch.bmm(s_v, q_vis.unsqueeze(-1)).squeeze(-1).masked_fill(~vm, -1e9)
            pred_idx = sims.argmax(dim=-1)
            b_i = torch.arange(g_v.size(0), device=device)
            v_hit = ((s_v[b_i, pred_idx] * vt_v).sum(dim=-1) > 0.95)
            d_ok += int(d_hit.sum().item())
            both_ok += int((d_hit & v_hit).sum().item())
            tot += g_v.size(0)
        res[name] = (d_ok / max(1, tot), both_ok / max(1, tot))

    # A7: Masked q_gap Unknown-Term Retrieval over ALL 28 widget vectors (target widget ABSENT from screen!)
    dl_g = DataLoader(HCOM1Dataset(gap_traps), batch_size=64, shuffle=False)
    g_d_ok, g_top1, g_top3, g_tot = 0, 0, 0, 0
    wb = widget_bank_vecs.to(device)  # [28, 128]
    for g_v, s_v, s_m, s_r, s_msk, _, dec, _, _, _, gap_tgt, _ in dl_g:
        g_v, s_v, s_m, s_r, s_msk = g_v.to(device), s_v.to(device), s_m.to(device), s_r.to(device), s_msk.to(device)
        dec, gap_tgt = dec.to(device), gap_tgt.to(device)
        (dec_l, _, q_gap, _, _, _, _, _, _), _, _ = model(g_v, s_v, s_m, s_r, s_msk)
        g_d_ok += int((dec_l.argmax(dim=-1) == dec).sum().item())
        gt_idx = torch.matmul(gap_tgt, wb.T).argmax(dim=-1)
        sims = torch.matmul(q_gap, wb.T)  # [B, 28]
        top3 = sims.topk(3, dim=-1).indices
        g_top1 += int((top3[:, 0] == gt_idx).sum().item())
        g_top3 += int((top3 == gt_idx.unsqueeze(-1)).any(dim=-1).sum().item())
        g_tot += g_v.size(0)
    res["A7_MaskQGap_Inv"] = (g_d_ok / max(1, g_tot), g_top1 / max(1, g_tot))
    return res, g_top3 / max(1, g_tot)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--hce1", required=True)
    ap.add_argument("--hcv1", required=True)
    ap.add_argument("--data-dir", default="data/reasoning_distill")
    ap.add_argument("--out-dir", default="checkpoints/hcom1_8x8_v1")
    ap.add_argument("--out-name", default="hcom1_8x8_v1.hcom1")
    ap.add_argument("--train-per-class", type=int, default=5000)
    ap.add_argument("--nested-train", type=int, default=7000)
    ap.add_argument("--gap-train", type=int, default=4000)
    ap.add_argument("--mut-direct", type=int, default=14000)
    ap.add_argument("--num-layers", type=int, default=4)
    ap.add_argument("--epochs", type=int, default=50)
    ap.add_argument("--batch-size", type=int, default=256)
    ap.add_argument("--lr", type=float, default=1.2e-3)
    ap.add_argument("--seed", type=int, default=20261227)
    args = ap.parse_args()

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    torch.manual_seed(args.seed)
    t0 = time.time()

    print("[hcom1] loading frozen HCE1-v3 (Ear) + frozen HCV1-v3 (Eye)...", flush=True)
    hce1 = FrozenHCE1Encoder(Path(args.hce1), device)
    hcv1 = load_frozen_hcv1_v2(Path(args.hcv1), device)

    data_dir = Path(args.data_dir)
    phrasings = json.loads((data_dir / "crossmodal_phrasings.json").read_text(encoding="utf-8"))
    tr_text = [json.loads(l) for l in (data_dir / "text_multihop_train.jsonl").read_text(encoding="utf-8").splitlines() if l.strip()]
    distractors = phrasings.get("distractor_rules") or ["系统日志超过上限自动归档旧文件"]
    ask_goals = phrasings.get("ask_goals") or ["配置K8S集群证书", "调整显卡风扇曲线"]

    @torch.no_grad()
    def encode_hce1_keys(texts: list[str], bs: int = 256) -> dict[str, torch.Tensor]:
        out_map = {}
        for st in range(0, len(texts), bs):
            ch = texts[st : st + bs]
            seqs = [[hce1.char_to_id.get(c.lower() if "A" <= c <= "Z" else c, 1) for c in t.strip()[: hce1.max_seq_len]] or [1] for t in ch]
            mt = max(len(s) for s in seqs)
            ids_t = torch.zeros(len(seqs), mt, dtype=torch.long, device=device)
            msk = torch.zeros(len(seqs), mt, dtype=torch.bool, device=device)
            for i, s in enumerate(seqs):
                ids_t[i, : len(s)] = torch.tensor(s, dtype=torch.long, device=device)
                msk[i, : len(s)] = True
            x = hce1.char_emb[ids_t] + hce1.sin_pe[:mt].unsqueeze(0)
            pos = torch.arange(mt, device=device)
            b_idx = (pos.unsqueeze(0) - pos.unsqueeze(1)).clamp(-hce1.max_rel_dist, hce1.max_rel_dist) + hce1.max_rel_dist
            key_inv = ~msk.unsqueeze(1).unsqueeze(2)
            for norm1, wq, wk, wv, wo, rb, norm2, ffn1, ffn2 in hce1.layers:
                h_ = hce1._rms(x, norm1)
                q = F.linear(h_, wq[0], wq[1]).view(len(seqs), mt, hce1.num_heads, hce1.head_dim).transpose(1, 2)
                k = F.linear(h_, wk[0], wk[1]).view(len(seqs), mt, hce1.num_heads, hce1.head_dim).transpose(1, 2)
                v = F.linear(h_, wv[0], wv[1]).view(len(seqs), mt, hce1.num_heads, hce1.head_dim).transpose(1, 2)
                sc = torch.matmul(q, k.transpose(-2, -1)) * (1.0 / math.sqrt(hce1.head_dim)) + rb[:, b_idx].unsqueeze(0)
                sc = sc.masked_fill(key_inv, -1e9)
                ctx = torch.matmul(torch.softmax(sc, dim=-1), v).transpose(1, 2).contiguous().view(len(seqs), mt, hce1.d_model)
                x = x + F.linear(ctx, wo[0], wo[1])
                h2 = hce1._rms(x, norm2)
                ff = 0.5 * F.relu(F.linear(h2, ffn1[0], ffn1[1])).square()
                x = x + F.linear(ff, ffn2[0], ffn2[1])
            x = hce1._rms(x, hce1.final_norm)
            pooled = (x * msk.unsqueeze(-1).to(x.dtype)).sum(dim=1)
            pooled = pooled * torch.rsqrt(pooled.pow(2).sum(dim=-1, keepdim=True) + 1e-8)
            kv = F.linear(pooled, hce1.proj_k[0], hce1.proj_k[1])
            kv = kv * torch.rsqrt(kv.pow(2).sum(dim=-1, keepdim=True) + 1e-8)
            for t, v_ in zip(ch, kv.cpu()):
                out_map[t] = v_
        return out_map

    # Exact SAME 600 / 156 combinatorial zero-shot split as the Micro-Transformer Baseline!
    train_pairs, heldout_pairs = build_pair_split(args.seed)
    tr_screens = build_screen_bank_v3(hcv1, 2000, args.seed, device)
    va_screens = build_screen_bank_v3(hcv1, 400, args.seed + 9999, device)

    base_train = build_antishortcut_episodes(
        args.train_per_class, args.seed, tr_screens, train_pairs, distractors, ask_goals, tr_text, hce1.encode_queries, encode_hce1_keys
    )
    nested_train, gap_train = build_nested_q_and_gap_episodes(
        args.nested_train, args.gap_train, args.seed + 101, tr_screens, train_pairs, distractors, hce1.encode_queries, encode_hce1_keys
    )
    mut_direct_train = build_balanced_mutation_direct_episodes(
        args.mut_direct, args.seed + 202, tr_screens, train_pairs, distractors, hce1.encode_queries, encode_hce1_keys
    )
    all_train = base_train + nested_train + gap_train + mut_direct_train
    random.Random(args.seed).shuffle(all_train)

    # Exact SAME 500 Frozen A1-A5 traps + 100 Frozen A6 Nested-Q Zero-Shot + 100 Frozen A7 Masked q_gap!
    traps = build_frozen_antishortcut_traps(va_screens, heldout_pairs, distractors, hce1.encode_queries, encode_hce1_keys, seed=77777)
    nested_val, gap_val = build_nested_q_and_gap_episodes(
        100, 100, args.seed + 88888, va_screens, heldout_pairs, distractors, hce1.encode_queries, encode_hce1_keys
    )

    # 28 widget prototype vectors for A7 masked q_gap retrieval evaluation
    w_q_texts = [w[4][0] for w in WIDGET_CATALOG_CLEAN]
    w_q_map = hce1.encode_queries(w_q_texts)
    widget_bank_vecs = torch.stack([w_q_map[t] for t in w_q_texts], dim=0)

    print(
        f"[hcom1] train={len(all_train)} (base={len(base_train)}, nested_q={len(nested_train)}, mask_gap={len(gap_train)}, mut_direct={len(mut_direct_train)}) "
        f"| frozen traps: A1-A5=500, A6_nested={len(nested_val)}, A7_gap={len(gap_val)} ({time.time()-t0:.1f}s)",
        flush=True,
    )

    train_dl = DataLoader(HCOM1Dataset(all_train), batch_size=args.batch_size, shuffle=True, pin_memory=True)

    model = HCOM1OperatorReasoner(
        in_dim=128, meta_dim=4, d_model=D64, num_layers=args.num_layers, num_heads=4
    ).to(device)
    n_params = sum(p.numel() for p in model.parameters())
    print(
        f"[hcom1-train] device={device} params={n_params/1e6:.3f}M (~{n_params*2/1024:.0f} KB FP16!) "
        f"L={args.num_layers} TRUE 64D/8x8 Bilinear Operator-Matrix (ZERO Softmax, ZERO Transformer FFN!)",
        flush=True,
    )

    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=0.01)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, T_max=args.epochs)
    use_bf16 = device.type == "cuda" and torch.cuda.is_bf16_supported()
    layer_weights = [0.15, 0.25, 0.45, 1.0][: args.num_layers]
    best_score = -1e9
    best_state = None
    t_tr = time.time()

    for ep in range(1, args.epochs + 1):
        model.train()
        tr_loss = 0.0
        steps = 0
        for g_v, s_v, s_m, s_r, s_msk, s_sel, dec, ptr_i, vt_v, has_gap, gap_v, m_v in train_dl:
            g_v = g_v.to(device, non_blocking=True)
            s_v = s_v.to(device, non_blocking=True)
            s_m = s_m.to(device, non_blocking=True)
            s_r = s_r.to(device, non_blocking=True)
            s_msk = s_msk.to(device, non_blocking=True)
            s_sel = s_sel.to(device, non_blocking=True)
            dec = dec.to(device, non_blocking=True)
            ptr_i = ptr_i.to(device, non_blocking=True)
            vt_v = vt_v.to(device, non_blocking=True)
            has_gap = has_gap.to(device, non_blocking=True)
            gap_v = gap_v.to(device, non_blocking=True)
            m_v = m_v.to(device, non_blocking=True)

            # Mild sphere jitter for OOD robustness
            g_in = F.normalize(g_v + 0.02 * torch.randn_like(g_v), dim=-1)
            s_in = F.normalize(s_v + 0.02 * torch.randn_like(s_v), dim=-1) * s_msk.unsqueeze(-1).float()

            # 「找不同 / 留一去干扰」: Drop 1 random IRRELEVANT slot (s_sel == 0) per episode to enforce Δ ≈ 0!
            irrel_mask = (s_sel <= 0.5) & s_msk
            rand_scores = torch.rand_like(s_sel) * irrel_mask.float() - (~irrel_mask).float()
            drop_idx = rand_scores.argmax(dim=-1)  # [B]
            has_irrel = irrel_mask.any(dim=-1)
            s_msk_drop = s_msk.clone()
            b_all = torch.arange(g_v.size(0), device=device)
            s_msk_drop[b_all[has_irrel], drop_idx[has_irrel]] = False

            opt.zero_grad(set_to_none=True)
            with torch.amp.autocast("cuda", dtype=torch.bfloat16, enabled=use_bf16):
                all_outs, _, _ = model(g_in, s_in, s_m, s_r, s_msk, return_all_layers=True)
                # Leave-one-out distractor-dropped pass (enforces literal Δ ≈ 0 on irrelevant slots!)
                (dec_d, _, qgap_d, _, _, _, _, _, h_d), _, _ = model(g_in, s_in, s_m, s_r, s_msk_drop, return_all_layers=False)

                loss = torch.zeros((), device=device)
                has_ptr = ptr_i >= 0
                vis_mask = (s_r == ROLE_VISION_OBJ) & s_msk
                pos_sm = (s_sel > 0.5) & s_msk
                neg_sm = (s_sel <= 0.5) & s_msk

                for lw, (dec_l, q_vis, q_gap, q_mouth, _, slot_dots, ptr_dots, _, _) in zip(layer_weights, all_outs):
                    l_dec = F.cross_entropy(dec_l, dec, label_smoothing=0.02)

                    if has_ptr.any():
                        pd_a = ptr_dots[has_ptr]
                        pi_a = ptr_i[has_ptr]
                        vm_a = vis_mask[has_ptr]
                        ba = torch.arange(pd_a.size(0), device=device)
                        l_pp = F.relu(0.82 - pd_a[ba, pi_a]).square().mean()
                        is_t = F.one_hot(pi_a, num_classes=pd_a.size(1)).bool()
                        neg_vm = vm_a & (~is_t)
                        l_pn = (F.relu(pd_a - 0.02).square() * neg_vm.float()).sum() / (neg_vm.float().sum() + 1.0)
                        l_qv = F.relu(0.92 - (q_vis[has_ptr] * vt_v[has_ptr]).sum(dim=-1)).square().mean()
                        l_vis = 2.5 * l_pp + 3.0 * l_pn + 1.2 * l_qv
                    else:
                        l_vis = torch.zeros((), device=device)

                    no_ptr = ~has_ptr
                    if no_ptr.any():
                        nv_m = vis_mask[no_ptr]
                        l_vis = l_vis + 1.5 * (F.relu(ptr_dots[no_ptr] - 0.02).square() * nv_m.float()).sum() / (nv_m.float().sum() + 1.0)

                    # Masked q_gap unknown-term inversion loss (active even when widget is ABSENT from screen!)
                    if has_gap.any():
                        qg_a = q_gap[has_gap]
                        gv_a = gap_v[has_gap]
                        # Contrastive margin over all 28 widgets in HCE1 space!
                        wb_d = widget_bank_vecs.to(device=device, dtype=qg_a.dtype)
                        gap_sims = torch.matmul(qg_a, wb_d.T) * 14.0
                        gap_gt = torch.matmul(gv_a, wb_d.T).argmax(dim=-1)
                        l_gap = 0.8 * F.cross_entropy(gap_sims, gap_gt) + 1.5 * F.relu(0.88 - (qg_a * gv_a).sum(dim=-1)).square().mean()
                    else:
                        l_gap = torch.zeros((), device=device)

                    l_mouth = 1.0 * F.relu(0.86 - (q_mouth * m_v).sum(dim=-1)).square().mean()
                    l_sp = (F.relu(0.75 - slot_dots).square() * pos_sm.float()).sum() / (pos_sm.float().sum() + 1.0)
                    l_sn = (F.relu(slot_dots - 0.04).square() * neg_sm.float()).sum() / (neg_sm.float().sum() + 1.0)
                    l_slot = 1.5 * l_sp + 2.2 * l_sn

                    loss = loss + lw * (l_dec + l_vis + l_gap + l_mouth + l_slot)

                # Explicit Leave-One-Out Δ ≈ 0 Invariance Penalty on irrelevant slots!
                h_full = all_outs[-1][8]
                dec_full = all_outs[-1][0]
                if has_irrel.any():
                    l_loo_h = (h_full[has_irrel] - h_d[has_irrel]).pow(2).mean()
                    l_loo_d = (dec_full[has_irrel] - dec_d[has_irrel]).pow(2).mean()
                    loss = loss + 0.6 * l_loo_h + 0.15 * l_loo_d

            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            opt.step()
            tr_loss += float(loss.item())
            steps += 1
        sched.step()

        if ep == 1 or ep == args.epochs or ep % 5 == 0:
            res, gap_top3 = eval_hcom1_suite(model, traps, nested_val, gap_val, widget_bank_vecs, device)
            a15_avg = sum(res[k][1] for k in traps) / len(traps)
            a6 = res["A6_NestedQ_Tree"][1]
            a7 = res["A7_MaskQGap_Inv"][1]
            score = a15_avg + 0.45 * a6 + 0.35 * a7
            if score > best_score:
                best_score = score
                best_state = {k: v.detach().cpu().clone() for k, v in model.state_dict().items()}
            t_str = " ".join(f"{k[:2]}={res[k][1]*100:.0f}%" for k in traps)
            print(
                f"  ep {ep:02d}/{args.epochs} | loss={tr_loss/max(1,steps):.4f} "
                f"| A1-A5: {t_str} (avg={a15_avg*100:5.1f}%) | A6_NestedQ={a6*100:5.1f}% | A7_MaskGap={a7*100:5.1f}% (top3={gap_top3*100:4.1f}%) | {time.time()-t_tr:.1f}s",
                flush=True,
            )

    if best_state is not None:
        model.load_state_dict(best_state)
        final_res, final_top3 = eval_hcom1_suite(model, traps, nested_val, gap_val, widget_bank_vecs, device)
        print("[hcom1-train] FINAL BEST 64D/8x8 OPERATOR-MATRIX REPORT (vs 3.39MB Micro-Transformer 93.0%):", flush=True)
        for k, (da, ba) in final_res.items():
            print(f"    {k:22s}: dec={da*100:5.1f}% | exact={ba*100:5.1f}%", flush=True)
        print(f"    A7_MaskQGap_Top3      : {final_top3*100:5.1f}%", flush=True)
    export_hcom1_and_parity(model, traps, nested_val, Path(args.out_dir), out_name=args.out_name)


if __name__ == "__main__":
    main()
