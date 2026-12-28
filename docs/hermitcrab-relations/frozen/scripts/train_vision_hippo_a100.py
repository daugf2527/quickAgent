#!/usr/bin/env python3
"""
Hippocampus #2 (`HCV1` 256D x 3L Desktop UI Visual Grounding Hippocampus) Distillation Trainer.

Architecture matches `hermitcrab_rs/src/hippocampus_v2/vision_hippo.rs` BIT-FOR-BIT:
  - Input: 256x256 RGB desktop screenshot -> 16x16 = 256 non-overlapping 16x16 patches
  - Patch stem: Linear(768 -> d_model) + 2D sinusoidal PE
  - Backbone: num_layers Pre-RMSNorm Transformer blocks (0.5 * ReLU(x)^2 FFN) + final RMSNorm
  - Per-patch outputs:
      * proj_patch (d_model -> 128, unit normalized): lives in FROZEN Hippocampus #1 (`HCE1`) S^127!
      * action_head (d_model -> 6): click, double_click, type_text, toggle_check, scroll, close_cancel
      * offset_head (d_model -> 4): sigmoid sub-patch (dx, dy, bw, bh)
  - Distilled from:
      1. Frozen Hippocampus #1 (`HCE1`, 0-bit untouched) providing target 128D intent vectors
      2. Multimodal 201 `qwen4-35b-a3b` generating natural colloquial visual UI commands + verifying screens
      3. Procedurally rendered multi-theme Chinese/English Desktop UI screens with EXACT pixel bboxes
         and negative absent-element queries (training honest ReLU^2 abstention!)

Usage (on 201 idle GPU 3):
  CUDA_VISIBLE_DEVICES=3 python3 -u scripts/train_vision_hippo_a100.py \
      --hce1 checkpoints/hippo1_clause_256d_v2/hippo1_clause_256d_v2.hce1 \
      --out-dir checkpoints/hippo2_vision_ui_256d \
      --num-train 8000 --num-val 500 --epochs 35 --batch-size 64
"""

from __future__ import annotations

import argparse
import base64
import io
import json
import math
import os
import random
import re
import struct
import time
import urllib.request
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
import torch
import torch.nn as nn
import torch.nn.functional as F
from torch.utils.data import DataLoader, Dataset

HCV1_MAGIC = b"HCV1"
HCV1_VERSION = 1
HCE1_MAGIC = b"HCE1"
RMS_EPS = 1e-6

ACTIONS = ["click", "double_click", "type_text", "toggle_check", "scroll", "close_cancel"]
ACT2ID = {a: i for i, a in enumerate(ACTIONS)}


# ============================================================================
# 1. Read-Only Frozen HCE1 Loader (embeds UI intents into exact S^{127} space!)
# ============================================================================

def _read_u32(f) -> int:
    return struct.unpack("<I", f.read(4))[0]


def _read_f16_tensor(f, shape: tuple[int, ...]) -> torch.Tensor:
    n = 1
    for s in shape:
        n *= s
    raw = f.read(n * 2)
    t = torch.frombuffer(bytearray(raw), dtype=torch.float16).to(torch.float32).clone()
    return t.view(*shape)


def _read_linear_hce1(f) -> tuple[torch.Tensor, torch.Tensor]:
    out_d = _read_u32(f)
    in_d = _read_u32(f)
    has_b = _read_u32(f) != 0
    w = _read_f16_tensor(f, (out_d, in_d))
    b = _read_f16_tensor(f, (out_d,)) if has_b else torch.zeros(out_d)
    return w, b


class FrozenHCE1Encoder:
    """Loads a frozen `.hce1` binary strictly read-only to embed UI intent strings into 128D."""
    def __init__(self, path: Path, device: torch.device):
        self.device = device
        with path.open("rb") as f:
            assert f.read(4) == HCE1_MAGIC
            assert _read_u32(f) == 1
            self.d_model = _read_u32(f)
            self.num_layers = _read_u32(f)
            self.num_heads = _read_u32(f)
            self.ffn_dim = _read_u32(f)
            self.out_dim = _read_u32(f)
            self.max_rel_dist = _read_u32(f)
            self.max_seq_len = _read_u32(f)
            self.vocab_size = _read_u32(f)
            self.head_dim = self.d_model // self.num_heads
            self.rel_buckets = 2 * self.max_rel_dist + 1

            self.char_to_id: dict[str, int] = {}
            for i in range(self.vocab_size):
                blen = _read_u32(f)
                s = f.read(blen).decode("utf-8", errors="ignore")
                if len(s) == 1:
                    self.char_to_id[s] = i

            self.char_emb = _read_f16_tensor(f, (self.vocab_size, self.d_model)).to(device)
            self.layers = []
            for _ in range(self.num_layers):
                norm1 = _read_f16_tensor(f, (self.d_model,)).to(device)
                wq = tuple(x.to(device) for x in _read_linear_hce1(f))
                wk = tuple(x.to(device) for x in _read_linear_hce1(f))
                wv = tuple(x.to(device) for x in _read_linear_hce1(f))
                wo = tuple(x.to(device) for x in _read_linear_hce1(f))
                rb = _read_f16_tensor(f, (self.num_heads, self.rel_buckets)).to(device)
                norm2 = _read_f16_tensor(f, (self.d_model,)).to(device)
                ffn1 = tuple(x.to(device) for x in _read_linear_hce1(f))
                ffn2 = tuple(x.to(device) for x in _read_linear_hce1(f))
                self.layers.append((norm1, wq, wk, wv, wo, rb, norm2, ffn1, ffn2))
            self.final_norm = _read_f16_tensor(f, (self.d_model,)).to(device)
            self.proj_q = tuple(x.to(device) for x in _read_linear_hce1(f))
            self.proj_k = tuple(x.to(device) for x in _read_linear_hce1(f))

        pe = torch.zeros(self.max_seq_len, self.d_model, dtype=torch.float32)
        pos = torch.arange(0, self.max_seq_len, dtype=torch.float64).unsqueeze(1)
        idx = torch.arange(0, self.d_model // 2, dtype=torch.float64).unsqueeze(0)
        div = torch.exp(-(2.0 * idx) * math.log(10000.0) / float(self.d_model))
        ang = pos * div
        pe[:, 0::2] = torch.sin(ang).to(torch.float32)
        pe[:, 1::2] = torch.cos(ang).to(torch.float32)
        self.sin_pe = pe.to(device)

    @staticmethod
    def _rms(x: torch.Tensor, w: torch.Tensor) -> torch.Tensor:
        return x * torch.rsqrt(x.pow(2).mean(dim=-1, keepdim=True) + RMS_EPS) * w

    @torch.no_grad()
    def encode_queries(self, texts: list[str], batch_size: int = 256) -> dict[str, torch.Tensor]:
        unique = list(dict.fromkeys(texts))
        out_map: dict[str, torch.Tensor] = {}
        for start in range(0, len(unique), batch_size):
            chunk = unique[start : start + batch_size]
            seqs = []
            for t in chunk:
                ids = [self.char_to_id.get(ch.lower() if "A" <= ch <= "Z" else ch, 1) for ch in t.strip()[: self.max_seq_len]]
                seqs.append(ids if ids else [1])
            max_t = max(len(s) for s in seqs)
            B = len(seqs)
            ids_t = torch.zeros(B, max_t, dtype=torch.long, device=self.device)
            mask = torch.zeros(B, max_t, dtype=torch.bool, device=self.device)
            for i, s in enumerate(seqs):
                ids_t[i, : len(s)] = torch.tensor(s, dtype=torch.long, device=self.device)
                mask[i, : len(s)] = True

            x = self.char_emb[ids_t] + self.sin_pe[:max_t].unsqueeze(0)
            pos = torch.arange(max_t, device=self.device)
            b_idx = (pos.unsqueeze(0) - pos.unsqueeze(1)).clamp(-self.max_rel_dist, self.max_rel_dist) + self.max_rel_dist
            key_inv = ~mask.unsqueeze(1).unsqueeze(2)
            for norm1, wq, wk, wv, wo, rb, norm2, ffn1, ffn2 in self.layers:
                h = self._rms(x, norm1)
                q = F.linear(h, wq[0], wq[1]).view(B, max_t, self.num_heads, self.head_dim).transpose(1, 2)
                k = F.linear(h, wk[0], wk[1]).view(B, max_t, self.num_heads, self.head_dim).transpose(1, 2)
                v = F.linear(h, wv[0], wv[1]).view(B, max_t, self.num_heads, self.head_dim).transpose(1, 2)
                sc = torch.matmul(q, k.transpose(-2, -1)) * (1.0 / math.sqrt(self.head_dim)) + rb[:, b_idx].unsqueeze(0)
                sc = sc.masked_fill(key_inv, -1e9)
                ctx = torch.matmul(torch.softmax(sc, dim=-1), v).transpose(1, 2).contiguous().view(B, max_t, self.d_model)
                x = x + F.linear(ctx, wo[0], wo[1])
                h2 = self._rms(x, norm2)
                ff = 0.5 * F.relu(F.linear(h2, ffn1[0], ffn1[1])).square()
                x = x + F.linear(ff, ffn2[0], ffn2[1])
            x = self._rms(x, self.final_norm)
            pooled = (x * mask.unsqueeze(-1).to(x.dtype)).sum(dim=1)
            pooled = pooled * torch.rsqrt(pooled.pow(2).sum(dim=-1, keepdim=True) + 1e-8)
            qv = F.linear(pooled, self.proj_q[0], self.proj_q[1])
            qv = qv * torch.rsqrt(qv.pow(2).sum(dim=-1, keepdim=True) + 1e-8)
            qv_cpu = qv.cpu()
            for t, vec in zip(chunk, qv_cpu):
                out_map[t] = vec
        return out_map


# ============================================================================
# 2. Desktop UI Widget Catalog + Qwen4 Teacher Paraphrase Distillation
# ============================================================================

WIDGET_CATALOG = [
    # (id, label, kind, action, color_style, base_intents)
    ("btn_save", "保存", "button", "click", "primary", ["点击保存按钮", "点蓝色的保存键", "把当前修改存盘保存", "点击Save保存"]),
    ("btn_cancel", "取消", "button", "close_cancel", "neutral", ["点击取消按钮", "点取消放弃修改", "取消当前操作"]),
    ("btn_confirm", "确认", "button", "click", "primary", ["点击确认提交按钮", "点确认继续", "按确定键"]),
    ("btn_delete", "删除", "button", "click", "danger", ["点击红色的删除按钮", "删掉这条记录", "点删除键移除"]),
    ("btn_run", "运行", "button", "click", "success", ["点击绿色的运行按钮", "开始执行运行", "点Run启动任务"]),
    ("btn_stop", "停止", "button", "click", "danger", ["点击停止按钮中断执行", "点红色停止键", "停掉正在跑的任务"]),
    ("btn_refresh", "刷新", "button", "click", "neutral", ["点击刷新按钮重新加载", "刷新当前列表视图", "重新拉取最新数据"]),
    ("btn_export", "导出", "button", "click", "neutral", ["点击导出按钮下载文件", "把结果导出保存", "点Export导出数据"]),
    ("btn_new", "新建", "button", "click", "primary", ["点击新建按钮创建项目", "新增一条空白记录", "点新建"]),
    ("btn_upload", "上传", "button", "click", "neutral", ["点击上传按钮选择文件", "把本地文件传上去", "点上传"]),
    ("btn_close_x", "×", "win_close", "close_cancel", "danger", ["点击右上角关闭窗口的叉号", "点红色叉号关掉当前弹窗", "关闭这个界面"]),
    ("btn_settings", "设置", "nav", "click", "neutral", ["点击左侧设置入口", "打开系统偏好设置面板", "进设置修改配置"]),
    ("nav_files", "文件", "nav", "click", "neutral", ["点击左侧文件目录树", "切到项目文件浏览栏", "打开工作区文件列表"]),
    ("nav_blueprint", "蓝图", "nav", "click", "neutral", ["点击左侧蓝图知识面板", "切到项目蓝图视图", "打开Blueprint结构"]),
    ("nav_terminal", "终端", "nav", "click", "neutral", ["点击终端标签打开命令行", "切到Terminal控制台", "打开底部终端"]),
    ("nav_chat", "对话", "nav", "click", "neutral", ["点击对话聊天面板", "切回AI对话窗口", "打开聊天界面"]),
    ("nav_plugins", "插件", "nav", "click", "neutral", ["点击扩展插件管理入口", "打开插件市场面板", "查看已安装插件"]),
    ("input_search", "搜索文件或命令...", "input", "type_text", "input", ["点击顶部搜索输入框", "在搜索栏里输入关键字", "定位到全局搜索框打字"]),
    ("input_prompt", "输入指令或问题...", "input", "type_text", "input", ["点击底部聊天输入框", "在消息输入区输入文字", "定位到发消息的文本框"]),
    ("input_path", "工作区路径...", "input", "type_text", "input", ["点击路径输入框填写目录", "输入本地文件夹路径", "修改工作区目录框"]),
    ("chk_remember", "记住选择", "checkbox", "toggle_check", "check", ["勾选记住选择复选框", "把记住本次选择打上勾", "切换记住选项开关"]),
    ("chk_autosave", "自动保存", "checkbox", "toggle_check", "check", ["勾选自动保存开关", "开启自动保存复选框", "把自动保存勾上"]),
    ("chk_dark", "深色主题", "checkbox", "toggle_check", "check", ["勾选深色主题切换暗黑模式", "开启深色模式复选框", "把暗色外观打勾"]),
    ("chk_case", "区分大小写", "checkbox", "toggle_check", "check", ["勾选区分大小写选项", "打开大小写敏感复选框", "切换匹配大小写"]),
    ("scroll_list", "滚动列表", "list", "scroll", "list", ["在中间内容列表区域向下滚动", "滑动查看列表下方更多条目", "滚动主区域内容"]),
    ("item_config", "config.json", "file_item", "double_click", "file", ["双击打开config.json配置文件", "点开列表里的config.json", "打开JSON配置项"]),
    ("item_readme", "README.md", "file_item", "double_click", "file", ["双击打开README.md说明文档", "点开左侧的README文档", "查看项目自述文件"]),
    ("item_main", "main.rs", "file_item", "double_click", "file", ["双击打开main.rs源码文件", "在文件树里点开main.rs", "打开Rust入口源码"]),
]


def distill_extra_ui_intents_from_qwen4(teacher_url: str, model: str) -> dict[str, list[str]]:
    """Ask 201 Qwen4 to expand natural Chinese/English colloquial phrasings for each widget."""
    extra: dict[str, list[str]] = {}
    if not teacher_url:
        return extra
    endpoint = teacher_url.rstrip("/") + "/chat/completions"
    # Batch 7 widgets per call (only 4 quick calls total!)
    for start in range(0, len(WIDGET_CATALOG), 7):
        chunk = WIDGET_CATALOG[start : start + 7]
        desc = "\n".join(f"- {w[0]}: 标签=「{w[1]}」, 控件={w[2]}, 动作={w[3]}" for w in chunk)
        payload = {
            "model": model,
            "temperature": 0.7,
            "max_tokens": 1200,
            "response_format": {"type": "json_object"},
            "chat_template_kwargs": {"enable_thinking": False},
            "messages": [
                {
                    "role": "system",
                    "content": "你是桌面UI操控意图数据构造老师。为每个UI控件写出6条自然口语化的中文或中英混合操控指令（8~20字，不要用英文双引号）。输出JSON：{\"intents\":{\"控件id\":[\"指令1\",...]}}"
                },
                {"role": "user", "content": desc},
            ],
        }
        try:
            req = urllib.request.Request(
                endpoint,
                data=json.dumps(payload).encode("utf-8"),
                headers={"Content-Type": "application/json"},
                method="POST",
            )
            with urllib.request.urlopen(req, timeout=45) as resp:
                body = json.loads(resp.read().decode("utf-8"))
            raw = re.sub(r"<think>[\s\S]*?</think>", "", body["choices"][0]["message"]["content"]).strip()
            parsed = json.loads(raw).get("intents", {})
            for wid, phrases in parsed.items():
                if isinstance(phrases, list):
                    extra[wid] = [str(p).strip() for p in phrases if len(str(p).strip()) >= 4]
        except Exception as e:
            print(f"[vision-distill] qwen4 intent expansion warning: {e}", flush=True)
    return extra


def find_cjk_font(size: int) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    candidates = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        "C:/Windows/Fonts/msyh.ttc",
        "C:/Windows/Fonts/simhei.ttf",
    ]
    for p in candidates:
        if os.path.isfile(p):
            try:
                return ImageFont.truetype(p, size=size)
            except Exception:
                continue
    return ImageFont.load_default()


THEMES = [
    # (bg, topbar, sidebar, card, border, text, muted, primary, danger, success, input_bg)
    ((24, 26, 32), (34, 37, 46), (29, 32, 40), (40, 44, 54), (68, 74, 90), (235, 238, 245), (150, 158, 175), (46, 125, 235), (218, 62, 68), (46, 168, 92), (20, 22, 28)),
    ((246, 247, 250), (233, 236, 242), (239, 241, 246), (255, 255, 255), (200, 206, 218), (30, 34, 42), (110, 118, 132), (37, 99, 235), (220, 38, 38), (22, 163, 74), (255, 255, 255)),
    ((18, 22, 26), (25, 31, 38), (21, 26, 32), (31, 38, 46), (55, 68, 82), (226, 234, 242), (138, 152, 168), (14, 165, 233), (239, 68, 68), (34, 197, 94), (15, 19, 23)),
    ((250, 248, 244), (240, 236, 228), (244, 241, 235), (255, 254, 251), (212, 205, 194), (42, 38, 32), (125, 118, 108), (59, 130, 246), (225, 58, 58), (34, 156, 84), (255, 255, 255)),
]


def render_desktop_ui_screen(
    rng: random.Random,
    fonts: dict[int, ImageFont.FreeTypeFont],
    img_size: int = 256,
) -> tuple[Image.Image, list[dict]]:
    """Procedurally render a realistic 256x256 desktop app UI screen + EXACT ground-truth bboxes."""
    th = rng.choice(THEMES)
    bg, topbar, sidebar, card, border, text_c, muted, primary, danger, success, inp_bg = th
    im = Image.new("RGB", (img_size, img_size), bg)
    dr = ImageDraw.Draw(im)

    top_h = rng.randint(24, 32)
    side_w = rng.randint(52, 74) if rng.random() < 0.85 else 0
    elements: list[dict] = []

    def add_elem(w_tuple, x1, y1, x2, y2):
        elements.append({
            "id": w_tuple[0],
            "label": w_tuple[1],
            "action_id": ACT2ID[w_tuple[3]],
            "bbox": (x1 / img_size, y1 / img_size, x2 / img_size, y2 / img_size),
        })

    # Top title/header bar
    dr.rectangle([0, 0, img_size, top_h], fill=topbar)
    dr.line([0, top_h, img_size, top_h], fill=border, width=1)

    # Optional top-right close button `×`
    if rng.random() < 0.88:
        cx1, cy1, cx2, cy2 = img_size - 24, 4, img_size - 4, top_h - 4
        dr.rounded_rectangle([cx1, cy1, cx2, cy2], radius=3, fill=danger)
        dr.text((cx1 + 5, cy1 + 1), "×", fill=(255, 255, 255), font=fonts[12])
        add_elem(next(w for w in WIDGET_CATALOG if w[0] == "btn_close_x"), cx1, cy1, cx2, cy2)

    # Optional top search bar
    if rng.random() < 0.78:
        sx1 = side_w + rng.randint(6, 16)
        sx2 = min(img_size - 32, sx1 + rng.randint(92, 130))
        sy1, sy2 = 4, top_h - 4
        dr.rounded_rectangle([sx1, sy1, sx2, sy2], radius=4, fill=inp_bg, outline=border)
        dr.text((sx1 + 5, sy1 + 3), "搜索文件或命令...", fill=muted, font=fonts[10])
        add_elem(next(w for w in WIDGET_CATALOG if w[0] == "input_search"), sx1, sy1, sx2, sy2)

    # Left sidebar nav + file items
    if side_w > 0:
        dr.rectangle([0, top_h, side_w, img_size], fill=sidebar)
        dr.line([side_w, top_h, side_w, img_size], fill=border, width=1)
        navs = [w for w in WIDGET_CATALOG if w[2] == "nav"]
        rng.shuffle(navs)
        y = top_h + 6
        for w in navs[: rng.randint(3, 5)]:
            h = 20
            if y + h > img_size - 65:
                break
            active = rng.random() < 0.25
            fill_c = primary if active else card
            tc = (255, 255, 255) if active else text_c
            dr.rounded_rectangle([4, y, side_w - 4, y + h], radius=3, fill=fill_c, outline=border)
            dr.text((9, y + 4), w[1], fill=tc, font=fonts[10])
            add_elem(w, 4, y, side_w - 4, y + h)
            y += h + 5

        files = [w for w in WIDGET_CATALOG if w[2] == "file_item"]
        rng.shuffle(files)
        for w in files[: rng.randint(1, 3)]:
            h = 18
            if y + h > img_size - 6:
                break
            dr.rectangle([4, y, side_w - 4, y + h], fill=sidebar)
            dr.text((7, y + 3), w[1][:10], fill=muted, font=fonts[9])
            add_elem(w, 4, y, side_w - 4, y + h)
            y += h + 3

    # Main content workspace
    mx1 = side_w + 8
    mx2 = img_size - 8
    my = top_h + 8

    # Optional scrollable list card in middle
    if rng.random() < 0.65:
        lh = rng.randint(52, 76)
        dr.rounded_rectangle([mx1, my, mx2, my + lh], radius=4, fill=card, outline=border)
        for ri in range(3):
            ry = my + 6 + ri * 16
            if ry + 12 < my + lh:
                dr.line([mx1 + 8, ry + 13, mx2 - 14, ry + 13], fill=border, width=1)
                dr.text((mx1 + 8, ry), f"条目 #{ri+1}  状态正常", fill=muted, font=fonts[9])
        # Scrollbar thumb on right edge
        dr.rectangle([mx2 - 6, my + 8, mx2 - 3, my + 28], fill=muted)
        add_elem(next(w for w in WIDGET_CATALOG if w[0] == "scroll_list"), mx1, my, mx2, my + lh)
        my += lh + 8

    # Checkboxes row/column
    chks = [w for w in WIDGET_CATALOG if w[2] == "checkbox"]
    rng.shuffle(chks)
    for w in chks[: rng.randint(1, 3)]:
        if my + 18 > img_size - 62:
            break
        bx1 = mx1 + rng.randint(0, 18)
        bx2 = min(mx2, bx1 + 88)
        checked = rng.random() < 0.5
        dr.rectangle([bx1, my + 2, bx1 + 12, my + 14], fill=(primary if checked else inp_bg), outline=border)
        if checked:
            dr.text((bx1 + 2, my + 1), "✓", fill=(255, 255, 255), font=fonts[10])
        dr.text((bx1 + 16, my + 2), w[1], fill=text_c, font=fonts[10])
        add_elem(w, bx1, my, bx2, my + 16)
        my += 20

    # Optional text input (prompt or path)
    inputs = [w for w in WIDGET_CATALOG if w[0] in ("input_prompt", "input_path")]
    rng.shuffle(inputs)
    if inputs and my + 24 < img_size - 34 and rng.random() < 0.78:
        iw = inputs[0]
        dr.rounded_rectangle([mx1, my, mx2, my + 22], radius=4, fill=inp_bg, outline=border)
        dr.text((mx1 + 6, my + 5), iw[1], fill=muted, font=fonts[10])
        add_elem(iw, mx1, my, mx2, my + 22)
        my += 28

    # Action buttons row at bottom (randomized 2..4 buttons!)
    btns = [w for w in WIDGET_CATALOG if w[2] == "button"]
    rng.shuffle(btns)
    chosen_btns = btns[: rng.randint(2, 4)]
    by1 = min(img_size - 28, max(my + 4, img_size - rng.randint(30, 44)))
    by2 = by1 + 22
    bx = mx1 + rng.randint(0, 8)
    for w in chosen_btns:
        bw = rng.randint(36, 46)
        if bx + bw > mx2:
            break
        st = w[4]
        fc = primary if st == "primary" else (danger if st == "danger" else (success if st == "success" else card))
        tc = (255, 255, 255) if st in ("primary", "danger", "success") else text_c
        dr.rounded_rectangle([bx, by1, bx + bw, by2], radius=4, fill=fc, outline=border)
        dr.text((bx + 8, by1 + 5), w[1], fill=tc, font=fonts[10])
        add_elem(w, bx, by1, bx + bw, by2)
        bx += bw + rng.randint(5, 9)

    return im, elements


# ============================================================================
# 3. VisionHippo Model (Matches Rust `vision_hippo.rs` BIT-FOR-BIT!)
# ============================================================================

def build_2d_sin_pe(grid_size: int, d_model: int) -> torch.Tensor:
    half = d_model // 2
    quarter = half // 2
    pe = torch.zeros(grid_size * grid_size, d_model, dtype=torch.float32)
    for py in range(grid_size):
        for px in range(grid_size):
            p = py * grid_size + px
            for i in range(quarter):
                div = math.exp(-(2 * i) * math.log(10000.0) / float(half))
                ay = py * div
                ax = px * div
                pe[p, 2 * i] = math.sin(ay)
                pe[p, 2 * i + 1] = math.cos(ay)
                pe[p, half + 2 * i] = math.sin(ax)
                pe[p, half + 2 * i + 1] = math.cos(ax)
    return pe


class RMSNorm(nn.Module):
    def __init__(self, d: int):
        super().__init__()
        self.weight = nn.Parameter(torch.ones(d))

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        return x * torch.rsqrt(x.pow(2).mean(dim=-1, keepdim=True) + RMS_EPS) * self.weight


class VisEncBlock(nn.Module):
    def __init__(self, d_model: int, num_heads: int, ffn_dim: int, dropout: float = 0.08):
        super().__init__()
        self.d_model = d_model
        self.num_heads = num_heads
        self.head_dim = d_model // num_heads
        self.norm1 = RMSNorm(d_model)
        self.wq = nn.Linear(d_model, d_model, bias=True)
        self.wk = nn.Linear(d_model, d_model, bias=True)
        self.wv = nn.Linear(d_model, d_model, bias=True)
        self.wo = nn.Linear(d_model, d_model, bias=True)
        self.drop = nn.Dropout(dropout)
        self.norm2 = RMSNorm(d_model)
        self.ffn1 = nn.Linear(d_model, ffn_dim, bias=True)
        self.ffn2 = nn.Linear(ffn_dim, d_model, bias=True)

    def forward(self, x: torch.Tensor) -> torch.Tensor:
        B, N, D = x.shape
        h = self.norm1(x)
        q = self.wq(h).view(B, N, self.num_heads, self.head_dim).transpose(1, 2)
        k = self.wk(h).view(B, N, self.num_heads, self.head_dim).transpose(1, 2)
        v = self.wv(h).view(B, N, self.num_heads, self.head_dim).transpose(1, 2)
        sc = torch.matmul(q, k.transpose(-2, -1)) * (1.0 / math.sqrt(self.head_dim))
        attn = self.drop(torch.softmax(sc, dim=-1))
        ctx = torch.matmul(attn, v).transpose(1, 2).contiguous().view(B, N, D)
        x = x + self.drop(self.wo(ctx))
        h2 = self.norm2(x)
        ff = 0.5 * F.relu(self.ffn1(h2)).square()
        x = x + self.drop(self.ffn2(self.drop(ff)))
        return x


class VisionHippoModel(nn.Module):
    def __init__(
        self,
        img_size: int = 256,
        patch_size: int = 16,
        d_model: int = 256,
        num_layers: int = 3,
        num_heads: int = 4,
        ffn_dim: int = 1024,
        out_dim: int = 128,
        num_actions: int = 6,
    ):
        super().__init__()
        self.img_size = img_size
        self.patch_size = patch_size
        self.grid_size = img_size // patch_size
        self.num_patches = self.grid_size * self.grid_size
        self.d_model = d_model
        self.num_layers = num_layers
        self.num_heads = num_heads
        self.ffn_dim = ffn_dim
        self.out_dim = out_dim
        self.num_actions = num_actions

        self.patch_proj = nn.Linear(patch_size * patch_size * 3, d_model, bias=True)
        self.register_buffer("pos_2d", build_2d_sin_pe(self.grid_size, d_model), persistent=False)
        self.layers = nn.ModuleList([
            VisEncBlock(d_model, num_heads, ffn_dim) for _ in range(num_layers)
        ])
        self.final_norm = RMSNorm(d_model)
        self.proj_patch = nn.Linear(d_model, out_dim, bias=True)
        self.action_head = nn.Linear(d_model, num_actions, bias=True)
        self.offset_head = nn.Linear(d_model, 4, bias=True)
        self.logit_scale = nn.Parameter(torch.tensor(math.log(14.0)))

    def forward(self, patches: torch.Tensor):
        # patches: [B, num_patches, patch_size*patch_size*3] in [-1, 1]
        x = self.patch_proj(patches) + self.pos_2d.unsqueeze(0)
        for layer in self.layers:
            x = layer(x)
        x = self.final_norm(x)
        pk = self.proj_patch(x)
        pk = pk * torch.rsqrt(pk.pow(2).sum(dim=-1, keepdim=True) + 1e-8)
        act_logits = self.action_head(x)
        offsets = torch.sigmoid(self.offset_head(x))
        return pk, act_logits, offsets


def image_to_patches(im: Image.Image, patch_size: int = 16) -> torch.Tensor:
    w, h = im.size
    gs = w // patch_size
    raw = im.tobytes()
    t = torch.frombuffer(bytearray(raw), dtype=torch.uint8).to(torch.float32).clone()
    t = t.view(h, w, 3) / 127.5 - 1.0
    # [gs, ps, gs, ps, 3] -> [gs, gs, ps, ps, 3] -> [gs*gs, ps*ps*3]
    p = t.view(gs, patch_size, gs, patch_size, 3).permute(0, 2, 1, 3, 4).contiguous()
    return p.view(gs * gs, patch_size * patch_size * 3)


class UiScreenDataset(Dataset):
    """Multi-element supervision: EVERY present widget (up to max_pos=16) + 4 absent widgets
    are supervised simultaneously per screen, with fresh random intent phrasing sampled every epoch!"""
    def __init__(
        self,
        num_screens: int,
        seed: int,
        widget_intents: dict[str, list[tuple[str, torch.Tensor]]],
        fonts: dict[int, ImageFont.FreeTypeFont],
        img_size: int = 256,
        patch_size: int = 16,
        max_pos: int = 16,
        num_abs: int = 4,
        deterministic_intents: bool = False,
    ):
        self.widget_intents = widget_intents
        self.all_wids = list(widget_intents.keys())
        self.max_pos = max_pos
        self.num_abs = num_abs
        self.deterministic_intents = deterministic_intents
        self.rng = random.Random(seed + 10007)
        self.screens = []

        rng = random.Random(seed)
        gs = img_size // patch_size
        for _ in range(num_screens):
            im, elems = render_desktop_ui_screen(rng, fonts, img_size=img_size)
            if not elems:
                continue
            patches = image_to_patches(im, patch_size)
            present_ids = {e["id"] for e in elems}
            absent_pool = [wid for wid in self.all_wids if wid not in present_ids]
            if not absent_pool:
                absent_pool = self.all_wids[:4]
            meta = []
            for e in elems[:max_pos]:
                x1, y1, x2, y2 = e["bbox"]
                cx, cy = 0.5 * (x1 + x2), 0.5 * (y1 + y2)
                bw, bh = max(0.02, x2 - x1), max(0.02, y2 - y1)
                pc = min(gs - 1, max(0, int(cx * gs)))
                pr = min(gs - 1, max(0, int(cy * gs)))
                meta.append((
                    e["id"],
                    pr * gs + pc,
                    e["action_id"],
                    (cx * gs - pc, cy * gs - pr, bw, bh),
                    (x1, y1, x2, y2),
                ))
            self.screens.append((patches, meta, absent_pool))

    def __len__(self) -> int:
        return len(self.screens)

    def __getitem__(self, idx: int):
        patches, meta, absent_pool = self.screens[idx]
        M = self.max_pos
        out_dim = 128
        pos_vecs = torch.zeros(M, out_dim, dtype=torch.float32)
        tgt_p = torch.zeros(M, dtype=torch.long)
        act_ids = torch.zeros(M, dtype=torch.long)
        tgt_offs = torch.zeros(M, 4, dtype=torch.float32)
        bboxes = torch.zeros(M, 4, dtype=torch.float32)
        valid = torch.zeros(M, dtype=torch.bool)

        local_rng = random.Random(idx + 31337) if self.deterministic_intents else self.rng
        for i, (wid, tp, aid, off, bb) in enumerate(meta):
            _, vec = local_rng.choice(self.widget_intents[wid])
            pos_vecs[i] = vec
            tgt_p[i] = tp
            act_ids[i] = aid
            tgt_offs[i] = torch.tensor(off, dtype=torch.float32)
            bboxes[i] = torch.tensor(bb, dtype=torch.float32)
            valid[i] = True

        abs_vecs = torch.zeros(self.num_abs, out_dim, dtype=torch.float32)
        for j in range(self.num_abs):
            awid = absent_pool[j % len(absent_pool)] if self.deterministic_intents else local_rng.choice(absent_pool)
            _, avec = local_rng.choice(self.widget_intents[awid])
            abs_vecs[j] = avec

        return patches, pos_vecs, abs_vecs, tgt_p, act_ids, tgt_offs, bboxes, valid


def write_u32(f, v: int) -> None:
    f.write(struct.pack("<I", int(v)))


def write_f16_tensor(f, t: torch.Tensor) -> None:
    t16 = t.detach().cpu().to(torch.float16).contiguous()
    f.write(bytes(t16.untyped_storage())[: t16.numel() * 2])


def write_linear_hcv1(f, lin: nn.Linear) -> None:
    out_d, in_d = lin.weight.shape
    has_b = 1 if lin.bias is not None else 0
    write_u32(f, out_d)
    write_u32(f, in_d)
    write_u32(f, has_b)
    write_f16_tensor(f, lin.weight)
    if lin.bias is not None:
        write_f16_tensor(f, lin.bias)


def export_hcv1_and_parity(
    model: VisionHippoModel,
    out_dir: Path,
    fonts: dict[int, ImageFont.FreeTypeFont],
    widget_intents: dict[str, list[tuple[str, torch.Tensor]]],
) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    hcv1_path = out_dir / "hippo2_vision_ui.hcv1"
    parity_path = out_dir / "ref_parity.json"
    model.eval()
    with hcv1_path.open("wb") as f:
        f.write(HCV1_MAGIC)
        write_u32(f, HCV1_VERSION)
        for v in (
            model.img_size,
            model.patch_size,
            model.d_model,
            model.num_layers,
            model.num_heads,
            model.ffn_dim,
            model.out_dim,
            model.num_actions,
        ):
            write_u32(f, v)
        write_linear_hcv1(f, model.patch_proj)
        for layer in model.layers:
            write_f16_tensor(f, layer.norm1.weight)
            write_linear_hcv1(f, layer.wq)
            write_linear_hcv1(f, layer.wk)
            write_linear_hcv1(f, layer.wv)
            write_linear_hcv1(f, layer.wo)
            write_f16_tensor(f, layer.norm2.weight)
            write_linear_hcv1(f, layer.ffn1)
            write_linear_hcv1(f, layer.ffn2)
        write_f16_tensor(f, model.final_norm.weight)
        write_linear_hcv1(f, model.proj_patch)
        write_linear_hcv1(f, model.action_head)
        write_linear_hcv1(f, model.offset_head)

    # Round-trip FP16 -> FP32 on CPU for exact Rust parity reference
    cpu_m = model.to("cpu")
    with torch.no_grad():
        for name, p in cpu_m.named_parameters():
            if name == "logit_scale":
                continue
            p.copy_(p.detach().to(torch.float16).to(torch.float32))

    rng = random.Random(9999)
    cases = []
    gs = cpu_m.grid_size
    with torch.no_grad():
        for ci in range(4):
            im, elems = render_desktop_ui_screen(rng, fonts, img_size=cpu_m.img_size)
            rgb_name = f"parity_screen_{ci}.rgb"
            (out_dir / rgb_name).write_bytes(im.tobytes())
            patches = image_to_patches(im, cpu_m.patch_size).unsqueeze(0)
            pk, act_l, offs = cpu_m(patches)
            pk, act_l, offs = pk[0], act_l[0], offs[0]
            # 3 present targets + 1 absent target (for abstention parity!)
            if ci < 3:
                e = elems[ci % len(elems)]
                itxt, ivec = widget_intents[e["id"]][0]
            else:
                present = {e["id"] for e in elems}
                abs_id = next(wid for wid in widget_intents if wid not in present)
                itxt, ivec = widget_intents[abs_id][0]
            sims = torch.matmul(pk, ivec)
            best_p = int(sims.argmax().item())
            best_cos = float(sims[best_p].item())
            pr, pc = best_p // gs, best_p % gs
            dx, dy = float(offs[best_p, 0].item()), float(offs[best_p, 1].item())
            act_id = int(act_l[best_p].argmax().item())
            cases.append({
                "rgb_file": rgb_name,
                "intent_text": itxt,
                "intent_vec": [float(v) for v in ivec.tolist()],
                "best_cos": best_cos,
                "click_x": (pc + dx) / gs,
                "click_y": (pr + dy) / gs,
                "action": ACTIONS[act_id],
            })
    parity_path.write_text(json.dumps({"cases": cases}, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"[hcv1-export] wrote {hcv1_path} ({hcv1_path.stat().st_size/(1024*1024):.2f} MB) + {parity_path}", flush=True)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--hce1", required=True, help="Frozen Hippocampus #1 .hce1 checkpoint")
    ap.add_argument("--teacher-url", default="http://10.10.10.201:12891/v1")
    ap.add_argument("--teacher-model", default="qwen4-35b-a3b")
    ap.add_argument("--out-dir", default="checkpoints/hippo2_vision_ui_256d")
    ap.add_argument("--num-train", type=int, default=8000)
    ap.add_argument("--num-val", type=int, default=500)
    ap.add_argument("--epochs", type=int, default=35)
    ap.add_argument("--batch-size", type=int, default=64)
    ap.add_argument("--lr", type=float, default=4e-4)
    ap.add_argument("--seed", type=int, default=20261226)
    args = ap.parse_args()

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    torch.manual_seed(args.seed)

    print(f"[hcv1] loading frozen Hippocampus #1 from {args.hce1}...", flush=True)
    hce1 = FrozenHCE1Encoder(Path(args.hce1), device)
    extra_intents = distill_extra_ui_intents_from_qwen4(args.teacher_url, args.teacher_model)
    all_texts: list[str] = []
    raw_by_wid: dict[str, list[str]] = {}
    for w in WIDGET_CATALOG:
        wid = w[0]
        phrases = list(w[5]) + extra_intents.get(wid, [])
        raw_by_wid[wid] = list(dict.fromkeys(phrases))
        all_texts.extend(raw_by_wid[wid])

    vec_map = hce1.encode_queries(all_texts)
    widget_intents: dict[str, list[tuple[str, torch.Tensor]]] = {
        wid: [(p, vec_map[p]) for p in ps] for wid, ps in raw_by_wid.items()
    }
    print(f"[hcv1] embedded {len(all_texts)} distilled UI intents across {len(widget_intents)} widgets into frozen HCE1 S^127", flush=True)

    fonts = {sz: find_cjk_font(sz) for sz in (9, 10, 12)}
    t_gen = time.time()
    train_ds = UiScreenDataset(args.num_train, args.seed, widget_intents, fonts, deterministic_intents=False)
    val_ds = UiScreenDataset(args.num_val, args.seed + 777, widget_intents, fonts, deterministic_intents=True)
    print(f"[hcv1] rendered train={len(train_ds)} val={len(val_ds)} multi-widget desktop UI screens in {time.time()-t_gen:.1f}s", flush=True)

    train_dl = DataLoader(train_ds, batch_size=args.batch_size, shuffle=True, num_workers=2, pin_memory=True)
    val_dl = DataLoader(val_ds, batch_size=args.batch_size, shuffle=False)

    model = VisionHippoModel(
        img_size=256, patch_size=16, d_model=256, num_layers=3, num_heads=4, ffn_dim=1024, out_dim=128, num_actions=6
    ).to(device)
    n_params = sum(p.numel() for p in model.parameters())
    print(f"[hcv1-train] device={device} params={n_params/1e6:.2f}M (grid=16x16=256 patches, ALL-WIDGETS supervision!)", flush=True)

    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=0.01)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, T_max=args.epochs)
    use_bf16 = device.type == "cuda" and torch.cuda.is_bf16_supported()
    best_score = -1e9
    best_state = None
    gs = model.grid_size
    t0 = time.time()

    for ep in range(1, args.epochs + 1):
        model.train()
        tr_loss = 0.0
        steps = 0
        for patches, pos_vecs, abs_vecs, tgt_p, act_ids, tgt_offs, _, valid in train_dl:
            patches = patches.to(device, non_blocking=True)
            pos_vecs = pos_vecs.to(device, non_blocking=True)   # [B, M, 128]
            abs_vecs = abs_vecs.to(device, non_blocking=True)   # [B, A, 128]
            tgt_p = tgt_p.to(device, non_blocking=True)         # [B, M]
            act_ids = act_ids.to(device, non_blocking=True)     # [B, M]
            tgt_offs = tgt_offs.to(device, non_blocking=True)   # [B, M, 4]
            valid = valid.to(device, non_blocking=True)         # [B, M]
            B, M = tgt_p.shape

            opt.zero_grad(set_to_none=True)
            with torch.amp.autocast("cuda", dtype=torch.bfloat16, enabled=use_bf16):
                pk, act_l, offs = model(patches)  # [B, 256, 128], [B, 256, 6], [B, 256, 4]
                scale = model.logit_scale.exp().clamp(2.0, 30.0)
                # 1. All-widgets spatial patch grounding CE: [B, M, 256]
                sim_pos = torch.bmm(pos_vecs, pk.transpose(1, 2))
                v_mask = valid.view(-1)
                sim_flat = sim_pos.view(B * M, 256)[v_mask]
                tgt_flat = tgt_p.view(B * M)[v_mask]
                loss_ce = F.cross_entropy(sim_flat * scale, tgt_flat)

                # 2. Sparse ReLU^2 peak alignment on every valid widget's ground-truth patch
                n_v = tgt_flat.size(0)
                v_idx = torch.arange(n_v, device=device)
                pos_peak = sim_flat[v_idx, tgt_flat]
                loss_peak = F.relu(0.85 - pos_peak).square().mean()

                # 3. Absent-element honest abstention across 4 absent widgets per screen ([B, A, 256])
                sim_abs = torch.bmm(abs_vecs, pk.transpose(1, 2))
                max_abs = sim_abs.max(dim=-1).values
                loss_abs = F.relu(max_abs + 0.25).square().mean()

                # 4. Action classification + sub-patch bbox offset across ALL valid widgets
                b_rep = torch.arange(B, device=device).unsqueeze(1).expand(B, M).reshape(-1)[v_mask]
                loss_act = F.cross_entropy(act_l[b_rep, tgt_flat], act_ids.view(-1)[v_mask])
                loss_off = F.l1_loss(offs[b_rep, tgt_flat], tgt_offs.view(B * M, 4)[v_mask])

                loss = loss_ce + 1.5 * loss_peak + 2.0 * loss_abs + 0.8 * loss_act + 1.8 * loss_off
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
            opt.step()
            tr_loss += float(loss.item())
            steps += 1
        sched.step()

        # Validation across ALL widgets on 500 unseen screens (~5,000+ widget queries + 2,000 absent queries!)
        model.eval()
        in_box = 0
        act_ok = 0
        abs_ok = 0
        total_pos = 0
        total_abs = 0
        px_err_sum = 0.0
        with torch.no_grad():
            for patches, pos_vecs, abs_vecs, tgt_p, act_ids, _, bboxes, valid in val_dl:
                patches = patches.to(device)
                pos_vecs = pos_vecs.to(device)
                abs_vecs = abs_vecs.to(device)
                act_ids = act_ids.to(device)
                bboxes = bboxes.to(device)
                valid = valid.to(device)
                B, M = tgt_p.shape
                pk, act_l, offs = model(patches)

                sim_pos = torch.bmm(pos_vecs, pk.transpose(1, 2))  # [B, M, 256]
                v_mask = valid.view(-1)
                sim_flat = sim_pos.view(B * M, 256)[v_mask]
                pred_p = sim_flat.argmax(dim=-1)
                pred_cos = sim_flat.max(dim=-1).values
                b_rep = torch.arange(B, device=device).unsqueeze(1).expand(B, M).reshape(-1)[v_mask]
                bb = bboxes.view(B * M, 4)[v_mask]
                aid = act_ids.view(-1)[v_mask]
                pr = pred_p // gs
                pc = pred_p % gs
                cx = (pc.float() + offs[b_rep, pred_p, 0]) / gs
                cy = (pr.float() + offs[b_rep, pred_p, 1]) / gs
                hit = (cx >= bb[:, 0]) & (cx <= bb[:, 2]) & (cy >= bb[:, 1]) & (cy <= bb[:, 3]) & (pred_cos >= 0.25)
                in_box += int(hit.sum().item())
                act_ok += int((act_l[b_rep, pred_p].argmax(dim=-1) == aid).sum().item())
                gt_cx = 0.5 * (bb[:, 0] + bb[:, 2])
                gt_cy = 0.5 * (bb[:, 1] + bb[:, 3])
                px_err_sum += float((((cx - gt_cx) * 256.0).pow(2) + ((cy - gt_cy) * 256.0).pow(2)).sqrt().sum().item())
                total_pos += int(v_mask.sum().item())

                sim_abs = torch.bmm(abs_vecs, pk.transpose(1, 2))
                abs_cos = sim_abs.max(dim=-1).values
                abs_ok += int((abs_cos < 0.25).sum().item())
                total_abs += abs_cos.numel()

        box_acc = in_box / max(1, total_pos)
        a_acc = act_ok / max(1, total_pos)
        ab_acc = abs_ok / max(1, total_abs)
        px_err = px_err_sum / max(1, total_pos)
        score = box_acc + 0.5 * ab_acc + 0.3 * a_acc
        if score > best_score:
            best_score = score
            best_state = {k: v.detach().cpu().clone() for k, v in model.state_dict().items()}
        if ep == 1 or ep == args.epochs or ep % 5 == 0:
            print(
                f"  ep {ep:02d}/{args.epochs} | loss={tr_loss/max(1,steps):.4f} "
                f"| click_in_box={box_acc*100:5.1f}% ({in_box}/{total_pos}) action={a_acc*100:5.1f}% "
                f"abstain={ab_acc*100:5.1f}% ({abs_ok}/{total_abs}) px_err={px_err:4.1f}px | {time.time()-t0:.1f}s",
                flush=True,
            )

    if best_state is not None:
        model.load_state_dict(best_state)
        print(f"[hcv1-train] restored best validation checkpoint (score={best_score:.4f})", flush=True)
    export_hcv1_and_parity(model, Path(args.out_dir), fonts, widget_intents)


if __name__ == "__main__":
    main()
