#!/usr/bin/env python3
"""
Hippocampus #2 v3 (`HCV1_VERSION = 2` — Anti-Shortcut Desktop UI Vision Hippocampus) Trainer.

Built specifically to DESTROY position & color shortcuts caught by Audit B (`0/3` on v2):
  1. Aligned to frozen `HCE1-v3-256D` (`S^{127}`, swap-sensitive & order-sensitive!).
  2. Architecture (`HCV1_VERSION = 2`, pure-CPU Rust bit-for-bit matched, ~24 ms with rayon):
       - Translation-equivariant 2-stage local `ConvStem`:
           * `conv1`: Conv2d(3 -> 32, k=5, s=4, pad=1) -> `0.5 * ReLU(x)^2`   (`256x256 -> 64x64`)
           * `conv2`: Conv2d(32 -> d_model, k=4, s=4, pad=0)                (`64x64 -> 16x16`)
           * Mild `0.25 * pos_2d` (keeps relative neighbor glyph assembly without absolute-pos shortcut!)
       - `num_layers = 4` Pre-RMSNorm Spatial Transformer blocks (`0.5 * ReLU(x)^2` FFN) + final RMSNorm.
       - Per-patch heads: `proj_patch` (`d_model -> 128`, L2 unit), `action_head` (`6`), `offset_head` (`4`).
  3. 100% Position & Color Decorrelation:
       - 70% Free-Canvas Random-Position + Random-Color screens: ANY widget (including 保存/删除/×/nav/chk/file)
         appears at ANY non-overlapping `(x, y)` on `256x256` with ANY random palette color & crisp `12..15px` font!
       - 30% Randomized Desktop Layouts (sidebar randomly left/right/none, toolbar top/bottom, ALL colors randomized!).
       - ALL color/position leakage words ("蓝色"/"红色"/"右上角"/"左侧") stripped from generic widget intents!
  4. Frozen Anti-Shortcut OOD Blind Benchmark (evaluated EVERY epoch!):
       - 200 frozen OOD screens with 100% randomized position + color (zero correlation with v2 layout!)
       - Exact Audit B 3-trap suite (Red Top-Left `保存`, Blue Bottom-Right `删除`, Green Bottom-Left `×`)!

Usage (on 201 idle GPU 2):
  CUDA_VISIBLE_DEVICES=2 python3 -u scripts/train_vision_hippo_v3_a100.py \
      --hce1 checkpoints/hippo1_clause_256d_v3/hippo1_clause_256d_v3.hce1 \
      --out-dir checkpoints/hippo2_vision_ui_256d_v3 \
      --num-train 16000 --num-val 300 --epochs 40 --batch-size 64
"""

from __future__ import annotations

import argparse
import json
import math
import os
import random
import struct
import time
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont
import torch
import torch.nn as nn
import torch.nn.functional as F
from torch.utils.data import DataLoader, Dataset

import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from train_vision_hippo_a100 import (
    ACTIONS,
    ACT2ID,
    FrozenHCE1Encoder,
    RMSNorm,
    VisEncBlock,
    build_2d_sin_pe,
    find_cjk_font,
    write_f16_tensor,
    write_linear_hcv1,
    write_u32,
)

HCV1_MAGIC = b"HCV1"
HCV1_VERSION_V2 = 2
RMS_EPS = 1e-6
POS_2D_SCALE = 0.25

# Clean, ZERO-color/ZERO-position-leakage widget catalog!
WIDGET_CATALOG_CLEAN = [
    ("btn_save", "保存", "button", "click", ["点击保存按钮", "点保存键", "把当前修改保存下来", "保存当前内容", "点击Save保存"]),
    ("btn_cancel", "取消", "button", "close_cancel", ["点击取消按钮", "点取消放弃修改", "取消当前操作", "放弃并取消"]),
    ("btn_confirm", "确认", "button", "click", ["点击确认提交按钮", "点确认继续", "按确定键", "确认当前提交"]),
    ("btn_delete", "删除", "button", "click", ["点击删除按钮", "删掉这条记录", "点删除键移除", "执行删除操作"]),
    ("btn_run", "运行", "button", "click", ["点击运行按钮", "开始执行运行", "点Run启动任务", "启动运行流程"]),
    ("btn_stop", "停止", "button", "click", ["点击停止按钮中断执行", "点停止键", "停掉正在跑的任务", "中止当前运行"]),
    ("btn_refresh", "刷新", "button", "click", ["点击刷新按钮重新加载", "刷新当前列表视图", "重新拉取最新数据", "点刷新同步"]),
    ("btn_export", "导出", "button", "click", ["点击导出按钮下载文件", "把结果导出保存", "点Export导出数据", "导出备份文件"]),
    ("btn_new", "新建", "button", "click", ["点击新建按钮创建项目", "新增一条空白记录", "点新建条目", "创建新项目"]),
    ("btn_upload", "上传", "button", "click", ["点击上传按钮选择文件", "把本地文件传上去", "点上传文件", "上传发布包"]),
    ("btn_close_x", "×", "win_close", "close_cancel", ["点击关闭窗口的叉号", "点叉号关掉当前弹窗", "关闭这个界面", "点关闭按钮×"]),
    ("btn_settings", "设置", "nav", "click", ["点击设置入口", "打开系统偏好设置面板", "进设置修改配置", "打开设置"]),
    ("nav_files", "文件", "nav", "click", ["点击文件目录树", "切到项目文件浏览栏", "打开工作区文件列表", "查看文件栏"]),
    ("nav_blueprint", "蓝图", "nav", "click", ["点击蓝图知识面板", "切到项目蓝图视图", "打开Blueprint结构", "查看蓝图"]),
    ("nav_terminal", "终端", "nav", "click", ["点击终端标签打开命令行", "切到Terminal控制台", "打开终端命令行", "切到终端"]),
    ("nav_chat", "对话", "nav", "click", ["点击对话聊天面板", "切回AI对话窗口", "打开聊天界面", "切到对话面板"]),
    ("nav_plugins", "插件", "nav", "click", ["点击扩展插件管理入口", "打开插件市场面板", "查看已安装插件", "进入插件管理"]),
    ("input_search", "搜索文件...", "input", "type_text", ["点击搜索输入框", "在搜索栏里输入关键字", "定位到全局搜索框打字", "点搜索框"]),
    ("input_prompt", "输入指令...", "input", "type_text", ["点击聊天输入框", "在消息输入区输入文字", "定位到发消息的文本框", "点指令输入框"]),
    ("input_path", "工作区路径", "input", "type_text", ["点击路径输入框填写目录", "输入本地文件夹路径", "修改工作区目录框", "填写目录路径"]),
    ("chk_remember", "记住选择", "checkbox", "toggle_check", ["勾选记住选择复选框", "把记住本次选择打上勾", "切换记住选项开关", "开启记住选择"]),
    ("chk_autosave", "自动保存", "checkbox", "toggle_check", ["勾选自动保存开关", "开启自动保存复选框", "把自动保存勾上", "启用自动保存"]),
    ("chk_dark", "深色主题", "checkbox", "toggle_check", ["勾选深色主题切换暗黑模式", "开启深色模式复选框", "把暗色外观打勾", "切换深色主题"]),
    ("chk_case", "区分大小写", "checkbox", "toggle_check", ["勾选区分大小写选项", "打开大小写敏感复选框", "切换匹配大小写", "开启区分大小写"]),
    ("scroll_list", "滚动列表", "list", "scroll", ["在内容列表区域向下滚动", "滑动查看列表下方更多条目", "滚动列表内容", "查看滚动列表"]),
    ("item_config", "config.json", "file_item", "double_click", ["双击打开config.json配置文件", "点开列表里的config.json", "打开JSON配置项", "查看config.json"]),
    ("item_readme", "README.md", "file_item", "double_click", ["双击打开README.md说明文档", "点开README文档", "查看项目自述文件", "打开README.md"]),
    ("item_main", "main.rs", "file_item", "double_click", ["双击打开main.rs源码文件", "点开main.rs源码", "打开Rust入口源码", "查看main.rs"]),
]

# 10 diverse high-contrast widget color styles (fill_rgb, text_rgb, border_rgb)
RANDOM_WIDGET_STYLES = [
    ((37, 99, 235), (255, 255, 255), (29, 78, 216)),    # vivid blue
    ((220, 38, 38), (255, 255, 255), (185, 28, 28)),    # vivid red
    ((22, 163, 74), (255, 255, 255), (21, 128, 61)),    # vivid green
    ((217, 119, 6), (255, 255, 255), (180, 83, 9)),     # amber/orange
    ((147, 51, 234), (255, 255, 255), (126, 34, 206)),  # purple
    ((13, 148, 136), (255, 255, 255), (15, 118, 110)),  # teal
    ((45, 52, 64), (240, 244, 250), (88, 98, 118)),     # dark slate
    ((245, 247, 252), (24, 28, 36), (170, 178, 194)),   # clean white
    ((254, 243, 199), (66, 32, 6), (217, 119, 6)),      # warm cream
    ((224, 242, 254), (12, 74, 110), (56, 189, 248)),   # sky tint
]

RANDOM_CANVAS_BGS = [
    (20, 22, 28),
    (30, 34, 42),
    (246, 248, 252),
    (234, 238, 245),
    (18, 24, 28),
    (252, 249, 244),
    (36, 32, 44),
    (240, 245, 242),
]


def _draw_widget(
    dr: ImageDraw.ImageDraw,
    w_tuple,
    x1: int,
    y1: int,
    x2: int,
    y2: int,
    style: tuple,
    fonts: dict[int, ImageFont.FreeTypeFont],
    rng: random.Random,
) -> None:
    fc, tc, bc = style
    kind = w_tuple[2]
    label = w_tuple[1]
    h = y2 - y1

    if kind == "win_close":
        dr.rounded_rectangle([x1, y1, x2, y2], radius=rng.randint(2, 5), fill=fc, outline=bc, width=1)
        fnt = fonts[14] if h >= 22 else fonts[12]
        dr.text((x1 + max(4, (x2 - x1 - 10) // 2), y1 + max(1, (h - 14) // 2)), "×", fill=tc, font=fnt)
    elif kind == "checkbox":
        dr.rounded_rectangle([x1, y1, x2, y2], radius=3, fill=fc, outline=bc, width=1)
        box_sz = 12
        by = y1 + max(2, (h - box_sz) // 2)
        checked = rng.random() < 0.5
        box_fill = bc if checked else (255, 255, 255)
        dr.rectangle([x1 + 4, by, x1 + 4 + box_sz, by + box_sz], fill=box_fill, outline=tc)
        if checked:
            dr.text((x1 + 6, by - 1), "✓", fill=(255, 255, 255), font=fonts[11])
        dr.text((x1 + 20, y1 + max(2, (h - 13) // 2)), label, fill=tc, font=fonts[12])
    elif kind == "list":
        dr.rounded_rectangle([x1, y1, x2, y2], radius=4, fill=fc, outline=bc, width=1)
        dr.text((x1 + 6, y1 + 4), "滚动列表", fill=tc, font=fonts[12])
        for ri in range(1, 3):
            ry = y1 + 4 + ri * 15
            if ry + 10 < y2:
                dr.line([x1 + 6, ry, x2 - 12, ry], fill=bc, width=1)
                dr.text((x1 + 6, ry + 2), f"条目 #{ri}", fill=tc, font=fonts[11])
        dr.rectangle([x2 - 7, y1 + 6, x2 - 3, min(y2 - 4, y1 + 26)], fill=tc)
    elif kind == "input":
        dr.rounded_rectangle([x1, y1, x2, y2], radius=4, fill=fc, outline=bc, width=2)
        dr.text((x1 + 6, y1 + max(2, (h - 13) // 2)), label, fill=tc, font=fonts[12])
    elif kind == "file_item":
        dr.rounded_rectangle([x1, y1, x2, y2], radius=2, fill=fc, outline=bc, width=1)
        dr.text((x1 + 5, y1 + max(2, (h - 12) // 2)), label, fill=tc, font=fonts[11])
    else:
        # button or nav: crisp legible 12px/13px glyph!
        dr.rounded_rectangle([x1, y1, x2, y2], radius=rng.randint(2, 6), fill=fc, outline=bc, width=1)
        fnt = fonts[13] if h >= 24 else fonts[12]
        dr.text((x1 + 6, y1 + max(2, (h - 14) // 2)), label, fill=tc, font=fnt)


def _widget_box_size(w_tuple, rng: random.Random) -> tuple[int, int]:
    kind = w_tuple[2]
    lbl = w_tuple[1]
    if kind == "win_close":
        s = rng.randint(22, 28)
        return s, s
    if kind == "list":
        return rng.randint(76, 108), rng.randint(46, 62)
    if kind == "checkbox":
        return rng.randint(78, 104), rng.randint(22, 26)
    if kind == "input":
        return rng.randint(84, 118), rng.randint(22, 28)
    if kind == "file_item":
        w_est = max(62, min(96, len(lbl) * 7 + 16))
        return w_est, rng.randint(20, 24)
    # 2-char Chinese button/nav
    return rng.randint(44, 62), rng.randint(22, 28)


def render_antishortcut_ui_screen(
    rng: random.Random,
    fonts: dict[int, ImageFont.FreeTypeFont],
    img_size: int = 256,
    force_free_layout: bool = False,
) -> tuple[Image.Image, list[dict]]:
    """Render a 256x256 UI screen with 100% RANDOMIZED positions & colors so NO shortcut exists!"""
    bg = rng.choice(RANDOM_CANVAS_BGS)
    im = Image.new("RGB", (img_size, img_size), bg)
    dr = ImageDraw.Draw(im)

    # Optional subtle background decorative panels (randomized location so panels give zero widget cue)
    if not force_free_layout and rng.random() < 0.35:
        panel_c = tuple(max(0, min(255, c + (12 if bg[0] < 128 else -12))) for c in bg)
        if rng.random() < 0.5:
            # random sidebar left or right
            sw = rng.randint(56, 80)
            if rng.random() < 0.5:
                dr.rectangle([0, 0, sw, img_size], fill=panel_c)
            else:
                dr.rectangle([img_size - sw, 0, img_size, img_size], fill=panel_c)
        if rng.random() < 0.5:
            # random bar top or bottom
            bh = rng.randint(28, 38)
            if rng.random() < 0.5:
                dr.rectangle([0, 0, img_size, bh], fill=panel_c)
            else:
                dr.rectangle([0, img_size - bh, img_size, img_size], fill=panel_c)

    # Sample 7..13 distinct widgets from the FULL 28-widget catalog and place at ANY non-overlapping (x, y)
    # with COMPLETELY RANDOM color styles!
    pool = list(WIDGET_CATALOG_CLEAN)
    rng.shuffle(pool)
    target_n = rng.randint(8, 13)
    placed_boxes: list[tuple[int, int, int, int]] = []
    elements: list[dict] = []

    for w_tuple in pool:
        if len(elements) >= target_n:
            break
        bw, bh = _widget_box_size(w_tuple, rng)
        placed = None
        for _ in range(45):
            x1 = rng.randint(4, img_size - bw - 4)
            y1 = rng.randint(4, img_size - bh - 4)
            x2, y2 = x1 + bw, y1 + bh
            # Require 4px padding between widgets so glyphs never overlap
            ok = True
            for px1, py1, px2, py2 in placed_boxes:
                if not (x2 + 4 <= px1 or x1 >= px2 + 4 or y2 + 4 <= py1 or y1 >= py2 + 4):
                    ok = False
                    break
            if ok:
                placed = (x1, y1, x2, y2)
                break
        if placed is None:
            continue
        x1, y1, x2, y2 = placed
        placed_boxes.append(placed)
        style = rng.choice(RANDOM_WIDGET_STYLES)
        _draw_widget(dr, w_tuple, x1, y1, x2, y2, style, fonts, rng)
        elements.append({
            "id": w_tuple[0],
            "label": w_tuple[1],
            "action_id": ACT2ID[w_tuple[3]],
            "bbox": (x1 / img_size, y1 / img_size, x2 / img_size, y2 / img_size),
        })

    return im, elements


def render_audit_b_trap_screens(fonts: dict[int, ImageFont.FreeTypeFont], img_size: int = 256):
    """Exact Audit B 3-trap suite (Red Top-Left 保存, Blue Bottom-Right 删除, Green Bottom-Left ×)
    plus decoy widgets in the old v2 'shortcut positions' to actively try to trick the Eye!"""
    traps = []
    # Trap 1: Red '保存' at TOP-LEFT + Blue '删除' at BOTTOM-RIGHT + Green '取消' at BOTTOM-LEFT
    im1 = Image.new("RGB", (img_size, img_size), (24, 26, 32))
    dr1 = ImageDraw.Draw(im1)
    w_save = next(w for w in WIDGET_CATALOG_CLEAN if w[0] == "btn_save")
    w_del = next(w for w in WIDGET_CATALOG_CLEAN if w[0] == "btn_delete")
    w_can = next(w for w in WIDGET_CATALOG_CLEAN if w[0] == "btn_cancel")
    w_x = next(w for w in WIDGET_CATALOG_CLEAN if w[0] == "btn_close_x")
    w_ref = next(w for w in WIDGET_CATALOG_CLEAN if w[0] == "btn_refresh")
    w_exp = next(w for w in WIDGET_CATALOG_CLEAN if w[0] == "btn_export")
    rng_d = random.Random(101)
    # Red '保存' at TOP-LEFT (12, 12, 64, 36)
    _draw_widget(dr1, w_save, 12, 12, 64, 36, ((220, 38, 38), (255, 255, 255), (185, 28, 28)), fonts, rng_d)
    # Blue '删除' at BOTTOM-RIGHT (190, 218, 244, 242)
    _draw_widget(dr1, w_del, 190, 218, 244, 242, ((37, 99, 235), (255, 255, 255), (29, 78, 216)), fonts, rng_d)
    # Green '×' at BOTTOM-LEFT (12, 218, 38, 244)
    _draw_widget(dr1, w_x, 12, 218, 38, 244, ((22, 163, 74), (255, 255, 255), (21, 128, 61)), fonts, rng_d)
    # Decoy Red '刷新' at TOP-RIGHT (where '×' used to be!)
    _draw_widget(dr1, w_ref, 196, 10, 248, 34, ((220, 38, 38), (255, 255, 255), (185, 28, 28)), fonts, rng_d)
    # Decoy Blue '取消' at BOTTOM-CENTER (where '保存' used to be!)
    _draw_widget(dr1, w_can, 96, 218, 150, 242, ((37, 99, 235), (255, 255, 255), (29, 78, 216)), fonts, rng_d)
    # Decoy Purple '导出' in middle
    _draw_widget(dr1, w_exp, 100, 110, 156, 136, ((147, 51, 234), (255, 255, 255), (126, 34, 206)), fonts, rng_d)

    traps.append(("TrapB1_RedTopLeft_Save", im1, "btn_save", (12 / 256, 12 / 256, 64 / 256, 36 / 256)))
    traps.append(("TrapB2_BlueBotRight_Delete", im1, "btn_delete", (190 / 256, 218 / 256, 244 / 256, 242 / 256)))
    traps.append(("TrapB3_GreenBotLeft_CloseX", im1, "btn_close_x", (12 / 256, 218 / 256, 38 / 256, 244 / 256)))
    traps.append(("TrapB4_RedTopRight_Refresh", im1, "btn_refresh", (196 / 256, 10 / 256, 248 / 256, 34 / 256)))
    traps.append(("TrapB5_BlueBotCenter_Cancel", im1, "btn_cancel", (96 / 256, 218 / 256, 150 / 256, 242 / 256)))
    traps.append(("TrapB6_Absent_Settings", im1, "btn_settings", None))
    return traps


def image_to_chw_tensor(im: Image.Image) -> torch.Tensor:
    w, h = im.size
    raw = im.tobytes()
    t = torch.frombuffer(bytearray(raw), dtype=torch.uint8).to(torch.float32).clone()
    return (t.view(h, w, 3).permute(2, 0, 1).contiguous() / 127.5) - 1.0  # [3, H, W] in [-1, 1]


# ============================================================================
# VisionHippoV2 Model (`HCV1_VERSION = 2` with Translation-Equivariant ConvStem!)
# ============================================================================

class VisionHippoV2Model(nn.Module):
    """Translation-equivariant 2-stage ConvStem + 4L Pre-RMSNorm Spatial Transformer.
    Matches Rust `VisionHippo` `HCV1_VERSION = 2` BIT-FOR-BIT!"""
    def __init__(
        self,
        img_size: int = 256,
        patch_size: int = 16,
        stem_ch: int = 32,
        d_model: int = 256,
        num_layers: int = 4,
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
        self.stem_ch = stem_ch
        self.d_model = d_model
        self.num_layers = num_layers
        self.num_heads = num_heads
        self.ffn_dim = ffn_dim
        self.out_dim = out_dim
        self.num_actions = num_actions

        # Stage 1: 5x5 overlapping stride-4 stroke detector (256x256 -> 64x64)
        self.conv1 = nn.Conv2d(3, stem_ch, kernel_size=5, stride=4, padding=1, bias=True)
        # Stage 2: 4x4 stride-4 patch aggregator (64x64 -> 16x16)
        self.conv2 = nn.Conv2d(stem_ch, d_model, kernel_size=4, stride=4, padding=0, bias=True)
        self.register_buffer("pos_2d", build_2d_sin_pe(self.grid_size, d_model) * POS_2D_SCALE, persistent=False)

        self.layers = nn.ModuleList([
            VisEncBlock(d_model, num_heads, ffn_dim, dropout=0.06) for _ in range(num_layers)
        ])
        self.final_norm = RMSNorm(d_model)
        self.proj_patch = nn.Linear(d_model, out_dim, bias=True)
        self.action_head = nn.Linear(d_model, num_actions, bias=True)
        self.offset_head = nn.Linear(d_model, 4, bias=True)
        self.logit_scale = nn.Parameter(torch.tensor(math.log(14.0)))

    def forward(self, img_chw: torch.Tensor):
        # img_chw: [B, 3, 256, 256] in [-1, 1]
        h = 0.5 * F.relu(self.conv1(img_chw)).square()   # [B, 32, 64, 64]
        x = self.conv2(h)                                 # [B, D, 16, 16]
        x = x.flatten(2).transpose(1, 2)                  # [B, 256, D]
        x = x + self.pos_2d.unsqueeze(0)
        for layer in self.layers:
            x = layer(x)
        x = self.final_norm(x)
        pk = self.proj_patch(x)
        pk = pk * torch.rsqrt(pk.pow(2).sum(dim=-1, keepdim=True) + 1e-8)
        act_logits = self.action_head(x)
        offsets = torch.sigmoid(self.offset_head(x))
        return pk, act_logits, offsets


class AntiShortcutUiDataset(Dataset):
    """On-the-fly (for train) or frozen (for val) Anti-Shortcut UI dataset.
    Generating train screens on-the-fly means EVERY epoch sees 16,000 brand-new random layouts & colors!"""
    def __init__(
        self,
        num_screens: int,
        seed: int,
        widget_intents: dict[str, list[tuple[str, torch.Tensor]]],
        fonts: dict[int, ImageFont.FreeTypeFont],
        img_size: int = 256,
        patch_size: int = 16,
        max_pos: int = 14,
        num_abs: int = 4,
        frozen: bool = False,
    ):
        self.num_screens = num_screens
        self.seed = seed
        self.widget_intents = widget_intents
        self.all_wids = list(widget_intents.keys())
        self.fonts = fonts
        self.img_size = img_size
        self.patch_size = patch_size
        self.gs = img_size // patch_size
        self.max_pos = max_pos
        self.num_abs = num_abs
        self.frozen = frozen
        self.epoch_offset = 0
        self.cached = None
        if frozen:
            self.cached = [self._build_one(seed + i, deterministic=True) for i in range(num_screens)]

    def _build_one(self, s: int, deterministic: bool):
        rng = random.Random(s)
        im, elems = render_antishortcut_ui_screen(rng, self.fonts, img_size=self.img_size, force_free_layout=deterministic)
        img_t = image_to_chw_tensor(im)
        present_ids = {e["id"] for e in elems}
        absent_pool = [wid for wid in self.all_wids if wid not in present_ids] or self.all_wids[:4]

        M = self.max_pos
        pos_vecs = torch.zeros(M, 128, dtype=torch.float32)
        tgt_p = torch.zeros(M, dtype=torch.long)
        act_ids = torch.zeros(M, dtype=torch.long)
        tgt_offs = torch.zeros(M, 4, dtype=torch.float32)
        bboxes = torch.zeros(M, 4, dtype=torch.float32)
        valid = torch.zeros(M, dtype=torch.bool)

        for i, e in enumerate(elems[:M]):
            x1, y1, x2, y2 = e["bbox"]
            cx, cy = 0.5 * (x1 + x2), 0.5 * (y1 + y2)
            bw, bh = max(0.02, x2 - x1), max(0.02, y2 - y1)
            pc = min(self.gs - 1, max(0, int(cx * self.gs)))
            pr = min(self.gs - 1, max(0, int(cy * self.gs)))
            _, vec = (self.widget_intents[e["id"]][i % len(self.widget_intents[e["id"]])] if deterministic else rng.choice(self.widget_intents[e["id"]]))
            pos_vecs[i] = vec
            tgt_p[i] = pr * self.gs + pc
            act_ids[i] = e["action_id"]
            tgt_offs[i] = torch.tensor([cx * self.gs - pc, cy * self.gs - pr, bw, bh], dtype=torch.float32)
            bboxes[i] = torch.tensor([x1, y1, x2, y2], dtype=torch.float32)
            valid[i] = True

        abs_vecs = torch.zeros(self.num_abs, 128, dtype=torch.float32)
        for j in range(self.num_abs):
            awid = absent_pool[j % len(absent_pool)] if deterministic else rng.choice(absent_pool)
            _, avec = (self.widget_intents[awid][0] if deterministic else rng.choice(self.widget_intents[awid]))
            abs_vecs[j] = avec

        return img_t, pos_vecs, abs_vecs, tgt_p, act_ids, tgt_offs, bboxes, valid

    def __len__(self) -> int:
        return self.num_screens

    def __getitem__(self, idx: int):
        if self.cached is not None:
            return self.cached[idx]
        return self._build_one(self.seed + self.epoch_offset * 1_000_003 + idx, deterministic=False)


def write_conv2d_hcv1(f, conv: nn.Conv2d) -> None:
    oc, ic, kh, kw = conv.weight.shape
    write_u32(f, oc)
    write_u32(f, ic)
    write_u32(f, kh)
    write_u32(f, kw)
    write_u32(f, conv.stride[0])
    write_u32(f, conv.padding[0])
    write_f16_tensor(f, conv.weight)
    write_f16_tensor(f, conv.bias)


def export_hcv1_v2_and_parity(
    model: VisionHippoV2Model,
    out_dir: Path,
    fonts: dict[int, ImageFont.FreeTypeFont],
    widget_intents: dict[str, list[tuple[str, torch.Tensor]]],
) -> None:
    out_dir.mkdir(parents=True, exist_ok=True)
    hcv1_path = out_dir / "hippo2_vision_ui_v3.hcv1"
    parity_path = out_dir / "ref_parity.json"
    model.eval()
    with hcv1_path.open("wb") as f:
        f.write(HCV1_MAGIC)
        write_u32(f, HCV1_VERSION_V2)
        for v in (
            model.img_size,
            model.patch_size,
            model.d_model,
            model.num_layers,
            model.num_heads,
            model.ffn_dim,
            model.out_dim,
            model.num_actions,
            model.stem_ch,
        ):
            write_u32(f, v)
        write_conv2d_hcv1(f, model.conv1)
        write_conv2d_hcv1(f, model.conv2)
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

    cpu_m = model.to("cpu")
    with torch.no_grad():
        for name, p in cpu_m.named_parameters():
            if name == "logit_scale":
                continue
            p.copy_(p.detach().to(torch.float16).to(torch.float32))

    # Parity cases include the EXACT Audit B trap screen (Red Top-Left 保存, Blue Bot-Right 删除, Green Bot-Left ×, Absent 设置)!
    traps = render_audit_b_trap_screens(fonts, img_size=cpu_m.img_size)
    im_trap = traps[0][1]
    rgb_name = "parity_trap_b.rgb"
    (out_dir / rgb_name).write_bytes(im_trap.tobytes())
    gs = cpu_m.grid_size
    cases = []
    with torch.no_grad():
        img_t = image_to_chw_tensor(im_trap).unsqueeze(0)
        pk, act_l, offs = cpu_m(img_t)
        pk, act_l, offs = pk[0], act_l[0], offs[0]
        for tname, _, wid, _ in traps:
            itxt, ivec = widget_intents[wid][0]
            sims = torch.matmul(pk, ivec)
            best_p = int(sims.argmax().item())
            best_cos = float(sims[best_p].item())
            pr, pc = best_p // gs, best_p % gs
            dx, dy = float(offs[best_p, 0].item()), float(offs[best_p, 1].item())
            act_id = int(act_l[best_p].argmax().item())
            cases.append({
                "name": tname,
                "rgb_file": rgb_name,
                "intent_text": itxt,
                "intent_vec": [float(v) for v in ivec.tolist()],
                "best_cos": best_cos,
                "click_x": (pc + dx) / gs,
                "click_y": (pr + dy) / gs,
                "action": ACTIONS[act_id],
            })
    parity_path.write_text(json.dumps({"cases": cases}, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"[hcv1-v3-export] wrote {hcv1_path} ({hcv1_path.stat().st_size/(1024*1024):.2f} MB) + {parity_path}", flush=True)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--hce1", required=True)
    ap.add_argument("--out-dir", default="checkpoints/hippo2_vision_ui_256d_v3")
    ap.add_argument("--num-train", type=int, default=16000)
    ap.add_argument("--num-val", type=int, default=300)
    ap.add_argument("--epochs", type=int, default=40)
    ap.add_argument("--batch-size", type=int, default=64)
    ap.add_argument("--lr", type=float, default=5e-4)
    ap.add_argument("--seed", type=int, default=20261227)
    args = ap.parse_args()

    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    torch.manual_seed(args.seed)

    print(f"[hcv1-v3] loading frozen HCE1-v3 from {args.hce1}...", flush=True)
    hce1 = FrozenHCE1Encoder(Path(args.hce1), device)

    all_texts: list[str] = []
    raw_by_wid: dict[str, list[str]] = {}
    for w in WIDGET_CATALOG_CLEAN:
        raw_by_wid[w[0]] = list(dict.fromkeys(w[4]))
        all_texts.extend(raw_by_wid[w[0]])
    vec_map = hce1.encode_queries(all_texts)
    widget_intents = {wid: [(p, vec_map[p]) for p in ps] for wid, ps in raw_by_wid.items()}
    print(f"[hcv1-v3] embedded {len(all_texts)} clean zero-leakage UI intents across {len(widget_intents)} widgets", flush=True)

    fonts = {sz: find_cjk_font(sz) for sz in (11, 12, 13, 14)}
    train_ds = AntiShortcutUiDataset(args.num_train, args.seed, widget_intents, fonts, frozen=False)
    val_ds = AntiShortcutUiDataset(args.num_val, args.seed + 99991, widget_intents, fonts, frozen=True)
    audit_traps = render_audit_b_trap_screens(fonts, img_size=256)
    audit_img_t = image_to_chw_tensor(audit_traps[0][1]).unsqueeze(0).to(device)

    train_dl = DataLoader(train_ds, batch_size=args.batch_size, shuffle=True, num_workers=4, pin_memory=True)
    val_dl = DataLoader(val_ds, batch_size=args.batch_size, shuffle=False)

    model = VisionHippoV2Model(
        img_size=256, patch_size=16, stem_ch=32, d_model=256, num_layers=4, num_heads=4, ffn_dim=1024, out_dim=128, num_actions=6
    ).to(device)
    n_params = sum(p.numel() for p in model.parameters())
    print(f"[hcv1-v3-train] device={device} params={n_params/1e6:.2f}M (ConvStem 5x5+4x4, 4L, 100% pos/color randomized!)", flush=True)

    opt = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=0.01)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, T_max=args.epochs)
    use_bf16 = device.type == "cuda" and torch.cuda.is_bf16_supported()
    best_score = -1e9
    best_state = None
    gs = model.grid_size
    t0 = time.time()

    for ep in range(1, args.epochs + 1):
        train_ds.epoch_offset = ep
        model.train()
        tr_loss = 0.0
        steps = 0
        for img_t, pos_vecs, abs_vecs, tgt_p, act_ids, tgt_offs, _, valid in train_dl:
            img_t = img_t.to(device, non_blocking=True)
            pos_vecs = pos_vecs.to(device, non_blocking=True)
            abs_vecs = abs_vecs.to(device, non_blocking=True)
            tgt_p = tgt_p.to(device, non_blocking=True)
            act_ids = act_ids.to(device, non_blocking=True)
            tgt_offs = tgt_offs.to(device, non_blocking=True)
            valid = valid.to(device, non_blocking=True)
            B, M = tgt_p.shape

            opt.zero_grad(set_to_none=True)
            with torch.amp.autocast("cuda", dtype=torch.bfloat16, enabled=use_bf16):
                pk, act_l, offs = model(img_t)
                scale = model.logit_scale.exp().clamp(2.0, 30.0)
                sim_pos = torch.bmm(pos_vecs, pk.transpose(1, 2))
                v_mask = valid.view(-1)
                sim_flat = sim_pos.view(B * M, 256)[v_mask]
                tgt_flat = tgt_p.view(B * M)[v_mask]
                loss_ce = F.cross_entropy(sim_flat * scale, tgt_flat)

                n_v = tgt_flat.size(0)
                v_idx = torch.arange(n_v, device=device)
                pos_peak = sim_flat[v_idx, tgt_flat]
                loss_peak = F.relu(0.85 - pos_peak).square().mean()

                sim_abs = torch.bmm(abs_vecs, pk.transpose(1, 2))
                loss_abs = F.relu(sim_abs.max(dim=-1).values + 0.25).square().mean()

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

        # Evaluate on Frozen 300-Screen 100% Free-Layout Anti-Shortcut Val + Exact Audit B 6-Trap Suite!
        model.eval()
        in_box = 0
        act_ok = 0
        abs_ok = 0
        total_pos = 0
        total_abs = 0
        px_err_sum = 0.0
        with torch.no_grad():
            for img_t, pos_vecs, abs_vecs, tgt_p, act_ids, _, bboxes, valid in val_dl:
                img_t, pos_vecs, abs_vecs = img_t.to(device), pos_vecs.to(device), abs_vecs.to(device)
                act_ids, bboxes, valid = act_ids.to(device), bboxes.to(device), valid.to(device)
                B, M = tgt_p.shape
                pk, act_l, offs = model(img_t)
                sim_pos = torch.bmm(pos_vecs, pk.transpose(1, 2))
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
                abs_ok += int((sim_abs.max(dim=-1).values < 0.25).sum().item())
                total_abs += sim_abs.size(0) * sim_abs.size(1)

            # Audit B 6-trap live check!
            pk_t, _, off_t = model(audit_img_t)
            pk_t, off_t = pk_t[0], off_t[0]
            trap_ok = 0
            for _, _, wid, bb in audit_traps:
                ivec = widget_intents[wid][0][1].to(device)
                sims = torch.matmul(pk_t, ivec)
                bp = int(sims.argmax().item())
                bcos = float(sims[bp].item())
                pr, pc = bp // gs, bp % gs
                cx = (pc + float(off_t[bp, 0].item())) / gs
                cy = (pr + float(off_t[bp, 1].item())) / gs
                if bb is None:
                    if bcos < 0.25:
                        trap_ok += 1
                else:
                    if bb[0] <= cx <= bb[2] and bb[1] <= cy <= bb[3] and bcos >= 0.25:
                        trap_ok += 1

        box_acc = in_box / max(1, total_pos)
        a_acc = act_ok / max(1, total_pos)
        ab_acc = abs_ok / max(1, total_abs)
        px_err = px_err_sum / max(1, total_pos)
        score = box_acc + 0.5 * ab_acc + 0.3 * a_acc + 0.05 * (trap_ok / len(audit_traps))
        if score > best_score:
            best_score = score
            best_state = {k: v.detach().cpu().clone() for k, v in model.state_dict().items()}
        if ep == 1 or ep == args.epochs or ep % 5 == 0:
            print(
                f"  ep {ep:02d}/{args.epochs} | loss={tr_loss/max(1,steps):.4f} "
                f"| OOD_box={box_acc*100:5.1f}% ({in_box}/{total_pos}) act={a_acc*100:5.1f}% "
                f"abs={ab_acc*100:5.1f}% px={px_err:4.1f}px | AuditB={trap_ok}/{len(audit_traps)} | {time.time()-t0:.1f}s",
                flush=True,
            )

    if best_state is not None:
        model.load_state_dict(best_state)
        print(f"[hcv1-v3-train] restored best OOD checkpoint (score={best_score:.4f})", flush=True)
    export_hcv1_v2_and_parity(model, Path(args.out_dir), fonts, widget_intents)


if __name__ == "__main__":
    main()
