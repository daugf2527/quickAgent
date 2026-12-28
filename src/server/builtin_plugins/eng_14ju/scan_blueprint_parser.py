#!/usr/bin/env python3
"""Smart multi-crop VLM + intranet PaddleOCR-VL parser for scanned / vector-outlined engineering PDF blueprints.

Zero external pip dependencies beyond Python stdlib + poppler CLI (`pdfinfo`/`pdftotext`/`pdftoppm`).
Supports:
  1. Primary: Bailian / OpenAI-compatible VLM configured via env vars or `QUICKAGENT_TOKEN_PLAN_CONFIG`
     (never hardcodes or prints any API key).
  2. High-speed intranet fallback: PaddleOCR VL API (`POST /parse`, default `OCR_API_URL` or
     `http://10.83.252.2:18071`) for offline / air-gapped parsing.
"""
from __future__ import annotations

import argparse
import base64
import concurrent.futures
import json
import mimetypes
import os
import re
import subprocess
import time
import urllib.error
import urllib.request
import uuid
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any


DEFAULT_CONFIG_PATH = Path.home() / ".config" / "14ju-qianwen-token-plan.json"
DEFAULT_OCR_API_URL = "http://10.83.252.2:18012/v1"
DEFAULT_GLM_OCR_MODEL = "glm-ocr"
DEFAULT_GLM_OCR_MAX_TOKENS = 4096
DEFAULT_VLM_BASE_URL = "https://dashscope.aliyuncs.com/compatible-mode/v1"
NATIVE_TEXT_MIN_CHARS = 80
NATIVE_TEXT_MIN_DENSITY = 1.5

REQUIRED_KEYS = (
    "drawing_title",
    "drawing_no",
    "design_stage",
    "scale",
    "cavern_dimensions",
    "technical_notes",
    "support_params",
    "quantities_table",
)

ESTIMATED_PRICE_CNY_PER_1M = {
    "deepseek-v4.1-flash": {"input": 1.0, "output": 4.0},
    "qwen3.6-flash": {"input": 0.5, "output": 2.0},
    "qwen-vl-max": {"input": 3.0, "output": 9.0},
    "qwen4-max": {"input": 4.0, "output": 16.0},
}

SYSTEM_PROMPT = (
    "你是水利水电地下工程CAD施工蓝图高精度结构化解析专家。"
    "你会同时收到同一张工程蓝图的多张局部/全图高清图像（第1张为整页缩略图，第2张为右下角图签高清特写，"
    "其余为图面不同区域的重叠高清单切块）。\n"
    "请严格依据图片中实际可见的清晰文字进行抽取，严禁猜测或编造未看清的数字！\n"
    "若同一内容在多个切片中重复出现，请去重合并；若某字段在当前页确实不存在，字符串返回 \"\"，数组返回 []。"
)

USER_PROMPT_TEMPLATE = """请对这页工程蓝图（共 {num_images} 张图像，说明如下：{image_manifest}）进行全量结构化信息提取，严格输出单个合法 JSON 对象，字段定义如下：
{{
  "drawing_title": "图签中的完整图名（含子工程名与分幅号如(1/3)，若有单页大标题也可补充）",
  "drawing_no": "图签中的图号（如 202E63-04-06-04R、202Z63-02-54，注意区分字母Z/E/R与数字2，切勿把设计证号A142000843误当图号）",
  "design_stage": "设计阶段与专业（如 施工详图 水工部分、招标设计 水工部分）",
  "scale": "图签中的比例及图面主要比例（如 如注 / 1:500, 1:100, 1:50）",
  "cavern_dimensions": {{
    "section_shape": "断面型式（如 城门洞型 / 圆形 / 马蹄形，无则空串）",
    "width_m": "开挖宽度数值（米；仅当当前页包含横断面/横剖面/平面图能够直接度量横向开挖跨度时填写；若仅为沿轴线纵剖面/纵断面，水平向为洞长或柱距/孔跨间距，严禁填入 width_m，须留空串 \"\"）",
    "height_m": "开挖高度数值（米，无则空串）",
    "diameter_m": "圆形洞/竖井直径数值（米，无则空串）",
    "area_m2": "开挖断面积（m²，无则空串）",
    "length_or_depth_m": "洞长或井深（米，无则空串）",
    "elevation_range": "高程范围（如 EL357.531~EL328.413，无则空串）",
    "slope": "纵坡或倾角（无则空串）"
  }},
  "technical_notes": [
    "按编号完整逐条提取图面《说明》或《注》中的所有设计技术要求条款（保留编号与精确规范号/参数，如 '1、...' '8、...'）"
  ],
  "support_params": [
    {{
      "section_name": "断面或部位名称（如 A类支护断面 / 1-1 E型断面 / 平段C型断面）",
      "rock_class": "围岩类别（如 Ⅱ类围岩 / Ⅲ类围岩 / Ⅳ类围岩 / Ⅴ类围岩，无则空串）",
      "bolt_spec": "锚杆/锚索/锁口锚杆规格（含直径、间距、长度、外露或倾角等）",
      "shotcrete_spec": "喷混凝土与钢筋网规格（如 喷C25混凝土厚10cm / 15cm厚挂网喷混凝土 Φ6@20×20）",
      "steel_arch_spec": "钢支撑/型钢拱架规格（如 I20a型钢拱架@100 / I14工字钢@100，无则空串）",
      "grouting_or_drainage": "灌浆孔/排水孔/连接筋等其它支护参数（无则空串）"
    }}
  ],
  "quantities_table": [
    {{
      "table_title": "所属表名（如 工程量表、控制点坐标表、主要工程量表）",
      "item": "项目名称（或点号）",
      "spec": "规格/型号（无则空串）",
      "unit": "单位（如 m³、t、根、m，无则空串）",
      "quantity": "数量（精确数值或坐标）",
      "remark": "备注（含高程或附注，无则空串）"
    }}
  ],
  "raw_text": "图面关键标注与说明文字摘要"
}}

要求：只输出 JSON，不要包含 Markdown 解释文字。"""


@dataclass
class PageDensityInfo:
    page: int
    width_pt: float
    height_pt: float
    rotation: int
    visual_width_pt: float
    visual_height_pt: float
    text_chars: int
    char_density_per_10k_pt2: float
    classification: str  # native_text | low_text_mixed | scanned_or_vector


@dataclass
class CropArtifact:
    role: str
    path: str
    width_px: int
    height_px: int
    size_bytes: int
    bbox_norm: tuple[float, float, float, float]


def parse_page_spec(raw: list[str] | str | None, total_pages: int | None = None) -> list[int] | None:
    """Parse flexible 1-based page specs like '1-3,5' or ['1', '2-4']."""
    if raw is None:
        return None
    tokens: list[str] = []
    if isinstance(raw, str):
        tokens = [t.strip() for t in re.split(r"[\s,，]+", raw.strip()) if t.strip()]
    else:
        for item in raw:
            tokens.extend(t.strip() for t in re.split(r"[\s,，]+", str(item).strip()) if t.strip())
    if not tokens:
        return None
    pages: list[int] = []
    seen: set[int] = set()
    for tok in tokens:
        m_rng = re.fullmatch(r"(\d+)\s*[-~至]\s*(\d+)", tok)
        if m_rng:
            start, end = int(m_rng.group(1)), int(m_rng.group(2))
            if start > end:
                start, end = end, start
            for p in range(max(1, start), end + 1):
                if total_pages is not None and p > total_pages:
                    continue
                if p not in seen:
                    seen.add(p)
                    pages.append(p)
        elif tok.isdigit():
            p = int(tok)
            if p >= 1 and (total_pages is None or p <= total_pages) and p not in seen:
                seen.add(p)
                pages.append(p)
        else:
            raise ValueError(f"Invalid page range token: {tok!r}")
    return pages


def _run_cmd(cmd: list[str], timeout: int = 60) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, capture_output=True, text=True, timeout=timeout, check=False)


def extract_native_page_text(pdf_path: str | Path, page: int, *, timeout: int = 30) -> str:
    """Extract embedded native text layer of a single 1-based PDF page via pdftotext."""
    txt_res = _run_cmd(["pdftotext", "-f", str(page), "-l", str(page), str(pdf_path), "-"], timeout=timeout)
    return (txt_res.stdout or "").strip() if txt_res.returncode == 0 else ""


def inspect_pdf_pages(pdf_path: str | Path) -> list[PageDensityInfo]:
    """Inspect every page's dimensions, rotation, and text density using pdfinfo + pdftotext."""
    pdf_str = str(pdf_path)
    info_res = _run_cmd(["pdfinfo", "-f", "1", "-l", "999", pdf_str], timeout=30)
    if info_res.returncode != 0:
        raise RuntimeError(f"pdfinfo failed: {info_res.stderr.strip()}")

    pages_count = 0
    sizes: dict[int, tuple[float, float]] = {}
    rots: dict[int, int] = {}
    for line in info_res.stdout.splitlines():
        m_cnt = re.match(r"^Pages:\s+(\d+)", line)
        if m_cnt:
            pages_count = int(m_cnt.group(1))
        m_sz = re.match(r"^Page\s+(\d+)\s+size:\s+([\d.]+)\s+x\s+([\d.]+)\s+pts", line)
        if m_sz:
            sizes[int(m_sz.group(1))] = (float(m_sz.group(2)), float(m_sz.group(3)))
        m_rot = re.match(r"^Page\s+(\d+)\s+rot:\s+(-?\d+)", line)
        if m_rot:
            rots[int(m_rot.group(1))] = int(m_rot.group(2)) % 360

    results: list[PageDensityInfo] = []
    for pno in range(1, pages_count + 1):
        w_pt, h_pt = sizes.get(pno, (1191.0, 842.0))
        rot = rots.get(pno, 0)
        vis_w, vis_h = (h_pt, w_pt) if rot in (90, 270) else (w_pt, h_pt)

        txt = extract_native_page_text(pdf_str, pno)
        chars = len(re.sub(r"\s+", "", txt))
        area_10k = max(0.01, (vis_w * vis_h) / 10000.0)
        density = round(chars / area_10k, 4)

        if chars >= NATIVE_TEXT_MIN_CHARS and density >= NATIVE_TEXT_MIN_DENSITY:
            cls = "native_text"
        elif chars >= 5:
            cls = "low_text_mixed"
        else:
            cls = "scanned_or_vector"

        results.append(
            PageDensityInfo(
                page=pno,
                width_pt=w_pt,
                height_pt=h_pt,
                rotation=rot,
                visual_width_pt=vis_w,
                visual_height_pt=vis_h,
                text_chars=chars,
                char_density_per_10k_pt2=density,
                classification=cls,
            )
        )
    return results


def _canvas_dims(vis_w_pt: float, vis_h_pt: float, scale_to: int) -> tuple[int, int]:
    if vis_w_pt >= vis_h_pt:
        w = scale_to
        h = max(1, int(round(scale_to * (vis_h_pt / vis_w_pt))))
    else:
        h = scale_to
        w = max(1, int(round(scale_to * (vis_w_pt / vis_h_pt))))
    return w, h


def _is_tile_blank(jpg_path: Path, min_bytes: int = 16000) -> bool:
    if not jpg_path.exists():
        return True
    if jpg_path.stat().st_size < min_bytes:
        return True
    return False


def _render_crop(
    pdf_path: Path,
    page: int,
    out_prefix: Path,
    scale_to: int,
    quality: int,
    crop_norm: tuple[float, float, float, float] | None,
    vis_w_pt: float,
    vis_h_pt: float,
) -> tuple[Path, int, int]:
    cw, ch = _canvas_dims(vis_w_pt, vis_h_pt, scale_to)
    cmd = [
        "pdftoppm",
        "-jpeg",
        "-jpegopt",
        f"quality={quality}",
        "-scale-to",
        str(scale_to),
        "-f",
        str(page),
        "-l",
        str(page),
        "-singlefile",
    ]
    if crop_norm is not None:
        x0, y0, x1, y1 = crop_norm
        px_x = max(0, int(round(x0 * cw)))
        px_y = max(0, int(round(y0 * ch)))
        px_w = max(64, min(cw - px_x, int(round((x1 - x0) * cw))))
        px_h = max(64, min(ch - px_y, int(round((y1 - y0) * ch))))
        cmd.extend(["-x", str(px_x), "-y", str(px_y), "-W", str(px_w), "-H", str(px_h)])
    else:
        px_w, px_h = cw, ch

    cmd.extend([str(pdf_path), str(out_prefix)])
    res = _run_cmd(cmd, timeout=60)
    jpg_path = Path(f"{out_prefix}.jpg")
    if res.returncode != 0 or not jpg_path.exists():
        raise RuntimeError(f"pdftoppm failed on page {page}: {res.stderr.strip()}")
    return jpg_path, px_w, px_h


def render_blueprint_crops(
    pdf_path: str | Path,
    page_info: PageDensityInfo,
    out_dir: str | Path,
    *,
    thumb_scale: int = 1400,
    title_scale: int = 4000,
    tile_scale: int = 3400,
    jpeg_quality: int = 84,
) -> list[CropArtifact]:
    """Render smart multi-crop JPEG set for one scanned/vector blueprint page."""
    pdf_p = Path(pdf_path)
    out_p = Path(out_dir)
    out_p.mkdir(parents=True, exist_ok=True)
    pno = page_info.page
    vw, vh = page_info.visual_width_pt, page_info.visual_height_pt
    landscape = vw >= vh

    crops_spec: list[tuple[str, int, int, tuple[float, float, float, float] | None]] = [
        ("full_thumb", thumb_scale, 78, None),
        (
            "title_block",
            title_scale,
            88,
            (0.54, 0.66, 1.00, 1.00) if landscape else (0.00, 0.68, 1.00, 1.00),
        ),
        ("tile_top_left", tile_scale, jpeg_quality, (0.00, 0.00, 0.56, 0.56)),
        ("tile_top_right", tile_scale, jpeg_quality, (0.44, 0.00, 1.00, 0.65)),
        ("tile_bottom_left", tile_scale, jpeg_quality, (0.00, 0.34, 0.58, 1.00)),
        ("tile_mid_right_table", tile_scale, jpeg_quality, (0.33, 0.42, 1.00, 0.88)),
    ]

    artifacts: list[CropArtifact] = []
    for role, sc, qual, bbox in crops_spec:
        prefix = out_p / f"p{pno:02d}_{role}"
        jpg_path, pw, ph = _render_crop(pdf_p, pno, prefix, sc, qual, bbox, vw, vh)
        if role.startswith("tile_") and _is_tile_blank(jpg_path):
            continue
        artifacts.append(
            CropArtifact(
                role=role,
                path=str(jpg_path),
                width_px=pw,
                height_px=ph,
                size_bytes=jpg_path.stat().st_size,
                bbox_norm=bbox if bbox is not None else (0.0, 0.0, 1.0, 1.0),
            )
        )
    return artifacts


def load_token_plan_config(config_path: str | Path | None = None) -> tuple[str, str]:
    """Load Bailian VLM base_url and api_key from env vars or QUICKAGENT_TOKEN_PLAN_CONFIG.

    Never prints, logs, or returns api_key in exception messages.
    """
    env_key = (
        os.environ.get("BAILIAN_VLM_API_KEY")
        or os.environ.get("DASHSCOPE_API_KEY")
        or os.environ.get("QUICKAGENT_VLM_API_KEY")
        or ""
    ).strip()
    env_base = (
        os.environ.get("BAILIAN_VLM_BASE_URL")
        or os.environ.get("DASHSCOPE_BASE_URL")
        or os.environ.get("QUICKAGENT_VLM_BASE_URL")
        or ""
    ).strip().rstrip("/")
    if env_key:
        return (env_base or DEFAULT_VLM_BASE_URL), env_key

    candidates: list[Path] = []
    if config_path:
        candidates.append(Path(config_path))
    for env_cfg in ("QUICKAGENT_TOKEN_PLAN_CONFIG", "SHIELD_V3_TOKEN_CFG"):
        raw = os.environ.get(env_cfg, "").strip()
        if raw:
            candidates.append(Path(raw))
    candidates.append(DEFAULT_CONFIG_PATH)

    for path in candidates:
        if not path.is_file():
            continue
        data = json.loads(path.read_text(encoding="utf-8"))
        base_url = str(data.get("base_url") or data.get("baseUrl") or "").strip().rstrip("/")
        api_key = str(data.get("api_key") or data.get("apiKey") or "").strip()
        if base_url and api_key:
            return base_url, api_key
    raise ValueError("No valid Bailian VLM credentials found in environment or QUICKAGENT_TOKEN_PLAN_CONFIG")


def _normalize_parsed_payload(obj: dict[str, Any], fallback_raw: str = "") -> dict[str, Any]:
    for k in REQUIRED_KEYS:
        if k not in obj:
            if k in ("technical_notes", "support_params", "quantities_table"):
                obj[k] = []
            elif k == "cavern_dimensions":
                obj[k] = {}
            else:
                obj[k] = ""
    if not isinstance(obj.get("cavern_dimensions"), dict):
        obj["cavern_dimensions"] = {}
    if "raw_text" not in obj:
        obj["raw_text"] = fallback_raw
    return obj


def _parse_json_lenient(raw: str) -> dict[str, Any]:
    text = (raw or "").strip()
    if text.startswith("```"):
        text = re.sub(r"^```(?:json)?\s*", "", text)
        text = re.sub(r"\s*```$", "", text)
    try:
        obj = json.loads(text)
    except json.JSONDecodeError:
        m = re.search(r"\{.*\}", text, re.S)
        if not m:
            raise ValueError(f"Model response did not contain valid JSON object: {text[:200]}")
        obj = json.loads(m.group(0))
    if not isinstance(obj, dict):
        raise ValueError("Parsed JSON root is not an object")
    return _normalize_parsed_payload(obj)


def _estimate_cost_cny(model: str, prompt_tokens: int, completion_tokens: int) -> float:
    rates = ESTIMATED_PRICE_CNY_PER_1M.get(model, {"input": 1.0, "output": 4.0})
    return round((prompt_tokens * rates["input"] + completion_tokens * rates["output"]) / 1_000_000.0, 6)


def _encode_multipart_file(field_name: str, file_path: Path, extra_fields: dict[str, str] | None = None) -> tuple[bytes, str]:
    boundary = f"----QuickAgentBlueprint{uuid.uuid4().hex}"
    parts: list[bytes] = []
    for k, v in (extra_fields or {}).items():
        parts.append(f"--{boundary}\r\n".encode("ascii"))
        parts.append(f'Content-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode("utf-8"))
    mime = mimetypes.guess_type(file_path.name)[0] or "application/octet-stream"
    parts.append(f"--{boundary}\r\n".encode("ascii"))
    parts.append(
        f'Content-Disposition: form-data; name="{field_name}"; filename="{file_path.name}"\r\n'
        f"Content-Type: {mime}\r\n\r\n".encode("utf-8")
    )
    parts.append(file_path.read_bytes())
    parts.append(f"\r\n--{boundary}--\r\n".encode("ascii"))
    return b"".join(parts), f"multipart/form-data; boundary={boundary}"


def _extract_text_from_ocr_response(resp_obj: Any) -> str:
    """Flatten heterogeneous PaddleOCR VL API JSON responses into plain text."""
    if isinstance(resp_obj, str):
        return resp_obj.strip()
    if isinstance(resp_obj, list):
        return "\n".join(filter(None, (_extract_text_from_ocr_response(x) for x in resp_obj)))
    if not isinstance(resp_obj, dict):
        return ""
    for key in ("markdown", "text", "content", "raw_text", "ocr_text"):
        val = resp_obj.get(key)
        if isinstance(val, str) and val.strip():
            return val.strip()
    for key in ("boxes", "data", "result", "results", "pages", "blocks", "items"):
        val = resp_obj.get(key)
        if val:
            nested = _extract_text_from_ocr_response(val)
            if nested:
                return nested
    return ""


def structure_blueprint_from_ocr_text(raw_text: str) -> dict[str, Any]:
    """Deterministic engineering extractor turning PaddleOCR VL text into canonical blueprint JSON."""
    text = (raw_text or "").strip()
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]

    drawing_title = ""
    for ln in lines:
        m_title = re.search(r"(?:图\s*名|图纸名称)[:：]?\s*(.+)", ln)
        if m_title:
            drawing_title = m_title.group(1).strip()
            break
    if not drawing_title:
        for ln in lines:
            if re.search(r"(?:开挖|支护|纵剖面|断面|布置|结构|衬砌|锚喷).*图", ln) and len(ln) <= 80:
                drawing_title = ln
                break

    drawing_no = ""
    m_dno = re.search(
        r"(?:图\s*号|图\s*纸\s*编\s*号)[:：]?\s*([A-Za-z0-9][A-Za-z0-9.\-/_]{2,32})",
        text,
    )
    if m_dno and re.search(r"\d", m_dno.group(1)):
        drawing_no = m_dno.group(1).strip().rstrip(".,;:")
    else:
        m_dno2 = re.search(r"\b(\d{3}[A-Z]\d{2}-\d{2}-\d{2}(?:-\d{2})?[A-Z]?)\b", text)
        if m_dno2:
            drawing_no = m_dno2.group(1)

    design_stage = ""
    m_stage = re.search(r"(施工详图|招标设计|技施设计|初设|可行性研究)(?:\s*[（(]?(?:水工|土建|机电)部分[）)]?)?", text)
    if m_stage:
        design_stage = m_stage.group(0).strip()

    scale = ""
    scales = re.findall(r"1\s*[:：]\s*\d+", text)
    if scales:
        scale = ", ".join(dict.fromkeys(s.replace("：", ":").replace(" ", "") for s in scales[:4]))
    elif "如注" in text:
        scale = "如注"

    cavern_dims: dict[str, str] = {
        "section_shape": "",
        "width_m": "",
        "height_m": "",
        "diameter_m": "",
        "area_m2": "",
        "length_or_depth_m": "",
        "elevation_range": "",
        "slope": "",
    }
    m_shape = re.search(r"(城门洞型|圆拱直墙型|马蹄形|圆形|矩形)", text)
    if m_shape:
        cavern_dims["section_shape"] = m_shape.group(1)
    m_wh = re.search(r"(\d+(?:\.\d+)?)\s*[mM米]?\s*[×xX*]\s*(\d+(?:\.\d+)?)\s*[mM米]", text)
    if m_wh:
        cavern_dims["width_m"] = m_wh.group(1)
        cavern_dims["height_m"] = m_wh.group(2)
    m_dia = re.search(r"(?:直径|内径|净径|Φ|φ)\s*(\d+(?:\.\d+)?)\s*[mM米](?!m)", text)
    if m_dia:
        cavern_dims["diameter_m"] = m_dia.group(1)
    m_area = re.search(r"(?:断面积|开挖面积)[^0-9]{0,8}(\d+(?:\.\d+)?)\s*(?:m2|m²|㎡)", text, re.I)
    if m_area:
        cavern_dims["area_m2"] = m_area.group(1)
    m_len = re.search(r"(?:全长|总长|洞长|井深)[^0-9]{0,8}(\d+(?:\.\d+)?)\s*[mM米](?!m)", text)
    if m_len:
        cavern_dims["length_or_depth_m"] = m_len.group(1)
    m_el = re.search(r"(?:EL\.?|高程)\s*(\d+(?:\.\d+)?)\s*[mM]?\s*[~～\-—至]\s*(?:EL\.?|高程)?\s*(\d+(?:\.\d+)?)\s*[mM]?", text, re.I)
    if m_el:
        cavern_dims["elevation_range"] = f"EL{m_el.group(1)}~EL{m_el.group(2)}"
    m_slope = re.search(r"(?:纵坡|坡度|i\s*=)\s*(\d+(?:\.\d+)?\s*%)", text, re.I)
    if m_slope:
        cavern_dims["slope"] = m_slope.group(1).replace(" ", "")

    technical_notes: list[str] = []
    for ln in lines:
        if re.match(r"^(?:\d+[、.．)]|[（(]\d+[）)])\s*\S{4,}", ln):
            technical_notes.append(ln)

    support_params: list[dict[str, str]] = []
    bolt_matches = re.findall(r"(?:系统)?(?:砂浆|中空|预应力)?锚[杆索][^。；\n]{2,45}", text)
    shot_matches = re.findall(r"(?:挂网)?喷(?:射)?\s*C\d+[^。；\n]{2,45}", text)
    arch_matches = re.findall(r"(?:I\d+[ab]?|型钢|工字钢|钢拱架)[^。；\n]{2,35}", text)
    rock_matches = re.findall(r"[ⅠⅡⅢⅣⅤI1-5]+类围岩", text)
    if bolt_matches or shot_matches or arch_matches:
        support_params.append(
            {
                "section_name": drawing_title or "主断面",
                "rock_class": "、".join(dict.fromkeys(rock_matches[:4])),
                "bolt_spec": "；".join(dict.fromkeys(m.strip() for m in bolt_matches[:3])),
                "shotcrete_spec": "；".join(dict.fromkeys(m.strip() for m in shot_matches[:3])),
                "steel_arch_spec": "；".join(dict.fromkeys(m.strip() for m in arch_matches[:3])),
                "grouting_or_drainage": "",
            }
        )

    return _normalize_parsed_payload(
        {
            "drawing_title": drawing_title,
            "drawing_no": drawing_no,
            "design_stage": design_stage,
            "scale": scale,
            "cavern_dimensions": cavern_dims,
            "technical_notes": technical_notes[:30],
            "support_params": support_params,
            "quantities_table": [],
            "raw_text": text,
        },
        fallback_raw=text,
    )


def _is_openai_glm_ocr_url(url: str) -> bool:
    """Return True when url targets an OpenAI-compatible vLLM/GLM-OCR endpoint (`/v1` or `/chat/completions`)."""
    raw = (url or "").strip().rstrip("/")
    return raw.endswith(("/v1", "/chat/completions"))


def _resolve_glm_ocr_url(explicit_url: str | None = None) -> str:
    for cand in (
        explicit_url,
        os.environ.get("GLM_OCR_BASE_URL"),
        os.environ.get("ANYDOC_GLM_BASE_URL"),
        os.environ.get("OCR_API_URL"),
    ):
        val = (cand or "").strip().rstrip("/")
        if val and _is_openai_glm_ocr_url(val):
            return val
    return DEFAULT_OCR_API_URL


def extract_blueprint_via_glm_ocr(
    crops: list[CropArtifact],
    *,
    base_url: str | None = None,
    model: str | None = None,
    api_key: str | None = None,
    max_tokens: int = DEFAULT_GLM_OCR_MAX_TOKENS,
    timeout: int = 90,
) -> dict[str, Any]:
    """Call intranet OpenAI-compatible GLM-OCR (`POST /v1/chat/completions`) on blueprint crops."""
    resolved_base = _resolve_glm_ocr_url(base_url)
    endpoint = (
        resolved_base
        if resolved_base.endswith("/chat/completions")
        else f"{resolved_base}/chat/completions"
    )
    resolved_model = (
        model
        or os.environ.get("GLM_OCR_MODEL")
        or os.environ.get("ANYDOC_GLM_MODEL")
        or DEFAULT_GLM_OCR_MODEL
    ).strip()
    resolved_key = (
        api_key
        if api_key is not None
        else (os.environ.get("GLM_OCR_API_KEY") or os.environ.get("ANYDOC_GLM_API_KEY") or "")
    ).strip()
    t0 = time.perf_counter()

    collected_texts: list[str] = []
    crop_errors: list[str] = []
    total_img_bytes = 0
    prompt_tokens_sum = 0
    completion_tokens_sum = 0
    total_tokens_sum = 0
    def _ocr_one(idx_crop: tuple[int, CropArtifact]):
        idx, c = idx_crop
        crop_path = Path(c.path)
        img_bytes = crop_path.read_bytes()
        img_len = len(img_bytes)
        mime = mimetypes.guess_type(crop_path.name)[0] or "image/jpeg"
        b64 = base64.b64encode(img_bytes).decode("ascii")
        payload = {
            "model": resolved_model,
            "messages": [
                {
                    "role": "user",
                    "content": [
                        {"type": "image_url", "image_url": {"url": f"data:{mime};base64,{b64}"}},
                        {"type": "text", "text": "Text Recognition:"},
                    ],
                }
            ],
            "temperature": 0.0,
            "max_tokens": max_tokens,
        }
        headers = {"Content-Type": "application/json", "Connection": "close"}
        if resolved_key:
            headers["Authorization"] = f"Bearer {resolved_key}"
        req = urllib.request.Request(
            endpoint,
            data=json.dumps(payload).encode("utf-8"),
            headers=headers,
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                parsed_resp = json.loads(resp.read().decode("utf-8", errors="replace"))
            choices = parsed_resp.get("choices") or []
            msg = (choices[0].get("message") or {}) if choices else {}
            txt = str(msg.get("content") or "").strip()
            usage = parsed_resp.get("usage") or {}
            return (
                idx,
                c.role,
                txt,
                "",
                img_len,
                int(usage.get("prompt_tokens") or 0),
                int(usage.get("completion_tokens") or 0),
                int(usage.get("total_tokens") or 0),
            )
        except Exception as exc:
            return (idx, c.role, "", f"{c.role}: {exc}", img_len, 0, 0, 0)

    max_workers = min(4, max(1, len(crops)))
    with concurrent.futures.ThreadPoolExecutor(max_workers=max_workers) as pool:
        results = sorted(pool.map(_ocr_one, enumerate(crops)), key=lambda item: item[0])

    for _idx, role, txt, crop_err, img_len, p_tok, c_tok, t_tok in results:
        total_img_bytes += img_len
        prompt_tokens_sum += p_tok
        completion_tokens_sum += c_tok
        total_tokens_sum += t_tok
        if txt:
            collected_texts.append(f"[{role}]\n{txt}")
        if crop_err:
            crop_errors.append(crop_err)

    if not collected_texts and crop_errors:
        raise RuntimeError(f"GLM-OCR API ({endpoint}) failed on all crops: {'; '.join(crop_errors[:3])}")

    merged_text = "\n\n".join(collected_texts)
    parsed = structure_blueprint_from_ocr_text(merged_text)
    latency_s = round(time.perf_counter() - t0, 3)
    return {
        "backend": "glm_ocr_intranet",
        "model": resolved_model,
        "endpoint": endpoint,
        "latency_s": latency_s,
        "image_count": len(crops),
        "image_bytes_total": total_img_bytes,
        "usage": {
            "prompt_tokens": prompt_tokens_sum,
            "completion_tokens": completion_tokens_sum,
            "total_tokens": total_tokens_sum,
            "image_tokens": 0,
            "text_tokens": 0,
            "reasoning_tokens": 0,
        },
        "estimated_cost_cny": 0.0,
        "crop_errors": crop_errors,
        "parsed": parsed,
    }


def extract_blueprint_via_paddle_ocr(
    crops: list[CropArtifact],
    *,
    ocr_api_url: str | None = None,
    timeout: int = 90,
) -> dict[str, Any]:
    """Call intranet OCR (prefers OpenAI-compatible GLM-OCR `/v1`, with legacy PaddleOCR `/parse` compatibility + GLM-OCR fallback)."""
    explicit = (ocr_api_url or "").strip().rstrip("/")
    env_glm = (os.environ.get("GLM_OCR_BASE_URL") or os.environ.get("ANYDOC_GLM_BASE_URL") or "").strip().rstrip("/")
    env_ocr = (os.environ.get("OCR_API_URL") or "").strip().rstrip("/")
    base_url = explicit or env_glm or env_ocr or DEFAULT_OCR_API_URL

    if _is_openai_glm_ocr_url(base_url):
        return extract_blueprint_via_glm_ocr(crops, base_url=base_url, timeout=timeout)

    endpoint = base_url if base_url.endswith("/parse") else f"{base_url}/parse"
    t0 = time.perf_counter()

    collected_texts: list[str] = []
    crop_errors: list[str] = []
    total_img_bytes = 0
    for c in crops:
        crop_path = Path(c.path)
        total_img_bytes += crop_path.stat().st_size
        body, content_type = _encode_multipart_file("image", crop_path)
        req = urllib.request.Request(
            endpoint,
            data=body,
            headers={
                "Content-Type": content_type,
                "Connection": "close",
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                raw_resp = resp.read().decode("utf-8", errors="replace")
            try:
                parsed_resp = json.loads(raw_resp)
                txt = _extract_text_from_ocr_response(parsed_resp)
            except json.JSONDecodeError:
                txt = raw_resp.strip()
            if txt:
                collected_texts.append(f"[{c.role}]\n{txt}")
        except Exception as exc:
            crop_errors.append(f"{c.role}: {exc}")

    if not collected_texts and crop_errors:
        paddle_err = f"PaddleOCR VL API ({endpoint}) failed on all crops: {'; '.join(crop_errors[:3])}"
        glm_out = extract_blueprint_via_glm_ocr(crops, base_url=env_glm or DEFAULT_OCR_API_URL, timeout=timeout)
        glm_out["fallback_from_paddle_error"] = paddle_err
        return glm_out

    merged_text = "\n\n".join(collected_texts)
    parsed = structure_blueprint_from_ocr_text(merged_text)
    latency_s = round(time.perf_counter() - t0, 3)
    return {
        "backend": "paddleocr_vl_intranet",
        "model": "paddleocr-vl",
        "endpoint": endpoint,
        "latency_s": latency_s,
        "image_count": len(crops),
        "image_bytes_total": total_img_bytes,
        "usage": {
            "prompt_tokens": 0,
            "completion_tokens": 0,
            "total_tokens": 0,
            "image_tokens": 0,
            "text_tokens": 0,
            "reasoning_tokens": 0,
        },
        "estimated_cost_cny": 0.0,
        "crop_errors": crop_errors,
        "parsed": parsed,
    }


def extract_blueprint_json(
    crops: list[CropArtifact],
    model: str,
    *,
    config_path: str | Path | None = None,
    enable_thinking: bool = False,
    max_tokens: int = 4096,
    timeout: int = 120,
) -> dict[str, Any]:
    """Call Bailian Token Plan OpenAI-compatible vision endpoint on cropped blueprint JPEGs."""
    base_url, api_key = load_token_plan_config(config_path)
    role_desc = {
        "full_thumb": "整页缩略图(全局结构)",
        "title_block": "右下角图签高清特写(图名/图号/阶段/比例)",
        "tile_top_left": "左上高清单切块",
        "tile_top_right": "右上高清单切块(常见说明/技术要求)",
        "tile_bottom_left": "左下高清单切块(常见断面/说明)",
        "tile_mid_right_table": "中下及右侧高清单切块(常见工程量表/坐标表/说明)",
    }
    manifest = "；".join(f"图{i+1}={role_desc.get(c.role, c.role)}" for i, c in enumerate(crops))
    user_text = USER_PROMPT_TEMPLATE.format(num_images=len(crops), image_manifest=manifest)

    content_parts: list[dict[str, Any]] = [{"type": "text", "text": user_text}]
    total_img_bytes = 0
    for c in crops:
        raw_bytes = Path(c.path).read_bytes()
        total_img_bytes += len(raw_bytes)
        b64 = base64.b64encode(raw_bytes).decode("ascii")
        content_parts.append(
            {
                "type": "image_url",
                "image_url": {"url": f"data:image/jpeg;base64,{b64}"},
            }
        )

    payload: dict[str, Any] = {
        "model": model,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": content_parts},
        ],
        "temperature": 0.1,
        "max_tokens": max_tokens,
        "enable_thinking": enable_thinking,
    }

    req = urllib.request.Request(
        f"{base_url}/chat/completions",
        data=json.dumps(payload, ensure_ascii=False).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "Authorization": f"Bearer {api_key}",
            "Connection": "close",
        },
        method="POST",
    )

    t0 = time.perf_counter()
    resp_json = None
    last_err: Exception | None = None
    for attempt in range(3):
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                resp_json = json.loads(resp.read().decode("utf-8"))
            break
        except urllib.error.HTTPError as exc:
            body = exc.read().decode("utf-8", errors="replace")[:400]
            last_err = RuntimeError(f"HTTP {exc.code} from {model}: {body}")
            if exc.code in (429, 500, 502, 503, 504) and attempt < 2:
                time.sleep(1.5 * (2 ** attempt))
                continue
            raise last_err from None
        except Exception as exc:
            last_err = exc
            if attempt < 2:
                time.sleep(1.5 * (2 ** attempt))
                continue
            raise
    assert resp_json is not None
    latency_s = round(time.perf_counter() - t0, 3)

    choice_msg = resp_json["choices"][0]["message"]
    raw_content = choice_msg.get("content") or ""
    usage = resp_json.get("usage") or {}
    prompt_tokens = int(usage.get("prompt_tokens") or 0)
    completion_tokens = int(usage.get("completion_tokens") or 0)
    total_tokens = int(usage.get("total_tokens") or (prompt_tokens + completion_tokens))
    prompt_details = usage.get("prompt_tokens_details") or {}
    comp_details = usage.get("completion_tokens_details") or {}

    parsed = _parse_json_lenient(raw_content)
    return {
        "backend": "bailian_vlm",
        "model": model,
        "latency_s": latency_s,
        "image_count": len(crops),
        "image_bytes_total": total_img_bytes,
        "usage": {
            "prompt_tokens": prompt_tokens,
            "completion_tokens": completion_tokens,
            "total_tokens": total_tokens,
            "image_tokens": int(prompt_details.get("image_tokens") or 0),
            "text_tokens": int(prompt_details.get("text_tokens") or 0),
            "reasoning_tokens": int(comp_details.get("reasoning_tokens") or 0),
        },
        "estimated_cost_cny": _estimate_cost_cny(model, prompt_tokens, completion_tokens),
        "parsed": parsed,
    }


def render_extracted_markdown(parsed: dict[str, Any], page_no: int) -> str:
    """Convert structured blueprint JSON into searchable markdown for AnyDoc/rag-go indexing."""
    lines = [
        f"## 蓝图第 {page_no} 页：{parsed.get('drawing_title') or '未命名图纸'}",
        f"- **图号**: {parsed.get('drawing_no') or '-'} | **设计阶段**: {parsed.get('design_stage') or '-'} | **比例**: {parsed.get('scale') or '-'}",
    ]
    dims = parsed.get("cavern_dimensions") or {}
    if isinstance(dims, dict):
        # Orthogonal projection axiom: longitudinal sections do NOT project transverse span/width_m
        view_meta = f"{parsed.get('drawing_title') or ''}\n{parsed.get('raw_text') or ''}"
        is_long_only = bool(
            (re.search(r"沿[^;\n]{1,30}中心线纵剖面", view_meta) or re.search(r"(?:纵剖面图?|纵断面图?)(?:\s|$|[;；(（])", str(parsed.get("drawing_title") or "")))
            and not re.search(r"横断面|横剖面|平面图", view_meta)
        )
        dim_parts: list[str] = []
        for k, v in dims.items():
            vs = str(v or "").strip()
            if not vs:
                continue
            if k == "width_m" and is_long_only:
                dim_parts.append(f"longitudinal_span_or_bay_m={vs}(纵剖面水平向尺寸，非横断面跨度)")
            else:
                dim_parts.append(f"{k}={vs}")
        if dim_parts:
            lines.append("- **洞室尺寸**: " + " | ".join(dim_parts))
    notes = parsed.get("technical_notes") or []
    if notes:
        lines.append("### 设计技术要求与说明")
        for n in notes:
            lines.append(f"- {n}")
    params = parsed.get("support_params") or []
    if params:
        lines.append("### 支护参数")
        for sp in params:
            if isinstance(sp, dict):
                parts = [
                    f"{sp.get('section_name', '')} ({sp.get('rock_class', '')})".strip(),
                    sp.get("bolt_spec", ""),
                    sp.get("shotcrete_spec", ""),
                    sp.get("steel_arch_spec", ""),
                    sp.get("grouting_or_drainage", ""),
                ]
                lines.append("- " + " | ".join(p for p in parts if p))
            else:
                lines.append(f"- {sp}")
    rows = parsed.get("quantities_table") or []
    if rows:
        lines.append("### 工程量与表格")
        lines.append("| 表名 | 项目 | 规格 | 单位 | 数量 | 备注 |")
        lines.append("|---|---|---|---|---|---|")
        for r in rows:
            if isinstance(r, dict):
                lines.append(
                    f"| {r.get('table_title','')} | {r.get('item','')} | {r.get('spec','')} | "
                    f"{r.get('unit','')} | {r.get('quantity','')} | {r.get('remark','')} |"
                )
    return "\n".join(lines)


def parse_pdf_blueprint(
    pdf_path: str | Path,
    work_dir: str | Path,
    *,
    models: list[str] | None = None,
    pages: list[int] | None = None,
    config_path: str | Path | None = None,
    backend: str = "auto",
    ocr_api_url: str | None = None,
    timeout: int = 120,
    force_ocr: bool = False,
) -> dict[str, Any]:
    """End-to-end blueprint density scan -> native-text fast path or smart multi-crop VLM/PaddleOCR extraction."""
    pdf_p = Path(pdf_path)
    work_p = Path(work_dir)
    work_p.mkdir(parents=True, exist_ok=True)
    models = models or ["qwen3.6-flash"]
    backend_norm = (backend or "auto").strip().lower()
    if backend_norm not in ("auto", "vlm", "ocr"):
        raise ValueError(f"Unsupported backend {backend!r}; expected auto|vlm|ocr")

    t_scan0 = time.perf_counter()
    density_pages = inspect_pdf_pages(pdf_p)
    scan_s = round(time.perf_counter() - t_scan0, 3)

    target_pages = pages if pages else [p.page for p in density_pages]
    page_results: list[dict[str, Any]] = []

    for p_info in density_pages:
        if p_info.page not in target_pages:
            continue

        if not force_ocr and p_info.classification == "native_text":
            t_txt0 = time.perf_counter()
            native_text = extract_native_page_text(pdf_p, p_info.page)
            primary_parsed = structure_blueprint_from_ocr_text(native_text)
            extract_s = round(time.perf_counter() - t_txt0, 4)
            page_results.append(
                {
                    "page": p_info.page,
                    "page_info": asdict(p_info),
                    "render_s": 0.0,
                    "extract_s": extract_s,
                    "crops": [],
                    "backend_used": "native_pdf_text_direct",
                    "skipped_ocr": True,
                    "fallback_reason": None,
                    "parsed": primary_parsed,
                    "markdown": render_extracted_markdown(primary_parsed, p_info.page),
                    "model_outputs": {},
                }
            )
            continue

        t_ren0 = time.perf_counter()
        crops = render_blueprint_crops(pdf_p, p_info, work_p / f"crops_p{p_info.page:02d}")
        render_s = round(time.perf_counter() - t_ren0, 3)

        model_outputs: dict[str, Any] = {}
        primary_parsed: dict[str, Any] = {}
        fallback_reason: str | None = None

        if backend_norm == "ocr":
            ocr_out = extract_blueprint_via_paddle_ocr(crops, ocr_api_url=ocr_api_url, timeout=timeout)
            model_outputs[ocr_out.get("model", "glm-ocr")] = ocr_out
            primary_parsed = ocr_out["parsed"]
        else:
            vlm_errors: list[str] = []
            for m in models:
                try:
                    out = extract_blueprint_json(crops, m, config_path=config_path, timeout=timeout)
                    model_outputs[m] = out
                    if not primary_parsed:
                        primary_parsed = out["parsed"]
                except Exception as exc:
                    vlm_errors.append(f"{m}: {exc}")
            if not model_outputs:
                if backend_norm == "auto":
                    fallback_reason = "; ".join(vlm_errors)
                    ocr_out = extract_blueprint_via_paddle_ocr(crops, ocr_api_url=ocr_api_url, timeout=timeout)
                    ocr_out["fallback_from_vlm_error"] = fallback_reason
                    model_outputs[ocr_out.get("model", "glm-ocr")] = ocr_out
                    primary_parsed = ocr_out["parsed"]
                else:
                    raise RuntimeError("; ".join(vlm_errors))

        page_results.append(
            {
                "page": p_info.page,
                "page_info": asdict(p_info),
                "render_s": render_s,
                "crops": [asdict(c) for c in crops],
                "backend_used": next(iter(model_outputs.values())).get("backend", backend_norm),
                "skipped_ocr": False,
                "fallback_reason": fallback_reason,
                "parsed": primary_parsed,
                "markdown": render_extracted_markdown(primary_parsed, p_info.page),
                "model_outputs": model_outputs,
            }
        )

    return {
        "ok": True,
        "pdf_path": str(pdf_p),
        "pdf_name": pdf_p.name,
        "total_pages": len(density_pages),
        "scan_s": scan_s,
        "backend_requested": backend_norm,
        "force_ocr": bool(force_ocr),
        "native_text_pages_skipped_ocr": sum(1 for r in page_results if r.get("skipped_ocr")),
        "pages_summary": [asdict(p) for p in density_pages],
        "processed_pages": page_results,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Scanned/vector engineering PDF blueprint parser (Bailian VLM + intranet GLM-OCR fallback)")
    parser.add_argument("--pdf", required=True, help="Path to PDF file")
    parser.add_argument("--work-dir", required=True, help="Directory for rendered crops and output JSON")
    parser.add_argument("--pages", nargs="*", default=None, help="1-based page numbers or ranges like 1-3,5 (default: all pages)")
    parser.add_argument("--models", nargs="+", default=["qwen3.6-flash"], help="Bailian VLM model IDs to run")
    parser.add_argument("--backend", choices=["auto", "vlm", "ocr"], default="auto", help="Execution backend: auto (Bailian VLM -> intranet GLM-OCR), vlm, or ocr")
    parser.add_argument("--force-ocr", action="store_true", help="Force image tiling and VLM/OCR even on native_text PDF pages (default: skip OCR on native_text pages)")
    parser.add_argument("--config", default=None, help="Optional Token-plan JSON config path (defaults to QUICKAGENT_TOKEN_PLAN_CONFIG / env)")
    parser.add_argument("--ocr-api-url", default=None, help="Intranet OCR API base URL (defaults to GLM_OCR_BASE_URL / OCR_API_URL / http://10.83.252.2:18012/v1)")
    parser.add_argument("--timeout", type=int, default=120, help="HTTP request timeout seconds")
    parser.add_argument("--out-json", default=None, help="Optional output JSON file path")
    parser.add_argument("--stdout-json", action="store_true", help="Emit full result JSON directly to stdout")
    args = parser.parse_args(argv)

    parsed_pages = parse_page_spec(args.pages)
    result = parse_pdf_blueprint(
        args.pdf,
        args.work_dir,
        models=args.models,
        pages=parsed_pages,
        config_path=args.config,
        backend=args.backend,
        ocr_api_url=args.ocr_api_url,
        timeout=args.timeout,
        force_ocr=args.force_ocr,
    )
    out_path = Path(args.out_json) if args.out_json else Path(args.work_dir) / "parsed_result.json"
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf-8")
    result["out_json"] = str(out_path)
    if args.stdout_json:
        print(json.dumps(result, ensure_ascii=False))
    else:
        print(f"Saved parsed result to {out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
