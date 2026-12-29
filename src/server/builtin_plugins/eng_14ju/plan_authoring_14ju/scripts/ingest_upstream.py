#!/usr/bin/env python3
"""
ingest_upstream.py — Stage 0 全页无损资料建档与 PageIndex 两级目录树导航引擎（网页前台 Agent 自适应版）

核心能力（零硬编码项目词、零页数截断、复用已部署 AnyDoc 内核零造轮子）：
1. 网页端自适应运行时：若当前解释器缺少 PyMuPDF (`fitz`) 且宿主机存在 `anydoc_service/.venv/bin/python`，
   自动通过 `os.execve` 无缝桥接切换（保留原解释器路径供 `openpyxl`/`docx_inspect.py` 子进程使用）；
2. 网页端上传兼容：自动安全解压 `.zip`（修复 Windows GBK 中文文件名乱码，防 zip-slip）/ `.tar*` 资料包，
   并放开用户直接上传的独立图纸/照片/截图识读；
3. 复用 `anydoc_service/cad_orientation.py` + EXIF 进行 0°/90°/180°/270° 自动方向转正（带旋转结果缓存），
   彻底杜绝倒置/侧扫证书与扫描页 OCR 乱码；
4. PDF 解析升级为 PyMuPDF 三级目录树瀑布流（原生书签 `doc.get_toc()` → 正文字号层级聚类 → 严格 OCR 章节结构）
   + 原生页重复页眉页脚剔除 + `page.find_tables()` Markdown 表格还原 + 无配对/残缺反导全页视觉识读；
5. CAD 优先解析与双向回补：分离多列真数据表与图签/单列格线标注块（消除假表格噪音）；
   识别文字炸散/PDF 反导空壳 DWG——有同名 PDF 则取消跳过并全页识读，无同名 PDF 则自动 `maiyulao-cad render` + 视觉识读；
6. 输出 PageIndex 两级轻量导航树 `materials_nav_index.md`（长文档折叠至 L1~L2 章骨干，支持 `search_ingested.py --expand-doc` 毫秒级下钻）、
   完整树 `materials_catalog.json`、真实附图资产清单 `figure_assets.json`、`must_cover_checklist.json` 与 `read_manifest.json`，
   并在线联动查询 `rag-go` 受控库与项目私有库已入库文档大纲。
"""
from __future__ import annotations

import argparse
import base64
import collections
import concurrent.futures
import contextlib
import hashlib
import io
import json
import mimetypes
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import threading
import urllib.error
import urllib.request
import zipfile

ANYDOC_SERVICE_DIR = pathlib.Path('/home/user10/v2-deploy/rag-v2/anydoc_service')
ANYDOC_VENV_PYTHON = ANYDOC_SERVICE_DIR / '.venv' / 'bin' / 'python'
OOXML_VENV_PYTHON = pathlib.Path('/home/user10/v2-deploy/.venv-ooxml/bin/python')

# --- 网页前台 Agent 零配置 Python 运行时自动桥接 ---
if __name__ == '__main__' and os.environ.get('_STAGE0_ANYDOC_REEXEC') != '1':
    try:
        import fitz  # noqa: F401
    except ImportError:
        if ANYDOC_VENV_PYTHON.is_file() and pathlib.Path(sys.executable).resolve() != ANYDOC_VENV_PYTHON.resolve():
            os.environ['_STAGE0_ORIG_PYTHON'] = sys.executable
            os.environ['_STAGE0_ANYDOC_REEXEC'] = '1'
            os.execve(str(ANYDOC_VENV_PYTHON), [str(ANYDOC_VENV_PYTHON), *sys.argv], os.environ)

try:
    import fitz as _fitz  # type: ignore
except ImportError:
    _fitz = None

DEFAULT_EXCLUDE_PATTERNS = [
    r'专项施工方案(?!严重缺陷|编制指南|管理办法|审查|（模版）|\(模版\)|（模板）|\(模板\)|模版|模板)',
    r'过程图纸',
    r'非终版',
    r'作废',
]

# 设计院电子出图章/著作权声明固定套话（剔除后判断每页真实有效文字量）
STAMP_BOILERPLATE_RE = re.compile(
    r'著作权声明章|拥有本产品的著作权|未经授权[，,]?不得|翻印[（(]录[)）]|传播或他用|对于侵权行为|保留追究其法律责任的权利|'
    r'勘测设计研究院有限公司|ENGINEERING\s+CORPORATION\s+LIMITED|盖出图章区|通用中文条',
    re.IGNORECASE,
)

# AutoCAD 导出 PDF 时写入的固定无效书签节点
ACAD_NOISE_BOOKMARK_RE = re.compile(
    r'^(?:图纸和视图|模型|model|layout\s*\d*|布局\s*\d*|sheets\s*and\s*views|\d+)$',
    re.IGNORECASE,
)

DEFAULT_SHARED_OCR_CACHE = pathlib.Path('/home/user10/v2-deploy/quickagent-web/isolated/workspace/.stage0_ocr_cache')
DEFAULT_GLM_OCR_BASE_URL = 'http://10.83.252.2:18012/v1'
DEFAULT_GLM_OCR_MODEL = 'glm-ocr'
DEFAULT_LARGE_DRAWING_PT = 1000.0
MIN_EMBEDDED_IMG_BYTES = 10240
DOCX_IMG_HEAVY_CHARS_PER_IMG = 1500
PAGE_NATIVE_MIN_EFF_CHARS = 80
FIND_TABLES_MAX_DRAWINGS = 10000
MAX_NAV_FULL_SECTIONS = 24
SANDWICH_FULL_IMG_COVERAGE = 0.82
SANDWICH_MAX_DRAWINGS = 5
SANDWICH_TR3_RE = re.compile(rb'(?:^|\s)3\s+Tr(?:\s|$)')
CONTEXT_OVERFLOW_MARKERS = ('maximum context length', 'maximum model length', 'max seq len', 'max_model_len')

EMBEDDED_IMG_EXTS = {'.png', '.jpg', '.jpeg', '.webp', '.bmp', '.tif', '.tiff'}
ARCHIVE_SUFFIXES = ('.tar.gz', '.tgz', '.tar', '.zip')

HEADING_STYLE_RE = re.compile(r'^(?:heading|标题)\s*([1-4])$', re.IGNORECASE)
TOC_DOT_RE = re.compile(r'[.…·]{4,}')
STRICT_OCR_L1_CHAPTER_RE = re.compile(r'^第\s*[一二三四五六七八九十百\d]+\s*[部分篇卷册章](?:\s|：|:|[\u4e00-\u9fffA-Za-z])[^\n。；，：！？]{0,42}$')
STRICT_OCR_L2_SECTION_RE = re.compile(r'^第\s*[一二三四五六七八九十百\d]+\s*节(?:\s|：|:|[\u4e00-\u9fffA-Za-z])[^\n。；，：！？]{0,42}$')
STRICT_OCR_CN_ENUM_RE = re.compile(r'^[一二三四五六七八九十]+、[\u4e00-\u9fffA-Za-z（(][^\n。；，：！？]{1,26}$')
STRICT_OCR_NUM_SEC_RE = re.compile(r'^(\d+\.\d+(?:\.\d+)?)\s+[\u4e00-\u9fffA-Za-z][^\n。；，：！？]{1,36}$')
STRICT_OCR_HEADING_RE = re.compile(
    r'^(?:第\s*[一二三四五六七八九十百\d]+\s*[章节篇部卷册]\s*[\u4e00-\u9fffA-Za-z][^\n。；，]{0,42}|'
    r'\d+(?:\.\d+){0,1}\s+[\u4e00-\u9fff][^\n。；，]{1,36})$'
)
TABLE_CAPTION_RE = re.compile(r'^表\s*\d+(?:[.\-]\d+)*(?:-\d+)?\s*\S{1,48}$')

LIB_USAGE_HINTS = {
    '现行规范库': '国家/行业现行标准原文、强条正文与条文说明',
    '红线安全库': '危大否决线、企业安全管理办法、应急预案与事故隐患判定',
    '企业工法库': '十四局成熟施工工法（开挖、支护、爆破、岩壁梁、竖井等）',
    '计算模板库': '施工指南及供风/供水/供电/通风/排水等计算书模板',
    '施工图纸库': '历史工程典型布置与工序参考图例',
    '项目私有库': '项目专属私有入库资料（若有则一并检索）',
}

_ORIENT_LOCK = threading.Lock()
_ORIENT_STATE: dict = {'attempted': False, 'ok': False, 'fn': None, 'engine': None}


class _DummyPage:
    """Lightweight shim satisfying `anydoc_service/cad_orientation.py` page rotation protocol."""

    def __init__(self, rotation: int = 0):
        self.rotation = int(rotation) % 360

    def set_rotation(self, angle: int) -> None:
        self.rotation = int(angle) % 360


def _load_orientation_detector():
    with _ORIENT_LOCK:
        if _ORIENT_STATE['attempted']:
            return _ORIENT_STATE['fn'], _ORIENT_STATE['engine']
        _ORIENT_STATE['attempted'] = True
        try:
            if ANYDOC_SERVICE_DIR.is_dir():
                s_dir = str(ANYDOC_SERVICE_DIR)
                if s_dir not in sys.path:
                    sys.path.insert(0, s_dir)
                import cad_orientation  # noqa: PLC0415
                from legacy.formal_pdf_parser import _ocr_engine  # noqa: PLC0415

                eng = _ocr_engine(2, 1, model_type='small')
                _ORIENT_STATE['fn'] = cad_orientation.detect_best_cad_rotation_with_meta
                _ORIENT_STATE['engine'] = eng
                _ORIENT_STATE['ok'] = True
        except Exception:
            _ORIENT_STATE['ok'] = False
        return _ORIENT_STATE['fn'], _ORIENT_STATE['engine']


def normalize_image_orientation_bytes(
    img_bytes: bytes,
    mime: str,
    cache_dir: pathlib.Path | None = None,
    img_sha: str = '',
) -> tuple[bytes, str, int, bool]:
    """
    Auto-rotate scanned/photographed images via EXIF + `anydoc_service/cad_orientation.py`.
    Returns (image_bytes, mime, rot_deg, exif_rotated).
    Uses a tiny JSON sidecar in `cache_dir` so warm-cache reruns skip detection in 0ms.
    """
    sha = img_sha or hashlib.sha256(img_bytes).hexdigest()
    orient_cache = (cache_dir / f'orient_{sha}.json') if cache_dir is not None else None
    cached_meta: dict | None = None
    if orient_cache is not None and orient_cache.is_file():
        try:
            cached_meta = json.loads(orient_cache.read_text(encoding='utf-8'))
        except Exception:
            cached_meta = None

    if cached_meta is not None and int(cached_meta.get('rot') or 0) == 0 and not cached_meta.get('exif'):
        if mime in ('image/tiff', 'image/bmp', 'image/x-ms-bmp'):
            try:
                from PIL import Image  # noqa: PLC0415

                im = Image.open(io.BytesIO(img_bytes)).convert('RGB')
                buf = io.BytesIO()
                im.save(buf, format='JPEG', quality=90)
                return buf.getvalue(), 'image/jpeg', 0, False
            except Exception:
                pass
        return img_bytes, mime, 0, False

    try:
        import numpy as np  # noqa: PLC0415
        from PIL import Image, ImageOps  # noqa: PLC0415

        raw_im = Image.open(io.BytesIO(img_bytes))
        exif_val = raw_im.getexif().get(274, 1) if hasattr(raw_im, 'getexif') else 1
        exif_rotated = exif_val in (2, 3, 4, 5, 6, 7, 8)
        im = ImageOps.exif_transpose(raw_im).convert('RGB')
        arr = np.asarray(im)
        best_rot = 0

        if cached_meta is not None and 'rot' in cached_meta:
            best_rot = int(cached_meta.get('rot') or 0) % 360
        else:
            detect_fn, engine = _load_orientation_detector()
            if detect_fn is not None and engine is not None:
                h, w = arr.shape[:2]
                max_side = max(h, w)
                probe_arr = arr
                if max_side > 1600:
                    scale = 1600.0 / float(max_side)
                    nw, nh = max(64, int(round(w * scale))), max(64, int(round(h * scale)))
                    probe_arr = np.asarray(im.resize((nw, nh), Image.BILINEAR))
                with _ORIENT_LOCK:
                    rot_val, _meta = detect_fn(_DummyPage(0), engine, detect_dpi=144, raster=probe_arr)
                best_rot = int(rot_val) % 360
            if orient_cache is not None:
                with contextlib.suppress(Exception):
                    orient_cache.write_text(
                        json.dumps({'rot': best_rot, 'exif': exif_rotated}, ensure_ascii=False),
                        encoding='utf-8',
                    )

        if best_rot in (90, 180, 270):
            arr = np.ascontiguousarray(np.rot90(arr, -(best_rot // 90)))
            im = Image.fromarray(arr)
        if exif_rotated or best_rot != 0 or mime in ('image/tiff', 'image/bmp', 'image/x-ms-bmp'):
            buf = io.BytesIO()
            im.save(buf, format='JPEG', quality=90)
            return buf.getvalue(), 'image/jpeg', best_rot, exif_rotated
        return img_bytes, mime, 0, False
    except Exception:
        return img_bytes, mime, 0, False


def _make_safe_stem(rel: str, max_bytes: int = 160) -> str:
    """Build a collision-free UTF-8-byte-bounded filename stem (well under Linux 255-byte limit)."""
    raw = re.sub(r'[^\w\u4e00-\u9fff-]+', '_', rel).strip('_')
    if not raw:
        raw = 'file'
    if len(raw.encode('utf-8')) <= max_bytes:
        return raw

    def _clip_utf8(s: str, budget: int) -> str:
        if budget <= 0:
            return ''
        out_chars: list[str] = []
        used = 0
        for ch in s:
            cb = len(ch.encode('utf-8'))
            if used + cb > budget:
                break
            out_chars.append(ch)
            used += cb
        return ''.join(out_chars).strip('_')

    h8 = hashlib.sha256(rel.encode('utf-8')).hexdigest()[:8]
    base = re.sub(r'[^\w\u4e00-\u9fff-]+', '_', pathlib.Path(rel).name).strip('_')
    # Reserve room for prefix + "_" + h8 + "_"
    base_budget = max(48, min(96, max_bytes - 9 - 24))
    base_part = _clip_utf8(base, base_budget)
    prefix_budget = max(0, max_bytes - len(base_part.encode('utf-8')) - 10)
    prefix_part = _clip_utf8(raw, prefix_budget)
    parts = [p for p in (prefix_part, h8, base_part) if p]
    return '_'.join(parts)


def is_excluded(path: pathlib.Path, extra_patterns: list[str], *, check_default_on_name_only: bool = True) -> bool:
    name_s = path.name
    full_s = str(path)
    target_default = name_s if check_default_on_name_only else full_s
    if any(re.search(pat, target_default) for pat in DEFAULT_EXCLUDE_PATTERNS):
        return True
    return any(re.search(pat, full_s) or re.search(pat, name_s) for pat in extra_patterns)


def normalize_drawing_stem(filename: str) -> str:
    """将图纸文件名归一化为核心主题词（去图号前缀、去版本号、去括号后缀），用于通用 PDF<->CAD 自动配对。"""
    s = pathlib.Path(filename).stem
    s = re.sub(r'^\d+[\.、\s]+', '', s)
    s = re.sub(r'[A-Za-z]{1,6}-[A-Za-z0-9\-~～_()（）]+[:：\s]*', '', s)
    s = re.sub(r'[（(][^）)]*(?:蓝图|盖章|终版|终稿|终|A版|B版|修|总布置|\d+~\d+|\d+-\d+|\d+)[^）)]*[)）]', '', s)
    s = re.sub(r'(?:[-_~\s]*)(?:工区|终版|终稿|盖章版|蓝图|\d{6,8}|\d+\.\d+|\d+-\d+期?|\d+~\d+)+', '', s)
    s = re.sub(r'[^\u4e00-\u9fffA-Za-z0-9]', '', s)
    return s.lower()


def find_paired_cad(pdf_path: pathlib.Path, cad_files: list[pathlib.Path]) -> pathlib.Path | None:
    """通用判断一张 PDF 图纸是否在资料库中已有对应的 .dwg/.dxf CAD 矢量源文件。"""
    p_norm = normalize_drawing_stem(pdf_path.name)
    if len(p_norm) < 3:
        return None
    macro_kw = ('厂房布置图', '总布置图', '枢纽布置图', '平面布置图', '地质平面图')
    detail_kw = ('吊车梁', '岩锚梁', '牛腿', '钢模', '模板', '脚手架', '截水沟', '涵管', '配筋', '钢筋', '预埋', '护面墙', '二期', '冷却')
    p_is_detail = any(k in pdf_path.name for k in detail_kw)

    drawing_kinds = [
        '监测布置图', '接地布置图', '锚索结构图', '超前支护图', '开挖支护图',
        '施工总布置图', '总布置图', '布置图', '供风规划图', '供水规划图', '通风规划', '临时用电',
    ]
    p_kind = next((k for k in drawing_kinds if k in pdf_path.name), '')

    for cad in cad_files:
        c_norm = normalize_drawing_stem(cad.name)
        if len(c_norm) < 3:
            continue
        if p_is_detail and any(mk in cad.name for mk in macro_kw) and not any(dk in cad.name for dk in detail_kw):
            continue
        c_kind = next((k for k in drawing_kinds if k in cad.name), '')
        if p_kind and c_kind and p_kind != c_kind and not ({p_kind, c_kind} <= {'施工总布置图', '总布置图'} or ('通风规划' in p_kind and '通风规划' in c_kind)):
            continue
        if p_norm == c_norm:
            return cad
        shorter, longer = (p_norm, c_norm) if len(p_norm) <= len(c_norm) else (c_norm, p_norm)
        overlap = float(len(shorter)) / float(max(1, len(longer)))
        if len(shorter) >= 4 and shorter in longer and overlap >= 0.75:
            return cad
    return None


def file_sha256(path: pathlib.Path) -> str:
    h = hashlib.sha256()
    with path.open('rb') as fp:
        for chunk in iter(lambda: fp.read(1024 * 1024), b''):
            h.update(chunk)
    return h.hexdigest()


def clean_cad_text(s: str) -> str:
    if not s:
        return ''
    s = re.sub(r'm%%1303%%131', 'm³', s, flags=re.IGNORECASE)
    s = re.sub(r'm%%1302%%131', 'm²', s, flags=re.IGNORECASE)
    s = re.sub(r'%%[cC]', 'Φ', s)
    s = re.sub(r'%%[dD]', '°', s)
    s = re.sub(r'%%[pP]', '±', s)
    s = re.sub(r'%%13[0-9]', '', s)
    return s.strip()


def find_cad_cli() -> str | None:
    for cand in [
        os.environ.get('MAIYULAO_CAD_BIN', '').strip() or None,
        shutil.which('maiyulao-cad'),
        str(pathlib.Path.home() / '.local/bin/maiyulao-cad'),
        '/home/user10/v2-deploy/agent-v2/bin/maiyulao-cad',
        '/home/user10/v2-deploy/cad-update-1121-NLSEVk/maiyulao-cad',
        shutil.which('cadpeek-rs'),
        str(pathlib.Path.home() / '.local/bin/cadpeek-rs'),
        '/home/user10/v2-deploy/agent-v2/bin/cadpeek-rs',
    ]:
        if cand and pathlib.Path(cand).exists():
            return cand
    return None


def resolve_cache_dir(out: pathlib.Path, cli_cache_dir: str = '') -> pathlib.Path:
    if cli_cache_dir and cli_cache_dir.strip():
        cp = pathlib.Path(cli_cache_dir.strip())
        cp.mkdir(parents=True, exist_ok=True)
        return cp
    if DEFAULT_SHARED_OCR_CACHE.parent.is_dir():
        DEFAULT_SHARED_OCR_CACHE.mkdir(parents=True, exist_ok=True)
        return DEFAULT_SHARED_OCR_CACHE
    cp = out / 'ocr_cache'
    cp.mkdir(parents=True, exist_ok=True)
    return cp


def _decode_zip_member_name(zi: zipfile.ZipInfo) -> str:
    raw_name = zi.filename
    has_cjk = any('\u4e00' <= ch <= '\u9fff' for ch in raw_name)
    looks_cp437_mojibake = (not has_cjk) and any(
        ('\u0080' <= ch <= '\u03ff') or ('\u2500' <= ch <= '\u259f')
        for ch in raw_name
    )
    if (zi.flag_bits & 0x800) and not looks_cp437_mojibake:
        return raw_name
    try:
        raw_bytes = raw_name.encode('cp437')
    except UnicodeEncodeError:
        return raw_name
    for enc in ('gb18030', 'utf-8'):
        try:
            decoded = raw_bytes.decode(enc)
            if (zi.flag_bits & 0x800) and not any('\u4e00' <= ch <= '\u9fff' for ch in decoded):
                continue
            return decoded
        except UnicodeDecodeError:
            continue
    return raw_name if (zi.flag_bits & 0x800) else raw_bytes.decode('gb18030', errors='replace')


def _safe_target_path(base_dir: pathlib.Path, rel_name: str) -> pathlib.Path | None:
    norm = rel_name.replace('\\', '/').lstrip('/')
    if not norm or norm.endswith('/') or '__MACOSX/' in norm:
        return None
    parts = [p for p in norm.split('/') if p and p != '.']
    if not parts or any(p == '..' for p in parts) or parts[-1].startswith('._'):
        return None
    target = (base_dir.joinpath(*parts)).resolve()
    try:
        target.relative_to(base_dir.resolve())
    except ValueError:
        return None
    return target


def unpack_web_archives(src: pathlib.Path, out_resolved: pathlib.Path, unpack_root: pathlib.Path) -> list[dict]:
    """Safely extract `.zip`/`.tar*` uploaded via web chat, decoding Windows GBK Chinese zip names."""
    unpacked: list[dict] = []
    for p in sorted(src.rglob('*')):
        if not p.is_file() or p.name.startswith('~$'):
            continue
        try:
            p.resolve().relative_to(out_resolved)
            continue
        except ValueError:
            pass
        low = p.name.lower()
        if not low.endswith(ARCHIVE_SUFFIXES):
            continue
        stem_safe = re.sub(r'[^\w\u4e00-\u9fff-]+', '_', p.name)
        arch_sha = file_sha256(p)
        dest_dir = unpack_root / stem_safe
        marker = dest_dir / '.done_sha'
        extracted_count = 0
        if marker.is_file() and marker.read_text(encoding='utf-8', errors='ignore').strip() == arch_sha:
            extracted_count = sum(1 for x in dest_dir.rglob('*') if x.is_file() and x != marker)
        else:
            if dest_dir.exists():
                shutil.rmtree(dest_dir, ignore_errors=True)
            dest_dir.mkdir(parents=True, exist_ok=True)
            try:
                if low.endswith('.zip'):
                    with zipfile.ZipFile(str(p), 'r') as zf:
                        for zi in zf.infolist():
                            if zi.is_dir():
                                continue
                            decoded = _decode_zip_member_name(zi)
                            target = _safe_target_path(dest_dir, decoded)
                            if target is None:
                                continue
                            target.parent.mkdir(parents=True, exist_ok=True)
                            with zf.open(zi, 'r') as sf, target.open('wb') as df:
                                shutil.copyfileobj(sf, df)
                            extracted_count += 1
                else:
                    with tarfile.open(str(p), 'r:*') as tf:
                        for ti in tf.getmembers():
                            if not ti.isfile():
                                continue
                            target = _safe_target_path(dest_dir, ti.name)
                            if target is None:
                                continue
                            src_fp = tf.extractfile(ti)
                            if src_fp is None:
                                continue
                            target.parent.mkdir(parents=True, exist_ok=True)
                            with src_fp, target.open('wb') as df:
                                shutil.copyfileobj(src_fp, df)
                            extracted_count += 1
                marker.write_text(arch_sha, encoding='utf-8')
            except Exception as exc:
                unpacked.append({
                    'archive': str(p.relative_to(src)),
                    'dest': str(dest_dir),
                    'status': 'error',
                    'error': str(exc)[:180],
                    'extracted_files': 0,
                })
                continue
        unpacked.append({
            'archive': str(p.relative_to(src)),
            'dest': str(dest_dir),
            'status': 'ok',
            'extracted_files': extracted_count,
        })
    return unpacked


def _resolve_glm_ocr_endpoint() -> tuple[str, str, str]:
    base = (
        os.environ.get('GLM_OCR_BASE_URL')
        or os.environ.get('ANYDOC_GLM_BASE_URL')
        or DEFAULT_GLM_OCR_BASE_URL
    ).strip().rstrip('/')
    endpoint = base if base.endswith('/chat/completions') else f'{base}/chat/completions'
    model = (
        os.environ.get('GLM_OCR_MODEL')
        or os.environ.get('ANYDOC_GLM_MODEL')
        or DEFAULT_GLM_OCR_MODEL
    ).strip()
    api_key = (os.environ.get('GLM_OCR_API_KEY') or os.environ.get('ANYDOC_GLM_API_KEY') or '').strip()
    return endpoint, model, api_key


def _call_openai_vision_bytes(
    img_bytes: bytes,
    mime: str,
    endpoint: str,
    model: str,
    prompt_text: str,
    api_key: str = '',
    max_tokens: int = 4096,
    timeout: int = 90,
) -> str:
    b64 = base64.b64encode(img_bytes).decode('ascii')
    payload = {
        'model': model,
        'messages': [
            {
                'role': 'user',
                'content': [
                    {'type': 'image_url', 'image_url': {'url': f'data:{mime};base64,{b64}'}},
                    {'type': 'text', 'text': prompt_text},
                ],
            }
        ],
        'temperature': 0.0,
        'max_tokens': max_tokens,
    }
    headers = {'Content-Type': 'application/json', 'Connection': 'close'}
    if api_key:
        headers['Authorization'] = f'Bearer {api_key}'
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    req = urllib.request.Request(
        endpoint,
        data=json.dumps(payload).encode('utf-8'),
        headers=headers,
        method='POST',
    )
    try:
        with opener.open(req, timeout=timeout) as resp:
            data = json.loads(resp.read().decode('utf-8', errors='replace'))
    except urllib.error.HTTPError as exc:
        err_body = ''
        with contextlib.suppress(Exception):
            err_body = exc.read().decode('utf-8', errors='replace')[:240]
        raise RuntimeError(f'HTTP {exc.code}: {err_body or exc.reason}') from exc
    choices = data.get('choices') or []
    msg = (choices[0].get('message') or {}) if choices else {}
    return str(msg.get('content') or '').strip()


def _import_sbp():
    plugin_dir = pathlib.Path(__file__).resolve().parents[2]
    if not (plugin_dir / 'scan_blueprint_parser.py').is_file():
        return None
    if str(plugin_dir) not in sys.path:
        sys.path.insert(0, str(plugin_dir))
    import scan_blueprint_parser as sbp  # noqa: PLC0415
    return sbp


def _ocr_image_bytes_with_fallback(
    img_bytes: bytes,
    mime: str,
    prompt_text: str = 'Text Recognition:',
    timeout: int = 90,
    max_tokens: int = 3072,
) -> tuple[str, str]:
    """Call intranet GLM-OCR first, falling back to Bailian VLM on error/unreachability."""
    endpoint, model, api_key = _resolve_glm_ocr_endpoint()
    glm_err = ''
    try:
        txt = _call_openai_vision_bytes(
            img_bytes, mime, endpoint, model, prompt_text,
            api_key=api_key, max_tokens=max_tokens, timeout=timeout,
        )
        if txt:
            return txt, 'glm-ocr'
    except Exception as exc:
        glm_err = str(exc)[:220]
        if any(mk in glm_err.lower() for mk in CONTEXT_OVERFLOW_MARKERS):
            raise RuntimeError(f'glm-ocr context overflow: {glm_err}') from exc
    try:
        sbp = _import_sbp()
        if sbp is not None:
            b_url, b_key = sbp.load_token_plan_config()
            b_ep = f'{b_url.rstrip("/")}/chat/completions'
            txt = _call_openai_vision_bytes(
                img_bytes,
                mime,
                b_ep,
                (os.environ.get('STAGE0_VLM_FALLBACK_MODEL') or 'qwen3.6-flash').strip(),
                '请逐字精确识别并输出图片中全部可见文字、表格和编号，保持原始结构，严禁臆造。',
                api_key=b_key,
                max_tokens=4096,
                timeout=timeout,
            )
            if txt:
                return txt, 'bailian-vlm-fallback'
    except Exception as exc2:
        raise RuntimeError(f'glm-ocr({glm_err}) & bailian({str(exc2)[:160]}) both failed') from exc2
    if glm_err:
        raise RuntimeError(f'glm-ocr failed: {glm_err}')
    return '', 'glm-ocr-empty'


def write_extracted_text(
    out_txt: pathlib.Path,
    text: str,
    max_chars: int = 25000000,
    max_part_bytes: int = 920000,
) -> dict:
    """Write extracted text, auto-splitting into <=920KB UTF-8 volumes so io.read (1MB limit) never errors."""
    clipped = text[:max_chars] if max_chars > 0 else text
    truncated = len(text) > len(clipped)
    raw_bytes = clipped.encode('utf-8')
    if len(raw_bytes) <= max_part_bytes:
        out_txt.write_text(clipped, encoding='utf-8')
        return {
            'chars': len(text),
            'truncated': truncated,
            'extracted': str(out_txt),
            'extracted_parts': [str(out_txt)],
            'parts_count': 1,
        }

    chunks: list[str] = []
    cur_lines: list[str] = []
    cur_bytes = 0
    reserve_bytes = 260
    limit = max(10000, max_part_bytes - reserve_bytes)
    for ln in clipped.splitlines(True):
        lb = len(ln.encode('utf-8'))
        if lb > limit:
            if cur_lines:
                chunks.append(''.join(cur_lines))
                cur_lines = []
                cur_bytes = 0
            start_i = 0
            while start_i < len(ln):
                piece = ln[start_i:]
                if len(piece.encode('utf-8')) <= limit:
                    chunks.append(piece)
                    break
                step = max(1000, limit // 3)
                while step > 100 and len(ln[start_i:start_i + step].encode('utf-8')) > limit:
                    step = step // 2
                chunks.append(ln[start_i:start_i + step])
                start_i += step
            continue
        if cur_bytes + lb > limit and cur_lines:
            chunks.append(''.join(cur_lines))
            cur_lines = [ln]
            cur_bytes = lb
        else:
            cur_lines.append(ln)
            cur_bytes += lb
    if cur_lines:
        chunks.append(''.join(cur_lines))

    part_paths: list[str] = []
    total_parts = len(chunks)
    for idx, ch in enumerate(chunks, 1):
        p = out_txt if idx == 1 else out_txt.with_name(f'{out_txt.stem}_part{idx}{out_txt.suffix}')
        if idx < total_parts:
            next_name = out_txt.with_name(f'{out_txt.stem}_part{idx + 1}{out_txt.suffix}').name
            footer = f'\n\n[分卷续读提示：本文件已自动分卷（第 {idx}/{total_parts} 卷，单卷严格 < 920KB）；下一卷：{next_name}]\n'
            p.write_text(ch + footer, encoding='utf-8')
        else:
            footer = f'\n\n[分卷结束：第 {idx}/{total_parts} 卷]\n'
            p.write_text(ch + footer, encoding='utf-8')
        part_paths.append(str(p))

    return {
        'chars': len(text),
        'truncated': truncated,
        'extracted': part_paths[0],
        'extracted_parts': part_paths,
        'parts_count': total_parts,
    }


def extract_cad(path: pathlib.Path, out_txt: pathlib.Path, max_chars: int = 25000000, cad_frames_json: pathlib.Path | None = None):
    try:
        sdir = str(pathlib.Path(__file__).resolve().parent)
        if sdir not in sys.path:
            sys.path.insert(0, sdir)
        import extract_cad_by_frames  # noqa: PLC0415
        res = extract_cad_by_frames.extract_cad_full(path, out_txt=out_txt, out_json=cad_frames_json, max_chars=max_chars)
        if res.get('status') == 'ok':
            if out_txt.is_file() and out_txt.stat().st_size > 920000:
                w = write_extracted_text(out_txt, out_txt.read_text(encoding='utf-8', errors='ignore'), max_chars=max_chars)
                res.update(w)
            elif out_txt.is_file():
                res.setdefault('extracted_parts', [str(out_txt)])
                res.setdefault('parts_count', 1)
            return res
    except Exception:
        pass

    cli = find_cad_cli()
    if not cli:
        return {'status': 'cad_cli_missing', 'read_mode': 'cad_error', 'chars': 0}
    try:
        cad_env = {**os.environ, 'CADPEEK_WORKING_SET_MB': os.environ.get('CADPEEK_WORKING_SET_MB', '6144')}
        res = subprocess.run([cli, 'inspect', str(path), '--max-texts', '5000', '--json'], capture_output=True, text=True, timeout=120, env=cad_env)
        if res.returncode == 2:
            res = subprocess.run([cli, 'inspect', str(path), '--json'], capture_output=True, text=True, timeout=120, env=cad_env)
        if res.returncode != 0 or not res.stdout.strip():
            return {'status': 'error', 'read_mode': 'cad_error', 'error': res.stderr[:300], 'chars': 0}
        ins = json.loads(res.stdout).get('inspect', {})
    except Exception as e:
        return {'status': 'error', 'read_mode': 'cad_error', 'error': str(e), 'chars': 0}

    parts = [f'[最高权威：CAD施工蓝图原生矢量解析] 文件：{path.name}（绝对路径：{path}）']
    raw_frames = ins.get('frames') or {}
    frames = raw_frames.get('frames', []) if isinstance(raw_frames, dict) else (raw_frames if isinstance(raw_frames, list) else [])
    frame_summaries = []
    if frames:
        parts.append(f'\n[子图框列表（共 {len(frames)} 幅子图）]')
        for fi, fr in enumerate(frames, 1):
            if not isinstance(fr, dict):
                continue
            ftitle = clean_cad_text(str(fr.get('drawing_title') or fr.get('title') or fr.get('sheet_name') or fr.get('drawing_no') or f'图框{fi}'))
            bbox = fr.get('bbox')
            bbox_s = ','.join(f'{float(v):.2f}' for v in bbox) if isinstance(bbox, (list, tuple)) and len(bbox) == 4 else ''
            parts.append(f'  图框{fi}: {ftitle}' + (f' [bbox={bbox_s}]' if bbox_s else ''))
            frame_summaries.append({'index': fi, 'title': ftitle, 'bbox': bbox_s})

    notes = ins.get('design_notes') or []
    seen_notes: set[str] = set()
    if notes:
        parts.append('\n[图纸设计说明与技术附注]')
        for n in notes:
            nt = clean_cad_text(n.get('text') or '\n'.join(n.get('lines', [])))
            if nt and nt not in seen_notes:
                seen_notes.add(nt)
                parts.append(nt)

    texts = ins.get('texts') or []
    long_txts: list[str] = []
    seen_t: set[str] = set()
    for t in texts:
        tv = clean_cad_text(str(t.get('text') or ''))
        if tv and tv not in seen_t and len(tv) >= 2:
            seen_t.add(tv)
            long_txts.append(tv)
    if long_txts:
        parts.append('\n[图面关键尺寸、部位与高程文字标注]')
        parts.append(' ； '.join(long_txts))

    w = write_extracted_text(out_txt, '\n'.join(parts), max_chars=max_chars)
    is_sparse = len(long_txts) < 10 and len(seen_notes) == 0
    return {
        'status': 'ok',
        'read_mode': 'maiyulao_cad_vector',
        'engine': os.path.basename(cli),
        'chars': w['chars'],
        'truncated': w['truncated'],
        'needs_vlm': False,
        'extracted': w['extracted'],
        'extracted_parts': w['extracted_parts'],
        'parts_count': w['parts_count'],
        'frames_count': len(frames),
        'notes_count': len(seen_notes),
        'tables_count': 0,
        'table_titles': [],
        'text_total': len(texts),
        'dim_total': 0,
        'is_stroked_sparse_cad': is_sparse,
        'frames': frame_summaries,
    }


def _ocr_standalone_sparse_cad(
    dwg_path: pathlib.Path,
    cad_meta: dict,
    out_txt: pathlib.Path,
    cache_dir: pathlib.Path,
    work_root: pathlib.Path,
    ocr_backend: str = 'auto',
    max_chars: int = 25000000,
) -> dict:
    """Render a stroked/sparse DWG with no paired PDF and OCR/VLM its rendered drawing."""
    cli = find_cad_cli()
    if not cli:
        return cad_meta
    dwg_sha = file_sha256(dwg_path)
    cache_file = cache_dir / f'dwg_ocr_{dwg_sha}_v1.txt'
    ocr_text = ''
    eng_label = ''
    from_cache = False
    if cache_file.is_file():
        ocr_text = cache_file.read_text(encoding='utf-8', errors='ignore').strip()
        if ocr_text:
            eng_label = 'cache'
            from_cache = True

    if not ocr_text:
        cad_env = {**os.environ, 'CADPEEK_WORKING_SET_MB': os.environ.get('CADPEEK_WORKING_SET_MB', '6144')}
        with tempfile.TemporaryDirectory(prefix='s0_sparse_dwg_') as td:
            td_p = pathlib.Path(td)
            tmp_pdf = td_p / 'rendered.pdf'
            r_pdf = subprocess.run(
                [cli, 'render', str(dwg_path), '-o', str(tmp_pdf), '--layout', 'auto'],
                capture_output=True, text=True, timeout=120, env=cad_env,
            )
            if r_pdf.returncode == 0 and tmp_pdf.is_file() and tmp_pdf.stat().st_size > 1000:
                total_p, dims_map = inspect_pdf_geometry(tmp_pdf)
                chunks: list[str] = []
                engs: set[str] = set()
                for pno in range(1, total_p + 1):
                    # Ensure large blueprint multi-crop routing even if layout page is A4
                    eff_dims = (max(dims_map[pno][0], 1200.0), max(dims_map[pno][1], 850.0))
                    try:
                        _p, ptxt, eng, _c = _ocr_single_pdf_page(
                            tmp_pdf, f'dwgpdf_{dwg_sha[:24]}', pno, total_p, eff_dims, cache_dir, work_root, ocr_backend=ocr_backend,
                        )
                        if ptxt.strip():
                            chunks.append(f'=== [渲染第 {pno}/{total_p} 页 | {eng}] ===\n{ptxt.strip()}')
                            engs.add(eng)
                    except Exception as exc:
                        chunks.append(f'=== [渲染第 {pno}/{total_p} 页 | 识读异常: {str(exc)[:140]}] ===')
                ocr_text = '\n\n'.join(chunks).strip()
                eng_label = ','.join(sorted(engs)) or ocr_backend

            if not ocr_text:
                tmp_png = td_p / 'rendered.png'
                r_png = subprocess.run(
                    [cli, 'render', str(dwg_path), '-o', str(tmp_png), '--theme', 'bw', '--max-px', '3600'],
                    capture_output=True, text=True, timeout=120, env=cad_env,
                )
                if r_png.returncode == 0 and tmp_png.is_file() and tmp_png.stat().st_size > 1000:
                    raw_b = tmp_png.read_bytes()
                    norm_b, norm_m, _rot, _ex = normalize_image_orientation_bytes(raw_b, 'image/png', cache_dir=cache_dir)
                    txt, eng = _ocr_image_bytes_with_fallback(norm_b, norm_m, prompt_text='Text Recognition:', timeout=120)
                    if txt.strip():
                        ocr_text = txt.strip()
                        eng_label = eng

        if ocr_text:
            cache_file.write_text(ocr_text, encoding='utf-8')

    if ocr_text:
        base_txt = out_txt.read_text(encoding='utf-8', errors='ignore') if out_txt.is_file() else ''
        merged = (
            base_txt.rstrip()
            + f'\n\n=== [炸散反导CAD渲染视觉识读: {eng_label}] ===\n'
            + ocr_text
            + '\n'
        ).strip()
        w = write_extracted_text(out_txt, merged, max_chars=max_chars)
        cad_meta.update(w)
        cad_meta['read_mode'] = 'maiyulao_cad_stroked_render_ocr'
        cad_meta['stroked_render_ocr'] = True
        cad_meta['stroked_render_ocr_cache'] = from_cache
        cad_meta['ocr_engines'] = sorted(set((cad_meta.get('ocr_engines') or []) + [eng_label]))
    return cad_meta


def inspect_pdf_geometry(path: pathlib.Path) -> tuple[int, dict[int, tuple[float, float]]]:
    """Get exact total page count and per-page visual (width_pt, height_pt) accounting for rotation."""
    if _fitz is not None:
        try:
            with _fitz.open(str(path)) as doc:
                total = max(1, len(doc))
                vis_dims = {i + 1: (float(doc[i].rect.width), float(doc[i].rect.height)) for i in range(len(doc))}
                return total, vis_dims
        except Exception:
            pass

    pages_count = 0
    try:
        res0 = subprocess.run(['pdfinfo', str(path)], capture_output=True, text=True, timeout=20)
        for ln in res0.stdout.splitlines():
            m = re.match(r'^Pages:\s+(\d+)', ln)
            if m:
                pages_count = int(m.group(1))
                break
    except Exception:
        return 1, {1: (595.0, 842.0)}
    pages_count = max(1, pages_count)

    sizes: dict[int, tuple[float, float]] = {}
    rots: dict[int, int] = {}
    try:
        res = subprocess.run(['pdfinfo', '-f', '1', '-l', str(pages_count), str(path)], capture_output=True, text=True, timeout=60)
        for ln in res.stdout.splitlines():
            msz = re.match(r'^Page\s+(\d+)\s+size:\s+([\d.]+)\s+x\s+([\d.]+)\s+pts', ln)
            if msz:
                sizes[int(msz.group(1))] = (float(msz.group(2)), float(msz.group(3)))
            mrot = re.match(r'^Page\s+(\d+)\s+rot:\s+(-?\d+)', ln)
            if mrot:
                rots[int(mrot.group(1))] = int(mrot.group(2)) % 360
    except Exception:
        pass

    vis_dims: dict[int, tuple[float, float]] = {}
    for pno in range(1, pages_count + 1):
        w, h = sizes.get(pno, (595.0, 842.0))
        if rots.get(pno, 0) in (90, 270):
            w, h = h, w
        vis_dims[pno] = (w, h)
    return pages_count, vis_dims


def strip_stamp_boilerplate(page_text: str) -> tuple[str, int]:
    eff_lines = [ln.strip() for ln in (page_text or '').splitlines() if ln.strip() and not STAMP_BOILERPLATE_RE.search(ln)]
    eff_text = '\n'.join(eff_lines)
    eff_chars = len(re.sub(r'\s+', '', eff_text))
    return eff_text, eff_chars


def _norm_header_footer(txt: str) -> str:
    s = re.sub(r'\s+', ' ', (txt or '')).strip()
    s = re.sub(r'第\s*\d+\s*页(?:\s*共\s*\d+\s*页)?', '第N页', s)
    s = re.sub(r'^\d+\s*/\s*\d+$', 'N/N', s)
    s = re.sub(r'^\d{1,4}$', 'N', s)
    return s


def _rect_center_inside(inner: tuple[float, float, float, float], outer: tuple[float, float, float, float]) -> bool:
    cx = 0.5 * (inner[0] + inner[2])
    cy = 0.5 * (inner[1] + inner[3])
    return (outer[0] - 2.0) <= cx <= (outer[2] + 2.0) and (outer[1] - 2.0) <= cy <= (outer[3] + 2.0)


def _extract_native_bookmarks(doc) -> list[dict]:
    try:
        raw_toc = doc.get_toc(simple=True) or []
    except Exception:
        return []
    cleaned: list[dict] = []
    for item in raw_toc:
        if len(item) < 3:
            continue
        lvl, title, page = int(item[0]), re.sub(r'\s+', ' ', str(item[1] or '')).strip(), int(item[2])
        if page <= 0 or not title:
            continue
        if ACAD_NOISE_BOOKMARK_RE.match(title):
            continue
        cleaned.append({'level': max(1, min(4, lvl)), 'title': title[:120], 'page': page})
    return cleaned


def _extract_font_hierarchy_toc(doc, native_pnos: set[int]) -> list[dict]:
    """Tier-2 TOC fallback: cluster font sizes across native pages when PDF lacks embedded bookmarks."""
    size_counts: collections.Counter[float] = collections.Counter()
    page_spans_cache: list[tuple[int, float, list[tuple[float, float, float, bool, str]]]] = []

    for pno in sorted(native_pnos):
        if pno < 1 or pno > len(doc):
            continue
        page = doc[pno - 1]
        ph = float(page.rect.height or 842.0)
        try:
            pdict = page.get_text('dict')
        except Exception:
            continue
        line_items: list[tuple[float, float, float, bool, str]] = []
        for blk in (pdict.get('blocks') or []):
            if blk.get('type') != 0:
                continue
            for ln in (blk.get('lines') or []):
                bbox = ln.get('bbox') or (0.0, 0.0, 0.0, 0.0)
                y0, y1 = float(bbox[1]), float(bbox[3])
                if y0 < ph * 0.06 or y1 > ph * 0.94:
                    continue
                spans = [s for s in (ln.get('spans') or []) if str(s.get('text') or '').strip()]
                if not spans:
                    continue
                txt = re.sub(r'\s+', ' ', ''.join(str(s.get('text') or '') for s in spans)).strip()
                if not txt:
                    continue
                max_sz = round(max(float(s.get('size') or 0.0) for s in spans), 1)
                is_bold = any(bool(int(s.get('flags') or 0) & 16) or ('bold' in str(s.get('font') or '').lower()) for s in spans)
                for s in spans:
                    st = str(s.get('text') or '').strip()
                    if st:
                        size_counts[round(float(s.get('size') or 0.0), 1)] += len(st)
                line_items.append((y0, max_sz, float(bbox[0]), is_bold, txt))
        page_spans_cache.append((pno, ph, line_items))

    if not size_counts:
        return []
    body_size = size_counts.most_common(1)[0][0]
    candidates: list[dict] = []
    seen_tp: set[tuple[int, str]] = set()
    for pno, _ph, items in page_spans_cache:
        for _y0, sz, _x0, is_bold, txt in items:
            if len(txt) < 2 or len(txt) > 58:
                continue
            if TOC_DOT_RE.search(txt) or txt.endswith(('。', '；', '，', '、')):
                continue
            is_larger = sz >= body_size + 1.2
            is_numbered_bold = is_bold and bool(STRICT_OCR_HEADING_RE.match(txt)) and sz >= body_size - 0.1
            if not (is_larger or is_numbered_bold):
                continue
            if re.match(r'^[\d.\s\-/%+]+$', txt) or STAMP_BOILERPLATE_RE.search(txt):
                continue
            key = (pno, txt)
            if key in seen_tp:
                continue
            seen_tp.add(key)
            candidates.append({'size': sz if is_larger else body_size, 'title': txt, 'page': pno})

    if len(candidates) < 2:
        return []
    distinct_sizes = sorted({c['size'] for c in candidates}, reverse=True)[:3]
    lvl_map = {sz: i + 1 for i, sz in enumerate(distinct_sizes)}
    return [
        {'level': lvl_map.get(c['size'], 3), 'title': c['title'][:120], 'page': c['page']}
        for c in candidates
    ]


def _is_sandwich_ocr_page(doc, page, eff_chars: int) -> bool:
    """Detect scanned pages with a pre-existing invisible OCR overlay (ISO 32000-1 `3 Tr` or 0-vector full-page image)."""
    if eff_chars < PAGE_NATIVE_MIN_EFF_CHARS:
        return False
    try:
        draw_count = len(page.get_drawings())
    except Exception:
        draw_count = 0
    if draw_count > SANDWICH_MAX_DRAWINGS:
        return False
    prect = page.rect
    parea = max(1.0, float(prect.width or 1.0) * float(prect.height or 1.0))
    max_cov = 0.0
    try:
        for info in (page.get_image_info() or []):
            bb = _fitz.Rect(info['bbox']) & prect
            if not bb.is_empty:
                max_cov = max(max_cov, float(bb.width * bb.height) / parea)
    except Exception:
        return False
    if max_cov < SANDWICH_FULL_IMG_COVERAGE:
        return False
    if draw_count == 0:
        return True
    try:
        stream_bytes = b''.join((doc.xref_stream(xref) or b'') for xref in (page.get_contents() or []))
        return bool(SANDWICH_TR3_RE.search(stream_bytes))
    except Exception:
        return False


def extract_pdf_pymupdf_insights(path: pathlib.Path) -> dict:
    """
    Single-pass PyMuPDF inspector for native text, sandwich-OCR detection, TOC waterfall,
    running header/footer removal, and structured Markdown table conversion.
    """
    if _fitz is None:
        return {'ok': False}
    try:
        doc = _fitz.open(str(path))
    except Exception:
        return {'ok': False}

    try:
        total_pages = max(1, len(doc))
        vis_dims: dict[int, tuple[float, float]] = {}
        raw_texts: dict[int, str] = {}
        native_pnos: set[int] = set()
        sandwich_ocr_pnos: set[int] = set()
        edge_counter: collections.Counter[str] = collections.Counter()

        # Pass 1: geometry, native vs sandwich-OCR classification, running header/footer frequencies
        for i in range(len(doc)):
            pno = i + 1
            page = doc[i]
            vis_dims[pno] = (float(page.rect.width or 595.0), float(page.rect.height or 842.0))
            ptxt = page.get_text('text') or ''
            raw_texts[pno] = ptxt
            _eff_t, eff_chars = strip_stamp_boilerplate(ptxt)
            if eff_chars >= PAGE_NATIVE_MIN_EFF_CHARS:
                if _is_sandwich_ocr_page(doc, page, eff_chars):
                    sandwich_ocr_pnos.add(pno)
                    continue
                native_pnos.add(pno)
                ph = float(page.rect.height or 842.0)
                seen_edge: set[str] = set()
                try:
                    for blk in page.get_text('blocks'):
                        if len(blk) >= 7 and blk[6] == 0:
                            y0, y1, btxt = float(blk[1]), float(blk[3]), str(blk[4] or '').strip()
                            if (y1 <= ph * 0.075 or y0 >= ph * 0.925) and 1 <= len(btxt) <= 80:
                                norm = _norm_header_footer(btxt)
                                if norm and norm not in seen_edge:
                                    seen_edge.add(norm)
                                    edge_counter[norm] += 1
                except Exception:
                    pass

        min_repeat = max(3, int(len(native_pnos) * 0.20))
        running_hf = {k for k, cnt in edge_counter.items() if cnt >= min_repeat}

        # Pass 2: clean native prose + structured Markdown tables (skip find_tables on ultra-dense vector drawings)
        clean_pages: dict[int, str] = {}
        pdf_tables: list[str] = []
        seen_tbl_sig: set[str] = set()

        for pno in sorted(native_pnos):
            page = doc[pno - 1]
            ph = float(page.rect.height or 842.0)
            table_entries: list[tuple[float, tuple[float, float, float, float], str]] = []
            draw_count = 0
            try:
                draw_count = len(page.get_drawings())
            except Exception:
                draw_count = 0

            if draw_count <= FIND_TABLES_MAX_DRAWINGS and hasattr(page, 'find_tables'):
                try:
                    tf = page.find_tables()
                    for tbl in (tf.tables or []):
                        if int(getattr(tbl, 'row_count', 0) or 0) < 2 or int(getattr(tbl, 'col_count', 0) or 0) < 2:
                            continue
                        md_tbl = str(tbl.to_markdown() or '').strip()
                        if not md_tbl:
                            continue
                        tbb = tuple(float(v) for v in tbl.bbox)
                        table_entries.append((tbb[1], tbb, md_tbl))
                except Exception:
                    pass

            try:
                raw_blocks = page.get_text('blocks')
            except Exception:
                raw_blocks = []

            prose_blocks: list[tuple[float, float, str]] = []
            caption_candidates: list[tuple[float, str]] = []
            for blk in raw_blocks:
                if len(blk) < 7 or blk[6] != 0:
                    continue
                bb = (float(blk[0]), float(blk[1]), float(blk[2]), float(blk[3]))
                btxt = str(blk[4] or '').strip()
                if not btxt:
                    continue
                if (bb[3] <= ph * 0.075 or bb[1] >= ph * 0.925) and _norm_header_footer(btxt) in running_hf:
                    continue
                if any(_rect_center_inside(bb, tbb) for _ty, tbb, _tmd in table_entries):
                    continue
                prose_blocks.append((bb[1], bb[0], btxt))
                first_ln = btxt.splitlines()[0].strip()
                if TABLE_CAPTION_RE.match(first_ln):
                    caption_candidates.append((bb[3], first_ln))

            if table_entries:
                ordered_elems: list[tuple[float, float, str]] = list(prose_blocks)
                for ty, tbb, tmd in table_entries:
                    ordered_elems.append((ty, tbb[0], f'\n{tmd}\n'))
                    cap = ''
                    above = [(ty - cy1, ctxt) for cy1, ctxt in caption_candidates if 0.0 <= (ty - cy1) <= 75.0]
                    if above:
                        above.sort()
                        cap = above[0][1]
                    header_ln = tmd.splitlines()[0].strip()[:70] if tmd else ''
                    lbl = f'p.{pno} {cap}' if cap else f'p.{pno} {header_ln}'
                    if lbl not in seen_tbl_sig:
                        seen_tbl_sig.add(lbl)
                        pdf_tables.append(lbl)
                ordered_elems.sort(key=lambda x: (round(x[0], 1), round(x[1], 1)))
                clean_pages[pno] = '\n'.join(x[2] for x in ordered_elems).strip()
            else:
                if prose_blocks:
                    prose_blocks.sort(key=lambda x: (round(x[0], 1), round(x[1], 1)))
                    clean_pages[pno] = '\n'.join(x[2] for x in prose_blocks).strip()
                else:
                    clean_pages[pno] = raw_texts[pno].strip()

        # Pass 3: TOC waterfall (native bookmarks -> font-size hierarchy ONLY on predominantly native non-sandwich PDFs)
        toc_entries = _extract_native_bookmarks(doc)
        toc_source = ''
        if len(toc_entries) >= 2:
            toc_source = 'pdf_native_bookmarks'
        elif (
            native_pnos
            and (len(native_pnos) / float(max(1, total_pages))) >= 0.5
            and len(sandwich_ocr_pnos) <= int(total_pages * 0.2)
        ):
            toc_entries = _extract_font_hierarchy_toc(doc, native_pnos)
            if toc_entries:
                toc_source = 'pdf_font_hierarchy'

        return {
            'ok': True,
            'total_pages': total_pages,
            'vis_dims': vis_dims,
            'raw_texts': raw_texts,
            'clean_pages': clean_pages,
            'native_pnos': native_pnos,
            'sandwich_ocr_pnos': sandwich_ocr_pnos,
            'sandwich_ocr_pages': len(sandwich_ocr_pnos),
            'toc_entries': toc_entries,
            'toc_source': toc_source,
            'pdf_tables': pdf_tables,
            'running_hf_removed': len(running_hf),
        }
    finally:
        doc.close()


def extract_pdf_native_pages(path: pathlib.Path, total_pages: int) -> list[str]:
    """Fallback pdftotext extractor when PyMuPDF is unavailable."""
    try:
        res = subprocess.run(['pdftotext', '-layout', str(path), '-'], capture_output=True, text=True, timeout=180)
        if res.returncode == 0:
            raw_parts = res.stdout.split('\x0c')
            if len(raw_parts) == total_pages + 1 and not raw_parts[-1].strip():
                raw_parts = raw_parts[:-1]
            if len(raw_parts) == total_pages:
                return raw_parts
    except Exception:
        pass
    out_pages: list[str] = []
    for pno in range(1, total_pages + 1):
        try:
            r1 = subprocess.run(['pdftotext', '-f', str(pno), '-l', str(pno), '-layout', str(path), '-'], capture_output=True, text=True, timeout=30)
            out_pages.append(r1.stdout if r1.returncode == 0 else '')
        except Exception:
            out_pages.append('')
    return out_pages


def _merge_blueprint_page_output(pr: dict, pno: int) -> str:
    md_block = str(pr.get('markdown') or '').strip()
    parsed = pr.get('parsed') or {}
    raw_block = str(parsed.get('raw_text') or '').strip()
    backend_used = str(pr.get('backend_used') or 'blueprint-ocr')
    chunks = [f'[图纸识读后端: {backend_used} | 第 {pno} 页]']
    if md_block:
        chunks.append(md_block)
    if raw_block and raw_block not in md_block:
        chunks.append('### 识读原文全文（防漏表漏注）\n' + raw_block)
    return '\n\n'.join(chunks).strip()


def _render_pdf_page_jpeg(pdf_path: pathlib.Path, pno: int, max_side: int = 1800, doc_handle=None) -> bytes:
    if _fitz is not None:
        try:
            doc = doc_handle if doc_handle is not None else _fitz.open(str(pdf_path))
            try:
                page = doc[pno - 1]
                w, h = float(page.rect.width or 595.0), float(page.rect.height or 842.0)
                zoom = max(1.0, min(4.0, float(max_side) / max(1.0, max(w, h))))
                pix = page.get_pixmap(matrix=_fitz.Matrix(zoom, zoom), colorspace=_fitz.csRGB, alpha=False)
                return pix.tobytes('jpeg', jpg_quality=85)
            finally:
                if doc_handle is None:
                    doc.close()
        except Exception:
            pass
    with tempfile.TemporaryDirectory(prefix='s0_pdf_a4_') as td:
        prefix = pathlib.Path(td) / f'p{pno:04d}'
        r_img = subprocess.run(
            ['pdftoppm', '-jpeg', '-jpegopt', 'quality=85', '-scale-to', str(max_side), '-f', str(pno), '-l', str(pno), '-singlefile', str(pdf_path), str(prefix)],
            capture_output=True, text=True, timeout=60,
        )
        jpg = pathlib.Path(f'{prefix}.jpg')
        if r_img.returncode != 0 or not jpg.is_file():
            raise RuntimeError(f'pdftoppm failed on page {pno}: {r_img.stderr[:180]}')
        return jpg.read_bytes()


def _sanitize_orthogonal_blueprint_dims(md_text: str) -> str:
    """Enforce orthogonal projection axiom on both fresh and cached blueprint page markdown."""
    if not md_text or 'width_m=' not in md_text or '- **洞室尺寸**:' not in md_text:
        return md_text
    # Check title + raw_text section without being fooled by boilerplate
    is_long_only = bool(
        (
            re.search(r'沿[^;\n]{1,30}中心线纵剖面', md_text)
            or re.search(r'##\s*蓝图第\s*\d+\s*页[：:][^\n]*(?:纵剖面|纵断面)', md_text)
        )
        and not re.search(r'横断面|横剖面|平面图', md_text)
    )
    if not is_long_only:
        return md_text
    out_lines: list[str] = []
    for ln in md_text.splitlines():
        if ln.startswith('- **洞室尺寸**:') and 'width_m=' in ln:
            ln = re.sub(
                r'\bwidth_m=([0-9.]+)',
                r'longitudinal_span_or_bay_m=\1(纵剖面水平向尺寸，非横断面跨度)',
                ln,
            )
        out_lines.append(ln)
    return '\n'.join(out_lines)


def _lookup_cached_pdf_page(cache_dir: pathlib.Path, pdf_sha: str, pno: int) -> tuple[str, str] | None:
    for tag in ('rot90_v3', 'rot180_v3', 'rot270_v3', 'rotexif_v3', 'v2'):
        cand = cache_dir / f'{pdf_sha}_p{pno:04d}_{tag}.txt'
        if cand.is_file():
            cached = cand.read_text(encoding='utf-8', errors='ignore').strip()
            if cached:
                label = 'cache' if tag == 'v2' else f'cache-{tag[:-3]}'
                return cached, label
    return None


def _ocr_single_pdf_page(
    pdf_path: pathlib.Path,
    pdf_sha: str,
    pno: int,
    total_pages: int,
    vis_dims: tuple[float, float],
    cache_dir: pathlib.Path,
    work_root: pathlib.Path,
    ocr_backend: str = 'auto',
    doc_handle=None,
) -> tuple[int, str, str, bool]:
    """Return (pno, page_text, engine_label, from_cache). Checks SHA-256 page cache BEFORE opening/rendering PDF."""
    is_large = max(vis_dims[0], vis_dims[1]) >= DEFAULT_LARGE_DRAWING_PT
    if is_large:
        cache_file = cache_dir / f'{pdf_sha}_p{pno:04d}_v2.txt'
        if cache_file.is_file():
            cached = cache_file.read_text(encoding='utf-8', errors='ignore').strip()
            if cached:
                return pno, _sanitize_orthogonal_blueprint_dims(cached), 'cache', True
        sbp = _import_sbp()
        if sbp is None:
            raise RuntimeError('scan_blueprint_parser.py missing')
        p_work = work_root / f'{pdf_sha[:12]}_p{pno:04d}'
        res = sbp.parse_pdf_blueprint(
            str(pdf_path),
            str(p_work),
            pages=[pno],
            backend=ocr_backend,
            force_ocr=True,
            timeout=120,
        )
        shutil.rmtree(p_work, ignore_errors=True)
        proc = res.get('processed_pages') or []
        if not proc:
            raise RuntimeError(f'scan_blueprint_parser returned 0 pages for page {pno}')
        text = _sanitize_orthogonal_blueprint_dims(_merge_blueprint_page_output(proc[0], pno))
        eng = str(proc[0].get('backend_used') or ocr_backend)
        if text:
            cache_file.write_text(text, encoding='utf-8')
        return pno, text, eng, False

    hit = _lookup_cached_pdf_page(cache_dir, pdf_sha, pno)
    if hit is not None:
        cached_txt, cached_lbl = hit
        return pno, cached_txt, cached_lbl, True

    raw_jpg = _render_pdf_page_jpeg(pdf_path, pno, max_side=1800, doc_handle=doc_handle)
    norm_jpg, norm_mime, rot_deg, exif_rot = normalize_image_orientation_bytes(raw_jpg, 'image/jpeg', cache_dir=cache_dir)
    if rot_deg != 0 or exif_rot:
        rot_tag = f'rot{rot_deg}' if rot_deg != 0 else 'rotexif'
        cache_file = cache_dir / f'{pdf_sha}_p{pno:04d}_{rot_tag}_v3.txt'
    else:
        cache_file = cache_dir / f'{pdf_sha}_p{pno:04d}_v2.txt'
    if cache_file.is_file():
        cached = cache_file.read_text(encoding='utf-8', errors='ignore').strip()
        if cached:
            return pno, cached, 'cache' if rot_deg == 0 else f'cache-rot{rot_deg}', True
    try:
        txt, eng = _ocr_image_bytes_with_fallback(
            norm_jpg, norm_mime, prompt_text='Text Recognition:', timeout=90, max_tokens=3072,
        )
    except RuntimeError as exc:
        if 'context overflow' not in str(exc).lower():
            raise
        low_jpg = _render_pdf_page_jpeg(pdf_path, pno, max_side=1400, doc_handle=doc_handle)
        low_norm, low_mime, rot_deg2, exif_rot2 = normalize_image_orientation_bytes(low_jpg, 'image/jpeg', cache_dir=cache_dir)
        rot_deg = rot_deg2 or rot_deg
        exif_rot = exif_rot2 or exif_rot
        endpoint, model, api_key = _resolve_glm_ocr_endpoint()
        try:
            txt = _call_openai_vision_bytes(
                low_norm, low_mime, endpoint, model, 'Text Recognition:',
                api_key=api_key, max_tokens=2048, timeout=90,
            )
            eng = 'glm-ocr-lowres'
        except Exception:
            txt, eng = _ocr_image_bytes_with_fallback(
                low_norm, low_mime, prompt_text='Text Recognition:', timeout=90, max_tokens=2048,
            )
    if rot_deg != 0:
        eng = f'{eng}-rot{rot_deg}'
    if txt:
        cache_file.write_text(txt, encoding='utf-8')
    return pno, txt, eng, False


def extract_pdf_full(
    path: pathlib.Path,
    out_txt: pathlib.Path,
    paired_cad: pathlib.Path | None,
    paired_is_sparse: bool,
    cache_dir: pathlib.Path,
    work_root: pathlib.Path,
    ocr_backend: str = 'auto',
    auto_ocr: bool = True,
    max_chars: int = 25000000,
) -> dict:
    """Lossless all-page PDF extractor with PyMuPDF TOC waterfall, Markdown tables, and sparse-CAD fallback."""
    pdf_sha = file_sha256(path)
    pymu = extract_pdf_pymupdf_insights(path)
    if pymu.get('ok'):
        total_pages = pymu['total_pages']
        vis_dims_map = pymu['vis_dims']
        raw_texts = pymu['raw_texts']
        clean_pages = pymu['clean_pages']
        native_pnos = pymu['native_pnos']
        sandwich_ocr_pnos = pymu.get('sandwich_ocr_pnos') or set()
        toc_entries = pymu['toc_entries']
        toc_source = pymu['toc_source']
        pdf_tables = pymu['pdf_tables']
        hf_removed = pymu['running_hf_removed']
    else:
        total_pages, vis_dims_map = inspect_pdf_geometry(path)
        raw_list = extract_pdf_native_pages(path, total_pages)
        raw_texts = {i + 1: raw_list[i] for i in range(len(raw_list))}
        clean_pages = {p: raw_texts[p].strip() for p in range(1, total_pages + 1)}
        native_pnos = {p for p in range(1, total_pages + 1) if strip_stamp_boilerplate(raw_texts[p])[1] >= PAGE_NATIVE_MIN_EFF_CHARS}
        sandwich_ocr_pnos = set()
        toc_entries = []
        toc_source = ''
        pdf_tables = []
        hf_removed = 0

    page_blocks: dict[int, str] = {}
    native_pages = 0
    paired_skipped_pages = 0
    pending_large: list[int] = []
    pending_std: list[int] = []
    ocr_pages_ok = 0
    ocr_cache_hits = 0
    ocr_errors: list[str] = []
    engines_used: set[str] = set()

    skip_non_native_for_cad = (paired_cad is not None and not paired_is_sparse)
    for pno in range(1, total_pages + 1):
        if pno in native_pnos:
            native_pages += 1
            page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 原生文字层] ===\n{clean_pages.get(pno, "").strip()}'
        elif skip_non_native_for_cad:
            paired_skipped_pages += 1
            page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 配对CAD矢量覆盖: {paired_cad.name}] ==='
        elif max(vis_dims_map[pno]) >= DEFAULT_LARGE_DRAWING_PT:
            pending_large.append(pno)
        else:
            pending_std.append(pno)

    if auto_ocr and (pending_large or pending_std):
        if pending_large:
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
                futs = {
                    pool.submit(
                        _ocr_single_pdf_page, path, pdf_sha, pno, total_pages, vis_dims_map[pno], cache_dir, work_root, ocr_backend,
                    ): pno
                    for pno in pending_large
                }
                for fut in concurrent.futures.as_completed(futs):
                    pno = futs[fut]
                    try:
                        _p, txt, eng, is_cached = fut.result()
                        if txt.strip():
                            ocr_pages_ok += 1
                            if is_cached:
                                ocr_cache_hits += 1
                            engines_used.add(eng)
                            page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 蓝图视觉识读:{eng}] ===\n{txt.strip()}'
                        else:
                            ocr_errors.append(f'p{pno}: empty_ocr')
                            page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 识读返回为空] ==='
                    except Exception as exc:
                        ocr_errors.append(f'p{pno}: {str(exc)[:180]}')
                        page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 识读异常: {str(exc)[:120]}] ==='

        if pending_std:
            std_workers = max(1, min(16, int(os.environ.get('STAGE0_GLM_OCR_CONCURRENCY', '12'))))
            tls = threading.local()
            opened_docs: list = []
            docs_lock = threading.Lock()

            def _run_std_page(pno_arg: int) -> tuple[int, str, str, bool]:
                doc_h = getattr(tls, 'doc', None)
                if _fitz is not None and doc_h is None and _lookup_cached_pdf_page(cache_dir, pdf_sha, pno_arg) is None:
                    # Only open the PDF inside the worker thread if cache misses
                    doc_h = _fitz.open(str(path))
                    tls.doc = doc_h
                    with docs_lock:
                        opened_docs.append(doc_h)
                return _ocr_single_pdf_page(
                    path, pdf_sha, pno_arg, total_pages, vis_dims_map[pno_arg],
                    cache_dir, work_root, ocr_backend, doc_handle=doc_h,
                )

            try:
                with concurrent.futures.ThreadPoolExecutor(max_workers=std_workers) as pool:
                    futs = {pool.submit(_run_std_page, pno): pno for pno in pending_std}
                    for fut in concurrent.futures.as_completed(futs):
                        pno = futs[fut]
                        try:
                            _p, txt, eng, is_cached = fut.result()
                            if txt.strip():
                                ocr_pages_ok += 1
                                if is_cached:
                                    ocr_cache_hits += 1
                                engines_used.add(eng)
                                page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 文档OCR:{eng}] ===\n{txt.strip()}'
                            else:
                                ocr_errors.append(f'p{pno}: empty_ocr')
                                if pno in sandwich_ocr_pnos and strip_stamp_boilerplate(raw_texts.get(pno, ''))[1] >= PAGE_NATIVE_MIN_EFF_CHARS:
                                    page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 识读返回为空-回退旧OCR层] ===\n{raw_texts.get(pno, "").strip()}'
                                else:
                                    page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 识读返回为空] ==='
                        except Exception as exc:
                            ocr_errors.append(f'p{pno}: {str(exc)[:180]}')
                            if pno in sandwich_ocr_pnos and strip_stamp_boilerplate(raw_texts.get(pno, ''))[1] >= PAGE_NATIVE_MIN_EFF_CHARS:
                                page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 识读异常回退旧OCR层: {str(exc)[:100]}] ===\n{raw_texts.get(pno, "").strip()}'
                            else:
                                page_blocks[pno] = f'=== [第 {pno}/{total_pages} 页 | 识读异常: {str(exc)[:120]}] ==='
            finally:
                for dh in opened_docs:
                    with contextlib.suppress(Exception):
                        dh.close()

    pending_total = len(pending_large) + len(pending_std)
    unresolved = max(0, pending_total - ocr_pages_ok)

    if pending_total == 0 and native_pages == 0 and skip_non_native_for_cad:
        return {
            'status': 'paired_with_cad_skip_vlm',
            'read_mode': 'paired_cad_use_maiyulao_plugin',
            'paired_cad': str(paired_cad),
            'paired_is_sparse': False,
            'pages': total_pages,
            'native_pages': 0,
            'ocr_pages': 0,
            'paired_skipped_pages': paired_skipped_pages,
            'chars': 0,
            'effective_chars': 0,
            'needs_vlm': False,
            'toc_entries': toc_entries,
            'toc_source': toc_source,
            'pdf_tables': pdf_tables,
            'page_dims_pt': {str(k): [round(v[0], 1), round(v[1], 1)] for k, v in vis_dims_map.items()},
        }

    ordered_text = '\n\n'.join(page_blocks.get(pno, f'=== [第 {pno}/{total_pages} 页 | 未提取] ===') for pno in range(1, total_pages + 1)).strip()
    written = write_extracted_text(out_txt, ordered_text, max_chars=max_chars)
    eff_total = sum(strip_stamp_boilerplate(raw_texts.get(p, ''))[1] for p in range(1, total_pages + 1))

    if unresolved > 0:
        status = 'partial_ocr_error' if (native_pages > 0 or ocr_pages_ok > 0) else 'scanned_no_cad_vlm_fallback'
        read_mode = 'vlm_fallback_no_cad'
    elif paired_cad is not None and paired_is_sparse:
        status = 'ok'
        read_mode = 'full_page_ocr_sparse_cad_backfill'
    elif paired_cad is not None and paired_skipped_pages > 0:
        status = 'ok'
        read_mode = 'hybrid_native_and_paired_cad'
    elif ocr_pages_ok > 0 and native_pages > 0:
        status = 'ok'
        read_mode = 'hybrid_native_and_ocr'
    elif ocr_pages_ok > 0:
        status = 'ok'
        read_mode = 'full_page_ocr'
    else:
        status = 'ok'
        read_mode = 'text_direct'

    res = {
        'status': status,
        'read_mode': read_mode,
        'pages': total_pages,
        'native_pages': native_pages,
        'sandwich_ocr_pages': len(sandwich_ocr_pnos),
        'ocr_pages': ocr_pages_ok,
        'ocr_cache_hits': ocr_cache_hits,
        'paired_skipped_pages': paired_skipped_pages,
        'paired_is_sparse': paired_is_sparse,
        'ocr_engines': sorted(engines_used),
        'toc_source': toc_source,
        'toc_entries': toc_entries,
        'pdf_tables': pdf_tables,
        'running_hf_removed': hf_removed,
        'page_dims_pt': {str(k): [round(v[0], 1), round(v[1], 1)] for k, v in vis_dims_map.items()},
        'chars': written['chars'],
        'effective_chars': max(eff_total, written['chars'] if ocr_pages_ok > 0 else 0),
        'truncated': written['truncated'],
        'needs_vlm': unresolved > 0,
        'extracted': written['extracted'],
        'extracted_parts': written['extracted_parts'],
        'parts_count': written['parts_count'],
    }
    if paired_cad is not None:
        res['paired_cad'] = str(paired_cad)
    if ocr_errors:
        res['ocr_errors'] = ocr_errors
    return res


def extract_image_file(
    path: pathlib.Path,
    out_txt: pathlib.Path,
    cache_dir: pathlib.Path,
    auto_ocr: bool = True,
    max_chars: int = 25000000,
) -> dict:
    """Extract text/tables from a standalone image uploaded via web chat (EXIF + orientation corrected)."""
    raw_bytes = path.read_bytes()
    sha = hashlib.sha256(raw_bytes).hexdigest()
    mime = mimetypes.guess_type(path.name)[0] or ('image/png' if path.suffix.lower() == '.png' else 'image/jpeg')
    norm_bytes, norm_mime, rot_deg, exif_rot = normalize_image_orientation_bytes(raw_bytes, mime, cache_dir=cache_dir, img_sha=sha)
    if not auto_ocr:
        return {'status': 'skipped_no_ocr', 'read_mode': 'image_skipped', 'chars': 0, 'needs_vlm': True, 'orientation_rotated': rot_deg}

    cache_file = cache_dir / (f'img_rot{rot_deg}_{sha}.txt' if rot_deg != 0 else (f'img_rotexif_{sha}.txt' if exif_rot else f'img_{sha}.txt'))
    eng_label = ''
    txt = ''
    from_cache = False
    if cache_file.is_file():
        txt = cache_file.read_text(encoding='utf-8', errors='ignore').strip()
        if txt:
            eng_label = 'cache'
            from_cache = True
    if not txt:
        try:
            txt, eng_label = _ocr_image_bytes_with_fallback(norm_bytes, norm_mime, prompt_text='Text Recognition:', timeout=90)
            if txt.strip():
                cache_file.write_text(txt.strip(), encoding='utf-8')
        except Exception as exc:
            return {
                'status': 'error',
                'read_mode': 'standalone_image_ocr_error',
                'error': str(exc)[:180],
                'chars': 0,
                'needs_vlm': True,
                'orientation_rotated': rot_deg,
            }

    header = f'=== [独立图纸/照片识读: {path.name} | 后端={eng_label} | 自动转正={rot_deg}°] ===\n'
    w = write_extracted_text(out_txt, (header + txt.strip()).strip(), max_chars=max_chars)
    return {
        'status': 'ok',
        'read_mode': 'standalone_image_ocr',
        'ocr_engines': [eng_label],
        'ocr_cache_hits': 1 if from_cache else 0,
        'orientation_rotated': rot_deg,
        'exif_rotated': exif_rot,
        'chars': w['chars'],
        'truncated': w['truncated'],
        'needs_vlm': not bool(txt.strip()),
        'extracted': w['extracted'],
        'extracted_parts': w['extracted_parts'],
        'parts_count': w['parts_count'],
    }


def _heading_prefix_from_style(style_val: str) -> str:
    st = (style_val or '').strip()
    m = HEADING_STYLE_RE.match(st)
    if m:
        return '#' * int(m.group(1)) + ' '
    if st in ('1', '2', '3', '4'):
        return '#' * int(st) + ' '
    return ''


def _pick_ooxml_python() -> str:
    for cand in (
        os.environ.get('DOCX_TRACK_CHANGES_PYTHON', '').strip(),
        str(OOXML_VENV_PYTHON) if OOXML_VENV_PYTHON.is_file() else '',
        os.environ.get('_STAGE0_ORIG_PYTHON', '').strip(),
        shutil.which('python3') or 'python3',
    ):
        if cand and (pathlib.Path(cand).is_file() or cand == 'python3'):
            return cand
    return 'python3'


def _extract_docx_via_inspect(path: pathlib.Path) -> tuple[list[str], int] | None:
    """Reuse canonical eng_14ju/docx_inspect.py, restoring Heading 1~4 Markdown hierarchy and all tables."""
    inspect_py = pathlib.Path(__file__).resolve().parents[2] / 'docx_inspect.py'
    if not inspect_py.is_file():
        return None
    py_exe = _pick_ooxml_python()
    parts: list[str] = []
    plain_chars = 0
    offset = 0
    seen_tables = False
    while True:
        cmd = [
            py_exe, str(inspect_py), str(path),
            '--mode', 'detail',
            '--offset', str(offset),
            '--limit', '500',
            '--include-tables', 'false' if seen_tables else 'true',
        ]
        res = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=120)
        if res.returncode != 0 or not res.stdout.strip():
            return None
        payload = json.loads(res.stdout.strip().splitlines()[-1])
        for p_item in (payload.get('paragraphs') or []):
            if isinstance(p_item, dict):
                t = str(p_item.get('text') or '').strip()
                prefix = _heading_prefix_from_style(str(p_item.get('style') or ''))
            else:
                t = str(p_item).strip()
                prefix = ''
            if t:
                parts.append(f'{prefix}{t}')
                plain_chars += len(t)
        if not seen_tables:
            seen_tables = True
            for ti, tbl in enumerate(payload.get('tables') or [], 1):
                rows = tbl.get('rows') if isinstance(tbl, dict) else tbl
                if not isinstance(rows, list):
                    continue
                parts.append(f'\n[TABLE {ti}]')
                for r in rows:
                    if isinstance(r, list):
                        cells = [str(c).replace('\n', ' ').strip() for c in r]
                        if any(cells):
                            row_s = ' | '.join(cells)
                            parts.append(row_s)
                            plain_chars += len(row_s)
        nxt = payload.get('next_offset')
        if nxt is None or int(nxt) <= offset:
            break
        offset = int(nxt)
    return parts, plain_chars


def _ocr_docx_embedded_images(path: pathlib.Path, cache_dir: pathlib.Path) -> tuple[list[str], int, int, int, list[str]]:
    """OCR all >=10KB embedded scan images inside a .docx with EXIF + cad_orientation auto-rotation."""
    jobs: list[tuple[int, str, bytes, str]] = []
    with zipfile.ZipFile(str(path), 'r') as zf:
        media_names = sorted(n for n in zf.namelist() if n.startswith('word/media/'))
        idx = 0
        for mn in media_names:
            ext = pathlib.Path(mn).suffix.lower()
            if ext not in EMBEDDED_IMG_EXTS:
                continue
            data = zf.read(mn)
            if len(data) < MIN_EMBEDDED_IMG_BYTES:
                continue
            idx += 1
            mime = mimetypes.guess_type(mn)[0] or ('image/png' if ext == '.png' else 'image/jpeg')
            jobs.append((idx, pathlib.Path(mn).name, data, mime))

    if not jobs:
        return [], 0, 0, 0, []

    total_imgs = len(jobs)
    blocks: dict[int, str] = {}
    ok_cnt = 0
    rotated_cnt = 0
    errs: list[str] = []

    def _run_img(job: tuple[int, str, bytes, str]):
        i, fname, data, mime = job
        sha = hashlib.sha256(data).hexdigest()
        send_bytes, send_mime, rot_deg, exif_rot = normalize_image_orientation_bytes(data, mime, cache_dir=cache_dir, img_sha=sha)
        if rot_deg != 0:
            cf = cache_dir / f'img_rot{rot_deg}_{sha}.txt'
        elif exif_rot:
            cf = cache_dir / f'img_rotexif_{sha}.txt'
        else:
            cf = cache_dir / f'img_{sha}.txt'
        if cf.is_file():
            cached = cf.read_text(encoding='utf-8', errors='ignore').strip()
            return i, fname, cached, True, rot_deg, ''
        try:
            txt, _eng = _ocr_image_bytes_with_fallback(send_bytes, send_mime, prompt_text='Text Recognition:', timeout=90)
            cf.write_text(txt, encoding='utf-8')
            return i, fname, txt, False, rot_deg, ''
        except Exception as exc:
            return i, fname, '', False, rot_deg, f'{fname}: {str(exc)[:140]}'

    with concurrent.futures.ThreadPoolExecutor(max_workers=6) as pool:
        for i, fname, txt, _is_cached, rot_deg, err_s in pool.map(_run_img, jobs):
            if rot_deg != 0:
                rotated_cnt += 1
            if err_s:
                errs.append(err_s)
            elif txt.strip():
                ok_cnt += 1
                rot_note = f' [转正{rot_deg}°]' if rot_deg != 0 else ''
                blocks[i] = f'=== [Word内嵌图像识读 {i}/{total_imgs}: {fname}{rot_note}] ===\n{txt.strip()}'

    ordered = [blocks[k] for k in sorted(blocks)]
    return ordered, total_imgs, ok_cnt, rotated_cnt, errs


def extract_docx(path: pathlib.Path, out_txt: pathlib.Path, cache_dir: pathlib.Path, auto_ocr: bool = True, max_chars: int = 25000000) -> dict:
    try:
        magic = path.read_bytes()[:8]
        if magic.startswith((b'{\\rtf', b'\xd0\xcf\x11\xe0')):
            return extract_legacy_office(path, out_txt, '.docx', cache_dir, auto_ocr=auto_ocr, max_chars=max_chars)
        res_ins = _extract_docx_via_inspect(path)
        if res_ins is None:
            return extract_legacy_office(path, out_txt, '.docx', cache_dir, auto_ocr=auto_ocr, max_chars=max_chars)
        parts, plain_chars = res_ins

        img_total = 0
        img_ocr_ok = 0
        img_rotated = 0
        img_ocr_errors: list[str] = []
        if auto_ocr:
            with zipfile.ZipFile(str(path), 'r') as zf:
                big_imgs = [
                    n for n in zf.namelist()
                    if n.startswith('word/media/')
                    and pathlib.Path(n).suffix.lower() in EMBEDDED_IMG_EXTS
                    and zf.getinfo(n).file_size >= MIN_EMBEDDED_IMG_BYTES
                ]
            if big_imgs and (plain_chars / float(len(big_imgs))) < DOCX_IMG_HEAVY_CHARS_PER_IMG:
                img_blocks, img_total, img_ocr_ok, img_rotated, img_ocr_errors = _ocr_docx_embedded_images(path, cache_dir)
                if img_blocks:
                    parts.extend([''] + img_blocks)

        text = '\n'.join(parts)
        w = write_extracted_text(out_txt, text, max_chars=max_chars)
        out = {
            'status': 'ok',
            'read_mode': 'docx_inspect_plus_ocr' if img_ocr_ok > 0 else 'docx_inspect',
            'chars': w['chars'],
            'truncated': w['truncated'],
            'needs_vlm': False,
            'extracted': w['extracted'],
            'extracted_parts': w['extracted_parts'],
            'parts_count': w['parts_count'],
        }
        if img_total > 0:
            out['embedded_images_total'] = img_total
            out['embedded_images_ocr_ok'] = img_ocr_ok
            out['embedded_images_rotated'] = img_rotated
        if img_ocr_errors:
            out['ocr_errors'] = img_ocr_errors
        return out
    except Exception as e:
        return {'status': 'error', 'error': str(e), 'chars': 0, 'needs_vlm': False}


_XLSX_ISLAND_HELPER_SRC = (
    "import re as _re\n"
    "def _is_num_cell(v):\n"
    "    s = v.strip().replace(',', '').rstrip('%')\n"
    "    if not s:\n"
    "        return False\n"
    "    try:\n"
    "        float(s)\n"
    "        return True\n"
    "    except ValueError:\n"
    "        return False\n"
    "def _format_xlsx_workbook_islands(wb):\n"
    "    lines, sheets, table_titles = [], [], []\n"
    "    total_rx = _re.compile(r'^(?:小计|合计|总计|总和)$')\n"
    "    for sname in wb.sheetnames:\n"
    "        sn = str(sname)\n"
    "        sheets.append(sn)\n"
    "        ws = wb[sname]\n"
    "        lines.append('\\n[SHEET ' + sn + ']')\n"
    "        raw_rows = []\n"
    "        for r_idx, row in enumerate(ws.iter_rows(values_only=True), 1):\n"
    "            vals = [('' if v is None else str(v).strip().replace('\\n', ' ')) for v in row]\n"
    "            while vals and vals[-1] == '':\n"
    "                vals.pop()\n"
    "            raw_rows.append((r_idx, vals))\n"
    "        islands, cur = [], []\n"
    "        for i, (r_idx, vals) in enumerate(raw_rows):\n"
    "            non_empty = [v for v in vals if v]\n"
    "            if not non_empty:\n"
    "                if cur:\n"
    "                    islands.append(cur)\n"
    "                    cur = []\n"
    "                continue\n"
    "            if cur:\n"
    "                prev_vals = cur[-1][1]\n"
    "                prev_nums = sum(1 for v in prev_vals if _is_num_cell(v))\n"
    "                prev_has_tot = any(total_rx.match(v) for v in prev_vals[:2] if v)\n"
    "                is_banner = (\n"
    "                    1 <= len(non_empty) <= 2\n"
    "                    and 3 <= len(non_empty[0]) <= 64\n"
    "                    and not _is_num_cell(non_empty[0])\n"
    "                )\n"
    "                nxt_non_empty = 0\n"
    "                for j in range(i + 1, min(len(raw_rows), i + 4)):\n"
    "                    ne_j = sum(1 for v in raw_rows[j][1] if v)\n"
    "                    if ne_j > 0:\n"
    "                        nxt_non_empty = ne_j\n"
    "                        break\n"
    "                if is_banner and nxt_non_empty >= 4 and (prev_nums >= 3 or prev_has_tot):\n"
    "                    islands.append(cur)\n"
    "                    cur = []\n"
    "            cur.append((r_idx, vals))\n"
    "        if cur:\n"
    "            islands.append(cur)\n"
    "        for idx_i, isl in enumerate(islands, 1):\n"
    "            r_start, r_end = isl[0][0], isl[-1][0]\n"
    "            first_ne = [v for v in isl[0][1] if v]\n"
    "            title_parts = []\n"
    "            if 1 <= len(first_ne) <= 2 and 2 <= len(first_ne[0]) <= 64 and not _is_num_cell(first_ne[0]):\n"
    "                title_parts.extend(first_ne)\n"
    "            if len(isl) >= 2:\n"
    "                # Also collect side-by-side right-hand subtable title on the header row\n"
    "                row1 = isl[1][1]\n"
    "                for c_idx in range(len(row1)):\n"
    "                    cv = row1[c_idx]\n"
    "                    if cv and len(cv) >= 5 and cv.endswith(('表', '清单', '汇总', '参数')):\n"
    "                        prev_blank = (c_idx > 0 and row1[c_idx - 1] == '')\n"
    "                        if prev_blank and cv not in title_parts:\n"
    "                            title_parts.append(cv)\n"
    "            if not title_parts:\n"
    "                title_parts = first_ne[:3]\n"
    "            banner = ' / '.join(title_parts)[:96]\n"
    "            table_titles.append(sn + '::' + banner)\n"
    "            lines.append('=== [EXCEL_TABLE #' + str(idx_i) + ' | sheet=' + sn + ' | rows=' + str(r_start) + '-' + str(r_end) + ' | title=\"' + banner + '\"] ===')\n"
    "            max_c = max(len(v) for _ri, v in isl)\n"
    "            for _ri, vals in isl:\n"
    "                padded = vals + [''] * (max_c - len(vals))\n"
    "                lines.append(' | '.join(padded))\n"
    "    return sheets, '\\n'.join(lines), table_titles\n"
)


def _extract_xlsx_via_subprocess(path: pathlib.Path) -> tuple[list[str], str, list[str]]:
    py_exe = _pick_ooxml_python()
    code = (
        'import json, sys, openpyxl\n'
        + _XLSX_ISLAND_HELPER_SRC
        + 'wb = openpyxl.load_workbook(sys.argv[1], read_only=True, data_only=True)\n'
        'try:\n'
        '    sheets, text, table_titles = _format_xlsx_workbook_islands(wb)\n'
        'finally:\n'
        '    wb.close()\n'
        'print(json.dumps({"sheets": sheets, "text": text, "table_titles": table_titles}, ensure_ascii=False))\n'
    )
    res = subprocess.run([py_exe, '-c', code, str(path)], stdout=subprocess.PIPE, stderr=subprocess.PIPE, universal_newlines=True, timeout=120)
    if res.returncode != 0 or not res.stdout.strip():
        raise RuntimeError(f'xlsx subprocess failed: {(res.stderr or "")[:200]}')
    payload = json.loads(res.stdout.strip().splitlines()[-1])
    return list(payload.get('sheets') or []), str(payload.get('text') or ''), list(payload.get('table_titles') or [])


def extract_xlsx(path: pathlib.Path, out_txt: pathlib.Path, max_chars: int = 25000000) -> dict:
    """Use openpyxl with 2-pass Island Detection to split multi-table worksheets into titled table blocks."""
    try:
        try:
            import openpyxl  # noqa: PLC0415

            ns: dict = {}
            exec(_XLSX_ISLAND_HELPER_SRC, ns)  # noqa: S102
            wb = openpyxl.load_workbook(str(path), read_only=True, data_only=True)
            try:
                sheets, text, table_titles = ns['_format_xlsx_workbook_islands'](wb)
            finally:
                wb.close()
        except ImportError:
            sheets, text, table_titles = _extract_xlsx_via_subprocess(path)
        w = write_extracted_text(out_txt, text, max_chars=max_chars)
        return {
            'status': 'ok',
            'read_mode': 'openpyxl_islands',
            'sheets': sheets,
            'table_titles': table_titles,
            'chars': w['chars'],
            'truncated': w['truncated'],
            'needs_vlm': False,
            'extracted': w['extracted'],
            'extracted_parts': w['extracted_parts'],
            'parts_count': w['parts_count'],
        }
    except Exception as e:
        return {'status': 'error', 'error': str(e), 'chars': 0, 'needs_vlm': False}


def extract_legacy_office(path: pathlib.Path, out_txt: pathlib.Path, target_ext: str, cache_dir: pathlib.Path, auto_ocr: bool = True, max_chars: int = 25000000) -> dict:
    soffice = shutil.which('libreoffice') or shutil.which('soffice')
    if not soffice:
        return {'status': 'unsupported_ext_needs_convert', 'read_mode': 'unsupported', 'chars': 0, 'needs_vlm': False}
    try:
        with tempfile.TemporaryDirectory() as td:
            res = subprocess.run([soffice, '--headless', '--convert-to', target_ext.lstrip('.'), '--outdir', td, str(path)], capture_output=True, text=True, timeout=90)
            converted = list(pathlib.Path(td).glob(f'*{target_ext}'))
            if res.returncode != 0 or not converted:
                return {'status': 'error', 'error': (res.stderr or 'soffice convert failed')[:200], 'chars': 0, 'needs_vlm': False}
            if target_ext == '.docx':
                return extract_docx(converted[0], out_txt, cache_dir, auto_ocr=auto_ocr, max_chars=max_chars)
            return extract_xlsx(converted[0], out_txt, max_chars=max_chars)
    except Exception as e:
        return {'status': 'error', 'error': str(e), 'chars': 0, 'needs_vlm': False}


def classify_category(rel: str) -> str:
    p_obj = pathlib.Path(rel)
    name = p_obj.name
    parent_name = p_obj.parent.name
    near = f'{parent_name}/{name}' if parent_name else name
    low = name.lower()
    if '地质平面图' in name or (low.endswith(('.dwg', '.dxf')) and any(k in near for k in ('可研', '投标文件', '地质勘察'))):
        return 'feasibility_geology'
    if low.endswith(('.dwg', '.dxf')):
        return 'blueprints_tech'
    if any(k in name for k in ('技术联系单', '技联单', '设计通知单', '设计变更', '深化')):
        return 'blueprints_tech'
    if any(k in name for k in ('施工技术要求', '技术要求', '施工图', '开挖支护图', '开挖支护', '钢筋图', '监测图', '预埋件', '布置图', '结构图', '蓝图')):
        if any(k in name for k in ('总布置', '供风规划', '供水规划', '通风规划', '临时用电')):
            return 'layout_utilities'
        return 'blueprints_tech'
    if any(k in name for k in ('总布置', '供风', '供水', '通风', '临时用电', '临电', '实施性策划', '排水回用')):
        return 'layout_utilities'
    if any(k in name for k in ('地质', '水文', '气象', '可研', '勘察', '地勘', '环评')):
        return 'feasibility_geology'
    if any(k in name for k in ('人员构成', '班子成员', '部门职责', '应急物资', '医疗物资', '特种作业', '证书', '应急台账', '风险', '台账')):
        return 'risk_resources'
    if any(k in name for k in ('合同', '策划', '施组', '施工组织', '进度', '横道图')):
        return 'contract_planning'
    if any(k in name for k in ('规范', '标准', '强条', '危大')):
        return 'standards_clauses'
    return 'other'


def compute_authority_tier(rel: str, category: str) -> int:
    p_obj = pathlib.Path(rel)
    name = p_obj.name
    parent_name = p_obj.parent.name
    near = f'{parent_name}/{name}' if parent_name else name
    low = name.lower()
    if '地质平面图' in name or '投标' in near:
        return 4
    if (low.endswith(('.dwg', '.dxf')) or any(k in name for k in ('技联', '技术联系单', '设计通知单', '盖章版', '开挖支护图', '开挖支护', '施工图', '钢筋图', '结构图', '蓝图', '技术要求'))) and ('可研' not in near and category != 'layout_utilities' and '特性统计' not in name):
        return 1
    if category == 'blueprints_tech' and '特性统计' not in name and '汇总表' not in name:
        return 1
    if category in ('layout_utilities', 'risk_resources') or any(k in name for k in ('实施性策划', '临时用电', '总进度', '横道图', '强制性条文', '资源配置', '应急引排', '试验', '计算书', '起重性能表')):
        return 2
    if category == 'feasibility_geology' or '可研' in near or '合同' in name or '招标文件' in name:
        return 4
    return 3


def query_rag_libraries(rag_url: str) -> dict:
    base = rag_url.rstrip('/')
    headers = {}
    token = os.environ.get('RAG_V2_TOKEN', '').strip()
    if token:
        headers['Authorization'] = f'Bearer {token}'
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    try:
        with opener.open(urllib.request.Request(f'{base}/api/v1/libraries', headers=headers, method='GET'), timeout=8) as resp:
            data = json.loads(resp.read().decode('utf-8', errors='replace'))
        libs_raw = data.get('libraries') or {}
        all_libs = libs_raw.get('libraries') if isinstance(libs_raw, dict) else (libs_raw if isinstance(libs_raw, list) else [])
        controlled = list(data.get('controlled_libraries') or [])
        controlled_set = set(controlled)

        # Check project-private library docs already indexed on web knowledge base (non-blocking)
        project_docs: list[dict] = []
        try:
            with opener.open(urllib.request.Request(f'{base}/api/v1/documents?limit=200', headers=headers, method='GET'), timeout=5) as dresp:
                ddata = json.loads(dresp.read().decode('utf-8', errors='replace'))
            for d in (ddata.get('documents') or []):
                lib_n = str(d.get('library_name') or '')
                if lib_n in controlled_set:
                    continue
                if lib_n == '项目私有库' or '项目' in lib_n or '私有' in lib_n or 'proj_' in lib_n.lower():
                    doc_id = str(d.get('doc_id') or '')
                    entry: dict = {'doc_id': doc_id, 'library_name': lib_n, 'filename': str(d.get('filename') or '')}
                    if doc_id and len(project_docs) < 10:
                        try:
                            with opener.open(urllib.request.Request(f'{base}/api/v1/documents/{doc_id}/outline', headers=headers, method='GET'), timeout=4) as oresp:
                                odata = json.loads(oresp.read().decode('utf-8', errors='replace'))
                            top_secs = [
                                str(sc.get('title') or '').strip()
                                for sc in (odata.get('sections') or [])
                                if int(sc.get('level') or 1) <= 1 and str(sc.get('title') or '').strip()
                            ][:8]
                            entry['top_sections'] = top_secs
                        except Exception:
                            pass
                    project_docs.append(entry)
        except Exception:
            pass

        return {
            'ok': True,
            'rag_url': rag_url,
            'controlled_libraries': controlled,
            'all_libraries': [str(x) for x in all_libs],
            'project_library_docs': project_docs,
        }
    except Exception as exc:
        return {
            'ok': False,
            'rag_url': rag_url,
            'error': str(exc)[:160],
            'controlled_libraries': [],
            'all_libraries': [],
            'project_library_docs': [],
        }


def _norm_match_title(s: str) -> str:
    return re.sub(r'[\s\u3000#*_:：\-—()（）]+', '', (s or '')).lower()


def _index_extracted_parts(rec: dict) -> tuple[list[dict], list[str], list[str], list[dict], str]:
    """Scan all extracted volumes and merge authoritative PDF TOC waterfall into (level, part_file, start_line, end_line, page)."""
    part_paths = [pathlib.Path(p) for p in (rec.get('extracted_parts') or ([rec['extracted']] if rec.get('extracted') else [])) if p and pathlib.Path(p).is_file()]
    if not part_paths:
        return [], list(rec.get('table_titles') or rec.get('pdf_tables') or []), [], [], str(rec.get('toc_source') or '')

    sections: list[dict] = []
    tables: list[str] = list(rec.get('table_titles') or []) + [t for t in (rec.get('pdf_tables') or []) if t not in (rec.get('table_titles') or [])]
    drawing_titles: list[str] = []
    slopes: list[dict] = []
    ext = rec.get('ext', '')
    cur_page: int | None = None
    toc_entries = list(rec.get('toc_entries') or [])
    toc_source = str(rec.get('toc_source') or '')
    use_pdf_toc = (ext == '.pdf' and len(toc_entries) >= 2)

    page_marker_loc: dict[int, tuple[int, str, int]] = {}  # page -> (part_idx, part_name, line_no)
    part_lines_map: dict[str, list[str]] = {}
    part_order_idx: dict[str, int] = {}
    page_fallback_secs: list[dict] = []
    structured_pdf_secs_cnt = 0

    def _add_sec(title: str, part_name: str, ln: int, kind: str, level: int = 1, page: int | None = None) -> None:
        clean_t = re.sub(r'\s+', ' ', title).strip()
        if not clean_t:
            return
        sections.append({
            'level': max(1, min(4, int(level))),
            'title': clean_t[:120],
            'kind': kind,
            'part_file': part_name,
            'start_line': ln,
            'page': page,
        })

    for p_idx, pp in enumerate(part_paths):
        pname = pp.name
        part_order_idx[pname] = p_idx
        lines = pp.read_text(encoding='utf-8', errors='ignore').splitlines()
        part_lines_map[pname] = lines
        total_ln = len(lines)
        for ln_no, raw in enumerate(lines, 1):
            s = raw.strip()
            if not s:
                continue
            if ext == '.pdf':
                mp = re.match(r'^===\s*\[第\s*(\d+)/\d+\s*页\s*\|\s*([^\]]+)\]\s*===$', s)
                if mp:
                    cur_page = int(mp.group(1))
                    page_marker_loc[cur_page] = (p_idx, pname, ln_no)
                    if not use_pdf_toc and '原生文字层' not in mp.group(2):
                        page_fallback_secs.append({
                            'level': 1,
                            'title': f'第{cur_page}页 ({mp.group(2).strip()})'[:120],
                            'kind': 'pdf_page',
                            'part_file': pname,
                            'start_line': ln_no,
                            'page': cur_page,
                        })
                    continue
                mdt = re.match(r'^##\s*蓝图第\s*(\d+)\s*页[：:]\s*(.+)$', s)
                if mdt:
                    dt = mdt.group(2).strip()
                    if dt and dt != '未命名图纸' and dt not in drawing_titles:
                        drawing_titles.append(dt)
                    if not use_pdf_toc:
                        _add_sec(f'蓝图第{mdt.group(1)}页：{dt}', pname, ln_no, 'blueprint_title', 2, int(mdt.group(1)))
                        structured_pdf_secs_cnt += 1
                    continue
                if not use_pdf_toc:
                    cand_h = re.sub(r'^#{1,4}\s+', '', s).strip()
                    if (
                        len(cand_h) <= 52
                        and not TOC_DOT_RE.search(cand_h)
                        and not cand_h.endswith(('。', '；', '，', '、', ':', '：'))
                        and '￥' not in cand_h and '¥' not in cand_h
                        and not re.match(r'^20\d{2}\s*[年\-/.]', cand_h)
                    ):
                        h_lvl = 0
                        if STRICT_OCR_L1_CHAPTER_RE.match(cand_h) or STRICT_OCR_CN_ENUM_RE.match(cand_h):
                            h_lvl = 1
                        elif STRICT_OCR_L2_SECTION_RE.match(cand_h):
                            h_lvl = 2
                        else:
                            m_num = STRICT_OCR_NUM_SEC_RE.match(cand_h)
                            if m_num:
                                h_lvl = 2 if m_num.group(1).count('.') == 1 else 3
                        if h_lvl > 0:
                            _add_sec(cand_h, pname, ln_no, 'ocr_heading', h_lvl, cur_page)
                            structured_pdf_secs_cnt += 1
                            if not toc_source:
                                toc_source = 'ocr_structural_headings'
            elif ext in ('.docx', '.doc', '.docm'):
                mh = re.match(r'^(#{1,4})\s+(.+)$', s)
                if mh:
                    lvl = len(mh.group(1))
                    _add_sec(f'{mh.group(1)} {mh.group(2).strip()}', pname, ln_no, f'docx_h{lvl}', lvl, None)
                    if not toc_source:
                        toc_source = 'docx_heading_styles'
                elif re.match(r'^\[TABLE\s+\d+\]$', s):
                    next_ln = lines[ln_no].strip()[:80] if ln_no < total_ln else ''
                    t_lbl = f'{s} {next_ln}' if next_ln else s
                    if t_lbl not in tables:
                        tables.append(t_lbl)
                elif s.startswith('=== [Word内嵌图像识读'):
                    _add_sec(s.strip('= '), pname, ln_no, 'docx_img_ocr', 2, None)
            elif ext in ('.xlsx', '.xls'):
                if re.match(r'^\[SHEET\s+[^\]]+\]$', s):
                    _add_sec(s, pname, ln_no, 'excel_sheet', 1, None)
                    toc_source = 'excel_sheets'
            elif ext in ('.dwg', '.dxf'):
                if s.startswith('### 图框'):
                    _add_sec(s.lstrip('# ').strip(), pname, ln_no, 'cad_frame', 1, None)
                    toc_source = 'cad_frames'
                elif s.startswith('=== [炸散反导CAD渲染视觉识读'):
                    _add_sec(s.strip('= '), pname, ln_no, 'cad_render_ocr', 1, None)
                elif s.startswith('--- CAD表格 '):
                    t_lbl = s.strip('- ').strip()
                    if t_lbl not in tables:
                        tables.append(t_lbl)
            elif ext in EMBEDDED_IMG_EXTS and s.startswith('=== [独立图纸/照片识读'):
                _add_sec(s.strip('= '), pname, ln_no, 'image_ocr', 1, None)
                toc_source = 'standalone_image'

            if ('i=' in s or 'i =' in s or 'i＝' in s or '坡度' in s) and not TOC_DOT_RE.search(s):
                for msl in re.finditer(r'(?:i\s*[=＝]\s*|坡度[为：:\s]*)(\d{1,2}(?:\.\d+)?)\s*%', s):
                    slopes.append({
                        'file': rec.get('rel', ''),
                        'part_file': pname,
                        'line': ln_no,
                        'page': cur_page,
                        'grade_pct': msl.group(1),
                        'evidence': s[:100],
                    })

    if use_pdf_toc and page_marker_loc:
        sorted_pages = sorted(page_marker_loc.keys())
        cur_pidx = -1
        cur_min_ln = 1
        for te in toc_entries:
            tp = int(te.get('page') or 1)
            target_p = tp if tp in page_marker_loc else next((sp for sp in sorted_pages if sp >= tp), sorted_pages[-1])
            p_idx, pname, marker_ln = page_marker_loc[target_p]
            if p_idx > cur_pidx:
                cur_pidx = p_idx
                cur_min_ln = marker_ln
            elif p_idx == cur_pidx:
                cur_min_ln = max(cur_min_ln, marker_ln)
            scan_start = cur_min_ln if p_idx == cur_pidx else marker_ln
            hit_ln = scan_start
            norm_t = _norm_match_title(str(te.get('title') or ''))
            if len(norm_t) >= 2:
                lines_p = part_lines_map.get(pname) or []
                upper = min(len(lines_p), max(marker_ln, scan_start) + 120)
                for scan_ln in range(scan_start, upper + 1):
                    cand_s = _norm_match_title(lines_p[scan_ln - 1])
                    if norm_t[:16] and norm_t[:16] in cand_s:
                        hit_ln = scan_ln
                        break
            if p_idx == cur_pidx:
                cur_min_ln = max(cur_min_ln, hit_ln)
            sections.append({
                'level': max(1, min(4, int(te.get('level') or 1))),
                'title': str(te.get('title') or '')[:120],
                'kind': toc_source or 'pdf_toc',
                'part_file': pname,
                'start_line': hit_ln,
                'page': tp,
            })

    if ext == '.pdf' and not use_pdf_toc and structured_pdf_secs_cnt < 2 and page_fallback_secs:
        sections.extend(page_fallback_secs)

    # Compute exact end_line per extracted part
    for pp in part_paths:
        pname = pp.name
        total_ln = len(part_lines_map.get(pname) or [])
        part_secs = [sc for sc in sections if sc['part_file'] == pname]
        for idx_s, sc in enumerate(part_secs):
            if idx_s + 1 < len(part_secs):
                sc['end_line'] = max(sc['start_line'], part_secs[idx_s + 1]['start_line'] - 1)
            else:
                sc['end_line'] = total_ln

    return sections, tables, drawing_titles, slopes, toc_source


def _fold_sections_for_nav(non_img_secs: list[dict]) -> tuple[list[dict], bool]:
    """
    PageIndex L1-L2 folding: if a file has <= 24 sections show all;
    otherwise keep L1-L2 chapter nodes aggregated with their child count, line span, and page span.
    """
    if len(non_img_secs) <= MAX_NAV_FULL_SECTIONS:
        return non_img_secs, False

    has_shallow = any(int(sc.get('level') or 1) <= 2 for sc in non_img_secs)
    if not has_shallow:
        return non_img_secs[:MAX_NAV_FULL_SECTIONS], True

    l12_indices = [i for i, sc in enumerate(non_img_secs) if int(sc.get('level') or 1) <= 2]
    # If even L1+L2 exceeds 48 entries, fold strictly to L1!
    if len(l12_indices) > 48:
        l1_only = [i for i, sc in enumerate(non_img_secs) if int(sc.get('level') or 1) == 1]
        if len(l1_only) >= 2:
            l12_indices = l1_only

    folded: list[dict] = []
    for k, i in enumerate(l12_indices):
        nxt_i = l12_indices[k + 1] if k + 1 < len(l12_indices) else len(non_img_secs)
        base = dict(non_img_secs[i])
        group = non_img_secs[i:nxt_i]
        child_cnt = len(group) - 1
        same_part = [g for g in group if g['part_file'] == base['part_file']]
        if same_part:
            base['end_line'] = max(int(g.get('end_line') or g['start_line']) for g in same_part)
        pages = [int(g['page']) for g in group if g.get('page') is not None]
        if pages:
            base['page_start'] = min(pages)
            base['page_end'] = max(pages)
        base['child_count'] = child_cnt
        base['spans_multiple_parts'] = len({g['part_file'] for g in group}) > 1
        folded.append(base)
    if len(folded) > MAX_NAV_FULL_SECTIONS:
        tail_items = folded[MAX_NAV_FULL_SECTIONS:]
        folded = folded[:MAX_NAV_FULL_SECTIONS]
        last_it = tail_items[-1]
        folded.append({
            'level': 1,
            'title': f'…（其余 {len(tail_items)} 个同级章节已折叠，用 --expand-doc 查看完整目录）',
            'part_file': last_it['part_file'],
            'start_line': tail_items[0]['start_line'],
            'end_line': last_it['end_line'],
            'page_start': tail_items[0].get('page_start', tail_items[0].get('page')),
            'page_end': last_it.get('page_end', last_it.get('page')),
        })
    return folded, True


_STD_PREFIX_RE = re.compile(r'^(?:GB|DL|SL|NB|JGJ|JT|JTG|CJ|CECS|YB|SY|SH|HG|TB|Q/)(?:T|/T|-T)?(?=[-\s/0-9])', re.I)
_TITLEBLOCK_DNO_RE = re.compile(r'图\s*号\s*(?:<br>|[:：|\s])+\s*([A-Z]{2,8}[0-9A-Z/_-]{4,40}(?:\([A-Z0-9]+\))?)')
_SLASH_DNO_RE = re.compile(r'\b([A-Z]{2,6}\d{4}/[A-Z0-9]+(?:-[A-Z0-9]+){2,6})\b')
_HYPHEN_DNO_RE = re.compile(r'\b([A-Z]{2,6}-[A-Z0-9]{2,12}(?:-[A-Z0-9()~～]{1,12}){2,6})\b')
_REF_DOC_CODE_RE = re.compile(r'《([^》\n]{2,48})》\s*[（(]\s*([A-Z]{2,8}-[A-Z0-9]+-[A-Z0-9~～()-]{2,30})\s*[）)]')
_DIM_M_TOKEN_RE = re.compile(r'(?<![0-9.])(\d{1,3}(?:\.\d{1,2})?)\s*m(?![m²³23a-zA-Z/])')


def _extract_page_drawing_nos(page_text: str, allow_body_hyphen: bool = False) -> list[str]:
    out_nos: list[str] = []
    seen_n: set[str] = set()
    for pat in (_TITLEBLOCK_DNO_RE, _SLASH_DNO_RE):
        for m in pat.finditer(page_text or ''):
            cand = m.group(1).strip().rstrip('.,;；。')
            if len(cand) < 8 or _STD_PREFIX_RE.match(cand) or re.match(r'^20\d{2}[-/]\d{1,2}', cand):
                continue
            if cand not in seen_n:
                seen_n.add(cand)
                out_nos.append(cand)
    if not out_nos and allow_body_hyphen:
        for m in _HYPHEN_DNO_RE.finditer(page_text or ''):
            cand = m.group(1).strip().rstrip('.,;；。')
            if len(cand) < 10 or _STD_PREFIX_RE.match(cand) or re.match(r'^20\d{2}[-/]\d{1,2}', cand):
                continue
            if cand not in seen_n:
                seen_n.add(cand)
                out_nos.append(cand)
            if len(out_nos) >= 3:
                break
    return out_nos


def _pdf_page_map_from_record(rec: dict) -> dict[int, tuple[str, str]]:
    """Return {page_no: (drawing_no, raw_page_text)} for extracted PDF parts."""
    parts = [pathlib.Path(p) for p in (rec.get('extracted_parts') or ([rec.get('extracted')] if rec.get('extracted') else [])) if p and pathlib.Path(p).is_file()]
    pmap: dict[int, tuple[str, str]] = {}
    for pp in parts:
        txt = pp.read_text(encoding='utf-8', errors='ignore')
        for m in re.finditer(r'=== \[第 (\d+)/\d+ 页[^\n]*===\n(.*?)(?=\n=== \[第 |\Z)', txt, re.S):
            pno = int(m.group(1))
            body = m.group(2)
            dnos = _extract_page_drawing_nos(body, allow_body_hyphen=False)
            pmap[pno] = (dnos[0] if dnos else '', body)
    return pmap


def _version_priority_score(rel: str, has_non_old_cad: bool) -> int:
    name = pathlib.Path(rel).name
    score = 0
    if re.search(r'(?:新|终版?|审定|修改|-修|\(B\)|\(C\)|V[2-9])', name, re.I):
        score += 2
    if re.search(r'(?:旧|原版?|初稿|送审|\(A\))', name, re.I):
        score -= 2
    if has_non_old_cad:
        score += 1
    return score


def _detect_version_conflicts(
    records: list[dict],
    catalog_entries: list[dict],
    figure_assets: list[dict],
) -> tuple[list[dict], set[str], set[str]]:
    """Detect cross-file drawing_no revision families, filter legacy figure pages, and collect ingested code prefixes."""
    pdf_recs = [r for r in records if r.get('ext') == '.pdf']
    pdf_pages: dict[str, dict[int, tuple[str, str]]] = {}
    all_ingested_codes: set[str] = set()
    ingested_prefixes: set[str] = set()

    for r in records:
        stem_u = re.sub(r'[\s_()（）]+', '', pathlib.Path(str(r.get('rel') or '')).stem.upper())
        for mc in re.findall(r'[A-Z]{2,8}-[A-Z0-9]+-[A-Z0-9-]+', stem_u):
            all_ingested_codes.add(mc)
            parts_c = mc.split('-')
            if len(parts_c) >= 3:
                ingested_prefixes.add('-'.join(parts_c[:3]))
        if r.get('ext') == '.pdf':
            pm = _pdf_page_map_from_record(r)
            pdf_pages[str(r.get('rel') or '')] = pm
            for dno, _body in pm.values():
                if dno:
                    du = dno.upper()
                    all_ingested_codes.add(du)
                    du_base = re.sub(r'\([A-Z0-9]+\)$', '', du)
                    all_ingested_codes.add(du_base)
                    pc = du_base.split('-')
                    if len(pc) >= 3:
                        ingested_prefixes.add('-'.join(pc[:3]))

    # Compare distinct PDF files sharing >=2 exact drawing_no values within the same category
    cat_by_rel = {str(r.get('rel') or ''): str(r.get('category') or '') for r in pdf_recs}
    paired_by_rel = {str(r.get('rel') or ''): str(r.get('paired_cad') or '') for r in pdf_recs}
    dnos_by_rel = {
        rel: {dno for dno, _b in pm.values() if dno}
        for rel, pm in pdf_pages.items()
    }
    rels = sorted(pdf_pages.keys())
    conflicts: list[dict] = []
    cat_entry_by_rel = {str(e.get('rel') or ''): e for e in catalog_entries}
    fig_by_rel = {str(fa.get('rel') or ''): fa for fa in figure_assets if fa.get('asset_type') == 'blueprint_pdf'}

    for i in range(len(rels)):
        for j in range(i + 1, len(rels)):
            r1, r2 = rels[i], rels[j]
            if cat_by_rel.get(r1) != cat_by_rel.get(r2):
                continue
            shared = sorted(dnos_by_rel.get(r1, set()) & dnos_by_rel.get(r2, set()))
            if len(shared) < 2:
                continue
            c1 = bool(paired_by_rel.get(r1)) and not re.search(r'旧', paired_by_rel.get(r1, ''))
            c2 = bool(paired_by_rel.get(r2)) and not re.search(r'旧', paired_by_rel.get(r2, ''))
            s1 = _version_priority_score(r1, c1)
            s2 = _version_priority_score(r2, c2)
            if s1 == s2:
                # Tie-break: higher page count or later lexicographic name treated as newer
                new_rel, old_rel = (r1, r2) if (len(pdf_pages[r1]), r1) >= (len(pdf_pages[r2]), r2) else (r2, r1)
            else:
                new_rel, old_rel = (r1, r2) if s1 > s2 else (r2, r1)

            pm_new = pdf_pages[new_rel]
            pm_old = pdf_pages[old_rel]
            new_by_dno = {dno: (pno, body) for pno, (dno, body) in pm_new.items() if dno}

            superseded_pages: list[int] = []
            unique_active_pages: list[int] = []
            page_diffs: list[dict] = []

            for pno_old in sorted(pm_old.keys()):
                dno_old, body_old = pm_old[pno_old]
                if dno_old and dno_old in new_by_dno:
                    superseded_pages.append(pno_old)
                    pno_new, body_new = new_by_dno[dno_old]
                    old_dims = sorted(set(_DIM_M_TOKEN_RE.findall(body_old)), key=lambda x: float(x))
                    new_dims = sorted(set(_DIM_M_TOKEN_RE.findall(body_new)), key=lambda x: float(x))
                    only_old = [x for x in old_dims if x not in new_dims][:12]
                    only_new = [x for x in new_dims if x not in old_dims][:12]
                    if only_old or only_new:
                        page_diffs.append({
                            'drawing_no': dno_old,
                            'old_page': pno_old,
                            'new_page': pno_new,
                            'only_in_old_m': only_old,
                            'only_in_new_m': only_new,
                        })
                else:
                    # Drop unnumbered page inside old PDF only if adjacent pages both match shifted new pages
                    if not dno_old and (pno_old - 1) in superseded_pages:
                        next_dno = pm_old.get(pno_old + 1, ('', ''))[0]
                        if next_dno and next_dno in new_by_dno:
                            superseded_pages.append(pno_old)
                            continue
                    unique_active_pages.append(pno_old)

            conflict_rec = {
                'canonical_new': new_rel,
                'legacy_old': old_rel,
                'shared_drawing_nos_count': len(shared),
                'superseded_pages': sorted(superseded_pages),
                'unique_active_pages': sorted(unique_active_pages),
                'page_dimension_diffs': page_diffs,
            }
            conflicts.append(conflict_rec)

            ce_old = cat_entry_by_rel.get(old_rel)
            if ce_old is not None:
                if not unique_active_pages:
                    ce_old['superseded_by'] = new_rel
                else:
                    ce_old['partial_superseded_by'] = {
                        'file': new_rel,
                        'keep_pages': sorted(unique_active_pages),
                        'superseded_pages': sorted(superseded_pages),
                    }
            fa_old = fig_by_rel.get(old_rel)
            if fa_old is not None and isinstance(fa_old.get('page_titles'), dict):
                keep_set = {str(p) for p in unique_active_pages}
                fa_old['superseded_by'] = new_rel
                fa_old['superseded_pages'] = sorted(superseded_pages)
                fa_old['page_titles'] = {
                    k: v for k, v in fa_old['page_titles'].items() if k in keep_set
                }
            if ce_old is not None and isinstance(ce_old.get('page_titles'), dict):
                keep_set = {str(p) for p in unique_active_pages}
                ce_old['page_titles'] = {
                    k: v for k, v in ce_old['page_titles'].items() if k in keep_set
                }

    return conflicts, all_ingested_codes, ingested_prefixes


def _detect_unprovided_referenced_docs(
    records: list[dict],
    all_ingested_codes: set[str],
    ingested_prefixes: set[str],
) -> list[dict]:
    """Identify project drawing/document codes cited inside ingested texts whose originals are missing from the folder."""
    refs: dict[str, dict] = {}
    for r in records:
        rel_s = str(r.get('rel') or '')
        parts = [pathlib.Path(p) for p in (r.get('extracted_parts') or ([r.get('extracted')] if r.get('extracted') else [])) if p and pathlib.Path(p).is_file()]
        for pp in parts:
            txt = pp.read_text(encoding='utf-8', errors='ignore')
            for m in _REF_DOC_CODE_RE.finditer(txt):
                title = m.group(1).strip()
                code = m.group(2).strip().rstrip('.,;；。')
                if _STD_PREFIX_RE.match(code):
                    continue
                cu = code.upper()
                cu_base = re.sub(r'\([A-Z0-9]+\)$', '', cu).split('~')[0].split('～')[0]
                pc = cu_base.split('-')
                pref3 = '-'.join(pc[:3]) if len(pc) >= 3 else cu_base
                # Check if code or its exact normalized prefix exists among ingested files/drawings
                matched = (
                    cu in all_ingested_codes
                    or cu_base in all_ingested_codes
                    or pref3 in ingested_prefixes
                    or any(ic.startswith(cu_base) or cu_base.startswith(ic) for ic in all_ingested_codes if len(ic) >= 8)
                )
                if matched:
                    continue
                entry = refs.setdefault(code, {'code': code, 'title': title, 'mentioned_in_files': []})
                if rel_s not in entry['mentioned_in_files']:
                    entry['mentioned_in_files'].append(rel_s)
    return sorted(refs.values(), key=lambda x: x['code'])


def build_navigation_artifacts(
    out: pathlib.Path,
    src: pathlib.Path,
    records: list[dict],
    cad_drawings: list[dict],
    unpacked_archives: list[dict],
    rag_url: str,
) -> tuple[pathlib.Path, pathlib.Path, pathlib.Path, pathlib.Path]:
    rag_info = query_rag_libraries(rag_url)
    catalog_entries: list[dict] = []
    all_cad_subparts: list[str] = []
    all_pdf_titles: list[str] = []
    all_slopes: list[dict] = []
    figure_assets: list[dict] = []
    seen_sp: set[str] = set()

    for d in cad_drawings:
        figure_assets.append({
            'asset_type': 'cad_drawing',
            'rel': d.get('rel'),
            'path': d.get('path'),
            'authority_tier': d.get('authority_tier'),
            'frames': d.get('frames') or [],
            'is_stroked_sparse_cad': bool(d.get('is_stroked_sparse_cad')),
        })
        for fr in (d.get('frames') or []):
            ft = str(fr.get('title') or '').strip()
            if ft and ft not in seen_sp:
                seen_sp.add(ft)
                all_cad_subparts.append(ft)
        for tt in (d.get('table_titles') or []):
            ts = str(tt).strip()
            if ts and ts not in seen_sp:
                seen_sp.add(ts)
                all_cad_subparts.append(ts)

    for rec in records:
        sections, tables, pdf_titles, slopes, toc_source = _index_extracted_parts(rec)
        for pt in pdf_titles:
            if pt not in all_pdf_titles:
                all_pdf_titles.append(pt)
        all_slopes.extend(slopes)

        page_titles: dict[str, str] = {}
        if rec.get('ext') == '.pdf':
            _pt_noise = ('图例', '说明', '注', '未命名图纸', '目录', '封面')
            _pt_scores: dict[str, tuple[int, str]] = {}
            for sc in sections:
                pg_val = sc.get('page') if sc.get('page') is not None else sc.get('page_start')
                if pg_val is None:
                    continue
                pk = str(int(pg_val))
                st = re.sub(r'\s+', ' ', str(sc.get('title') or '')).strip()
                if not st or st in _pt_noise or st.startswith('第') and '页 (' in st:
                    continue
                m_bp = re.match(r'^蓝图第\s*\d+\s*页[：:]\s*(.+)$', st)
                if m_bp:
                    cand = m_bp.group(1).strip()[:80]
                    if cand and cand not in _pt_noise:
                        _pt_scores[pk] = (0, cand)
                    continue
                lvl = int(sc.get('level') or 3)
                # Prefer lower heading level and titles containing "图" / "横道" / "断面" / "示意"
                is_dwg_like = 0 if any(kw in st for kw in ('图', '断面', '布置', '示意', '横道', '样架', '台车', '排架')) else 1
                rank = 1 + lvl * 2 + is_dwg_like
                prev = _pt_scores.get(pk)
                if prev is None or rank < prev[0]:
                    _pt_scores[pk] = (rank, st[:80])
            page_titles = {k: v[1] for k, v in sorted(_pt_scores.items(), key=lambda kv: int(kv[0]))}

        if rec.get('ext') == '.pdf':
            p_dims = rec.get('page_dims_pt') or {}
            has_large = any(max(float(wh[0]), float(wh[1])) >= DEFAULT_LARGE_DRAWING_PT for wh in p_dims.values()) if isinstance(p_dims, dict) else False
            rel_s = str(rec.get('rel') or '')
            if has_large or pdf_titles or any(k in rel_s for k in ('布置图', '开挖支护图', '监测', '横道图', '施工图', '总进度')):
                figure_assets.append({
                    'asset_type': 'blueprint_pdf',
                    'rel': rel_s,
                    'path': rec.get('path'),
                    'authority_tier': rec.get('authority_tier'),
                    'pages': rec.get('pages'),
                    'drawing_titles': pdf_titles,
                    'page_titles': page_titles,
                    'paired_cad': rec.get('paired_cad') or '',
                    'paired_is_sparse': bool(rec.get('paired_is_sparse')),
                })
        elif rec.get('ext') in EMBEDDED_IMG_EXTS:
            figure_assets.append({
                'asset_type': 'standalone_image',
                'rel': rec.get('rel'),
                'path': rec.get('path'),
                'authority_tier': rec.get('authority_tier'),
                'orientation_rotated': rec.get('orientation_rotated', 0),
            })

        catalog_entries.append({
            'rel': rec.get('rel'),
            'path': rec.get('path'),
            'category': rec.get('category'),
            'authority_tier': rec.get('authority_tier'),
            'ext': rec.get('ext'),
            'status': rec.get('status'),
            'read_mode': rec.get('read_mode'),
            'pages': rec.get('pages'),
            'native_pages': rec.get('native_pages'),
            'ocr_pages': rec.get('ocr_pages'),
            'embedded_images_total': rec.get('embedded_images_total'),
            'embedded_images_ocr_ok': rec.get('embedded_images_ocr_ok'),
            'embedded_images_rotated': rec.get('embedded_images_rotated'),
            'orientation_rotated': rec.get('orientation_rotated'),
            'is_stroked_sparse_cad': rec.get('is_stroked_sparse_cad'),
            'paired_cad': rec.get('paired_cad'),
            'paired_is_sparse': rec.get('paired_is_sparse'),
            'stroked_render_ocr': rec.get('stroked_render_ocr'),
            'chars': rec.get('chars', 0),
            'extracted_parts': [pathlib.Path(p).name for p in (rec.get('extracted_parts') or [])],
            'axis_horizontal_totals_mm': rec.get('axis_horizontal_totals_mm'),
            'axis_vertical_totals_mm': rec.get('axis_vertical_totals_mm'),
            'orientation_verified': rec.get('orientation_verified'),
            'running_hf_removed': rec.get('running_hf_removed'),
            'toc_source': toc_source,
            'tables_count': len(tables),
            'tables': tables,
            'sections_count': len(sections),
            'sections': sections,
            'drawing_titles': pdf_titles,
            'page_titles': page_titles,
        })

    uniq_slopes: list[dict] = []
    seen_sl: set[tuple[str, str]] = set()
    for sl in all_slopes:
        k = (sl['file'], sl['grade_pct'])
        if k not in seen_sl:
            seen_sl.add(k)
            uniq_slopes.append(sl)

    version_conflicts, all_ingested_codes, ingested_prefixes = _detect_version_conflicts(
        records, catalog_entries, figure_assets,
    )
    unprovided_refs = _detect_unprovided_referenced_docs(
        records, all_ingested_codes, ingested_prefixes,
    )
    vc_path = out / 'version_conflicts.json'
    vc_path.write_text(json.dumps({
        'note': '按图签图号主键跨文件识别新旧版本覆盖关系；同图号页以新版为主源，旧文件独有页（如总平面图）自动保留。',
        'version_conflicts': version_conflicts,
        'unprovided_referenced_docs': unprovided_refs,
    }, ensure_ascii=False, indent=2), encoding='utf-8')

    cat_path = out / 'materials_catalog.json'
    cat_path.write_text(json.dumps({
        'source': str(src),
        'total_files': len(catalog_entries),
        'unpacked_archives': unpacked_archives,
        'rag_libraries': rag_info,
        'version_conflicts': version_conflicts,
        'unprovided_referenced_docs': unprovided_refs,
        'files': catalog_entries,
    }, ensure_ascii=False, indent=2), encoding='utf-8')

    # Emit compact <350 KB materials_toc_slim.json safe for QuickJS io.read (1 MiB hard cap)
    def _build_slim_payload(sec_cap_123: int, sec_cap_4: int) -> str:
        slim_files = []
        for e in catalog_entries:
            tier_i = int(e.get('authority_tier') or 3)
            raw_secs = [s for s in (e.get('sections') or []) if s.get('kind') != 'docx_img_ocr']
            if tier_i == 4:
                picked = [s for s in raw_secs if int(s.get('level') or 1) == 1][:sec_cap_4]
            elif len(raw_secs) > sec_cap_123:
                l12 = [s for s in raw_secs if int(s.get('level') or 1) <= 2]
                picked = (l12 if len(l12) >= 2 else raw_secs)[:sec_cap_123]
            else:
                picked = raw_secs
            slim_secs = [
                {
                    'level': s.get('level'),
                    'title': str(s.get('title') or '')[:80],
                    'part_file': s.get('part_file'),
                    'start_line': s.get('start_line'),
                    'end_line': s.get('end_line'),
                    'page': s.get('page'),
                }
                for s in picked
            ]
            item_slim = {
                'rel': e.get('rel'),
                'category': e.get('category'),
                'authority_tier': e.get('authority_tier'),
                'ext': e.get('ext'),
                'pages': e.get('pages'),
                'chars': e.get('chars'),
                'extracted_parts': e.get('extracted_parts') or [],
                'toc_source': e.get('toc_source') or '',
                'drawing_titles': (e.get('drawing_titles') or [])[:25],
                'page_titles': e.get('page_titles') or {},
                'tables_preview': [str(t)[:80] for t in (e.get('tables') or [])[:16]],
                'sections_total': e.get('sections_count', len(raw_secs)),
                'sections': slim_secs,
            }
            if e.get('superseded_by'):
                item_slim['superseded_by'] = e['superseded_by']
            if e.get('partial_superseded_by'):
                item_slim['partial_superseded_by'] = e['partial_superseded_by']
            slim_files.append(item_slim)
        return json.dumps({
            'note': '轻量化目录索引（适配 QuickJS 1 MiB io.read 上限）；长文档全量节表见 materials_catalog.json 或调 search_ingested.py --expand-doc。',
            'source': str(src),
            'total_files': len(slim_files),
            'rag_controlled_libraries': rag_info.get('controlled_libraries') or [],
            'version_conflicts': version_conflicts,
            'unprovided_referenced_docs': unprovided_refs,
            'files': slim_files,
        }, ensure_ascii=False, separators=(',', ':'))

    slim_json = _build_slim_payload(45, 20)
    if len(slim_json.encode('utf-8')) > 350000:
        slim_json = _build_slim_payload(20, 10)
    if len(slim_json.encode('utf-8')) > 350000:
        slim_json = _build_slim_payload(10, 6)
    (out / 'materials_toc_slim.json').write_text(slim_json + '\n', encoding='utf-8')

    fig_path = out / 'figure_assets.json'
    fig_path.write_text(json.dumps({
        'note': '仅登记上游真实工程图纸与进度图资产；第10章按本清单引用真实附图，第1章仅裁取真实布置图，第4章工序框图在工法确认后生成，Stage 0 不臆造假断面图。',
        'total_assets': len(figure_assets),
        'assets': figure_assets,
    }, ensure_ascii=False, indent=2), encoding='utf-8')

    # 把第四章小节卡与角色表落到 ingest/，供只能读工作区的子专席使用（子专席不得读技能包目录）
    _pkg_refs = pathlib.Path(__file__).resolve().parent.parent / 'references'
    for _fn in ('ch4-section-cards.md', 'ch4_section_roles.json', 'ch4-content-points.md'):
        if (_pkg_refs / _fn).is_file():
            shutil.copyfile(_pkg_refs / _fn, out / _fn)
    if (_pkg_refs / 'ch4-templates').is_dir():
        _dst_tpl = out / 'ch4-templates'
        if _dst_tpl.exists():
            shutil.rmtree(_dst_tpl)
        shutil.copytree(_pkg_refs / 'ch4-templates', _dst_tpl)

    mc_path = out / 'must_cover_checklist.json'
    mc_path.write_text(json.dumps({
        'dynamic_cad_subparts': all_cad_subparts,
        'pdf_blueprint_titles': all_pdf_titles,
        'slope_grade_bindings': uniq_slopes,
    }, ensure_ascii=False, indent=2), encoding='utf-8')

    search_py = pathlib.Path(__file__).resolve().parent / 'search_ingested.py'

    # Group core "How-to" construction & primary-source attachments at the very top of nav index
    grp_a: list[dict] = []  # 专项施工方法附图与进度横道图
    grp_b: list[dict] = []  # 设计院《施工技术要求》与技术联系单/设计通知单
    grp_c: list[dict] = []  # 专项受力/吊装计算书与工艺参数表
    grp_d: list[dict] = []  # 现场前期工艺试验总结报告与企业模板指南
    for e in catalog_entries:
        rel_s = str(e.get('rel') or '')
        name_s = pathlib.Path(rel_s).name
        ext_s = str(e.get('ext') or '').lower()
        tier_i = int(e.get('authority_tier') or 3)
        if tier_i == 4 and ext_s in ('.dwg', '.dxf'):
            continue
        if any(k in name_s for k in ('计算书', '参数', '工程量', '材料计划', '性能表')):
            grp_c.append(e)
        elif any(k in name_s for k in ('技术要求', '技术联系单', '技联', '设计通知单', '设计变更')):
            grp_b.append(e)
        elif any(k in name_s for k in ('试验', '总结报告', '模版', '模板', '编制指南')):
            grp_d.append(e)
        elif (
            (('/附件/' in rel_s or '\\附件\\' in rel_s or '施工附图' in rel_s) and ext_s in ('.pdf', '.dwg', '.dxf'))
            or any(k in name_s for k in ('施工图', '横道图', '进度计划', '总进度', '分层', '样架', '台车', '排架'))
        ):
            grp_a.append(e)

    def _fmt_must_read(items: list[dict]) -> list[str]:
        out_l: list[str] = []
        for it in items:
            parts_i = '、'.join(f'`{pn}`' for pn in (it.get('extracted_parts') or [])) or '（配对 CAD 矢量图覆盖）'
            pg_i = f", pages=`{it['pages']}`" if it.get('pages') else ''
            out_l.append(f"- `{it.get('rel')}` (`chars={it.get('chars', 0)}`{pg_i}) → {parts_i}")
        return out_l or ['- （本资料夹未检出此类文件）']

    md: list[str] = [
        '# 项目资料全景导航树（Stage 0 · PageIndex 两级轻量版）',
        '',
        f'- **资料源**：`{src}`（共 `{len(catalog_entries)}` 份文件；真实附图资产 `{len(figure_assets)}` 项见 `figure_assets.json`）',
        '- **三步精读法**：① 先读本树第零节必读清单与分级目录；② QuickJS 沙箱请直接 `io.read` 轻量化 `ingest/materials_toc_slim.json`（永不超 1 MiB，勿直接全量读大体积 `materials_catalog.json`），或终端按需下钻 3～4 级子目录：',
        f'  `python3 {search_py} --ingest-dir "{out}" --expand-doc "<文件名片段>"`',
        '  ③ 按精确行号直接读取 `ingest/extracted/<part_file>` 原文完整章节与 Markdown 表格，并同步动态检索 `rag-go` 受控规范库。',
        '- **附图原则**：以 `figure_assets.json` 登记的真实原图（按 `page_titles` 精准选页裁切，禁盲裁封面）及第 4 章定稿后的工序框图为准，Stage 0 不臆造参数化断面图。',
        '',
        '## 零、施工工法与专项附件必读清单（定第4章“怎么干”的第一手依据，严禁跳过！）',
        '',
        '### A. 本方案专项施工方法附图与进度横道图',
        '> 设计院蓝图只规定成洞/结构尺寸与支护参数（干成啥样），本方案分层划分、斜坡道留拆、竖井开挖出渣工法、斜岩台样架及期中穿插工序（怎么干）必须优先精读本组施工附图与横道图，严禁漏读后拿通用原理卡脑补现场未采用的设备（如反井钻）！',
        *_fmt_must_read(grp_a),
        '',
        '### B. 设计院《施工技术要求》与《技术联系单 / 设计通知单》',
        '> 其中规定的系统支护与不良地质随机加强支护（如随机预应力锚杆、预应力锚索、混凝土塞等）均须在第4章写出完整工艺与参数表。',
        *_fmt_must_read(grp_b),
        '',
        '### C. 专项受力/吊装计算书与工艺参数表',
        *_fmt_must_read(grp_c),
        '',
        '### D. 现场前期工艺试验总结报告与企业模板指南',
        '> 每一份试验总结报告（如喷射混凝土、锚杆注浆、接地放热焊接等）均须逐份精读并在第4章对应专业小节（如支护、防雷接地）落地实测参数！',
        *_fmt_must_read(grp_d),
        '',
        '### E. 图号版本覆盖与未提供原图边界提醒（详见 `version_conflicts.json`）',
        *(
            [
                f"- **版本覆盖**：`{vc['legacy_old']}` 中 {len(vc['superseded_pages'])} 页同图号已被 `{vc['canonical_new']}` 覆盖（差异图页 {len(vc['page_dimension_diffs'])} 张，请核对旧参数表/计算书是否与终版一致）；旧文件独有保留页：`{vc['unique_active_pages']}`"
                for vc in version_conflicts
            ] or ['- （未检出跨文件同图号新旧版本覆盖）']
        ),
        *(
            [
                f"- **未提供原图（严禁伪装已读脑补细部）**：`{ur['code']}`《{ur['title']}》（仅见于 `{', '.join(ur['mentioned_in_files'][:2])}`）"
                for ur in unprovided_refs[:20]
            ] or ['- （未检出引而未附的项目图号）']
        ),
        '',
        '## 一、`rag-go` 在线知识库与项目私有库可用清单',
    ]
    if rag_info.get('ok'):
        md.append(f'- **受控必查库 (`controlled_libraries`)**：`{", ".join(rag_info.get("controlled_libraries") or [])}`')
        for lib in (rag_info.get('all_libraries') or []):
            hint = LIB_USAGE_HINTS.get(lib, '工程专项/项目规范原件库')
            md.append(f'- `{lib}`：{hint}')
        proj_docs = rag_info.get('project_library_docs') or []
        if proj_docs:
            md.append(f'- **项目私有库已入库文档（{len(proj_docs)} 份）**：')
            for pd in proj_docs:
                ts = ('｜顶级章：' + '、'.join(pd['top_sections'])) if pd.get('top_sections') else ''
                md.append(f'  - `{pd["library_name"]}` / `{pd["filename"]}` (`{pd["doc_id"]}`){ts}')
    else:
        md.append(f'- ⚠️ 暂未连通 `rag-go` ({rag_info.get("rag_url")})：{rag_info.get("error")}')

    if unpacked_archives:
        md.append('\n### 已自动解包压缩资料')
        for ua in unpacked_archives:
            md.append(f"- `{ua['archive']}` → `{ua['status']}`（{ua['extracted_files']} 个文件）")

    md.append('\n## 二、本地项目资料分级目录树（L1～L2 骨干视图）')
    tier_desc = {
        1: 'Tier-1（终版蓝图CAD / 盖章蓝图 / 技术联系单 / 施工技术要求）',
        2: 'Tier-2（总布置 / 临电 / 实施性策划 / 进度 / 证照计算书 / 工艺试验）',
        3: 'Tier-3（管理台账 / 特性汇总表 / 企业编制指南）',
        4: 'Tier-4（可研地质水文气象 / EPC合同）',
    }
    for t_lvl in (1, 2, 3, 4):
        t_items = [e for e in catalog_entries if e.get('authority_tier') == t_lvl]
        if not t_items:
            continue
        md.append(f'\n### {tier_desc[t_lvl]}')
        for e in t_items:
            parts_s = '、'.join(f'`{pn}`' for pn in e['extracted_parts']) if e['extracted_parts'] else '（由配对 CAD 矢量图覆盖）'
            stat_bits = [f"mode=`{e['read_mode']}`", f"chars=`{e['chars']}`"]
            if e.get('pages'):
                stat_bits.append(f"pages=`{e['pages']}`(native={e.get('native_pages', 0)},ocr={e.get('ocr_pages', 0)})")
            if e.get('toc_source'):
                stat_bits.append(f"toc=`{e['toc_source']}`")
            if e.get('embedded_images_total'):
                rot_s = f",rot={e.get('embedded_images_rotated', 0)}" if e.get('embedded_images_rotated') else ''
                stat_bits.append(f"内嵌图OCR=`{e.get('embedded_images_ocr_ok', 0)}/{e['embedded_images_total']}{rot_s}`")
            if e.get('orientation_rotated'):
                stat_bits.append(f"转正=`{e['orientation_rotated']}°`")
            if e.get('is_stroked_sparse_cad'):
                stat_bits.append('炸散空壳CAD=true')
            if e.get('paired_is_sparse'):
                stat_bits.append('回补残缺CAD=true')
            if e.get('orientation_verified') is not None:
                stat_bits.append(f"orientation_verified=`{e['orientation_verified']}`")
            if e.get('axis_horizontal_totals_mm'):
                stat_bits.append(f"H轴总标注=`{e['axis_horizontal_totals_mm']}`")
            if e.get('axis_vertical_totals_mm'):
                stat_bits.append(f"V轴总标注=`{e['axis_vertical_totals_mm']}`")
            md.append(f"\n#### `{e['rel']}`")
            md.append(f"- 状态：{', '.join(stat_bits)} ｜ 提取文件：{parts_s}")
            if e['drawing_titles']:
                md.append(f"- 图纸页图名（{len(e['drawing_titles'])}）：" + '；'.join(e['drawing_titles']))
            if e['tables']:
                preview = '；'.join(f'`{t[:55]}`' for t in e['tables'][:8])
                tail = f' …（共 {len(e["tables"])} 张，用 `--expand-doc` 查看全部）' if len(e['tables']) > 8 else ''
                md.append(f'- 含表格（{len(e["tables"])}）：{preview}{tail}')
            if e['sections']:
                img_secs = [s for s in e['sections'] if s['kind'] == 'docx_img_ocr']
                non_img_secs = [s for s in e['sections'] if s['kind'] != 'docx_img_ocr']
                shown, folded = _fold_sections_for_nav(non_img_secs)
                fold_note = f'（已折叠为 {len(shown)} 个章级骨干，完整 {len(non_img_secs)} 节用 `--expand-doc "{pathlib.Path(e["rel"]).name[:16]}"` 展开）' if folded else f'（全量 {len(non_img_secs)} 项）'
                md.append(f'- 目录树{fold_note}：')
                for sc in shown:
                    indent = '  ' + ('  ' if int(sc.get('level') or 1) >= 2 and not folded else ('  ' if int(sc.get('level') or 1) >= 2 else ''))
                    if sc.get('page_start') is not None and sc.get('page_end') is not None and sc['page_end'] > sc['page_start']:
                        pg_s = f" p.{sc['page_start']}-{sc['page_end']}"
                    elif sc.get('page') is not None:
                        pg_s = f" p.{sc['page']}"
                    else:
                        pg_s = ''
                    child_s = f" (+{sc['child_count']}子节)" if sc.get('child_count') else ''
                    span_s = '起' if sc.get('spans_multiple_parts') else ''
                    md.append(f"{indent}- `{sc['part_file']}` L{sc['start_line']}-{sc['end_line']}{span_s}{pg_s}：{sc['title']}{child_s}")
                if img_secs:
                    md.append(
                        f"  - `Word内嵌图像识读` 共 {len(img_secs)} 张：首项 `{img_secs[0]['part_file']}` L{img_secs[0]['start_line']} ～ 末项 `{img_secs[-1]['part_file']}` L{img_secs[-1]['end_line']}"
                    )

    nav_path = out / 'materials_nav_index.md'
    nav_path.write_text('\n'.join(md).strip() + '\n', encoding='utf-8')
    return cat_path, nav_path, mc_path, fig_path


def _collect_source_files(src: pathlib.Path, out_resolved: pathlib.Path, unpack_root: pathlib.Path, filt: str, extra_excludes: list[str]) -> tuple[list[tuple[pathlib.Path, str]], list[str]]:
    collected: list[tuple[pathlib.Path, str]] = []
    skipped: list[str] = []
    ignored_exts = {'.dwl', '.dwl2', '.bak', '.err', '.log', '.zip', '.tar', '.tgz', '.gz'}

    def _scan_root(root: pathlib.Path, rel_prefix: str = '', skip_dir: pathlib.Path | None = None) -> None:
        for p in sorted(root.rglob('*')):
            if not p.is_file() or p.name.startswith('~$') or p.name == '.done_sha':
                continue
            if skip_dir is not None:
                try:
                    p.resolve().relative_to(skip_dir)
                    continue
                except ValueError:
                    pass
            low_name = p.name.lower()
            if p.suffix.lower() in ignored_exts or low_name.endswith(('.tar.gz', '.tgz')):
                continue
            rel = f'{rel_prefix}{p.relative_to(root)}'
            if filt and filt not in str(p) and filt not in rel:
                continue
            if is_excluded(pathlib.Path(rel), extra_excludes, check_default_on_name_only=True):
                skipped.append(str(p))
                continue
            collected.append((p, rel))

    _scan_root(src, '', skip_dir=out_resolved)
    if unpack_root.is_dir():
        for sub in sorted(unpack_root.iterdir()):
            if sub.is_dir():
                _scan_root(sub, f'[解压:{sub.name}]/', skip_dir=None)
    return collected, skipped


def main() -> None:
    ap = argparse.ArgumentParser(description='Stage 0 全页无损资料建档与 PageIndex 两级目录树导航引擎（网页版自适应）')
    ap.add_argument('--source', required=True, help='上游资料根目录（支持直接传网页会话 uploads/ 目录）')
    ap.add_argument('--out', required=True, help='输出索引与提取文本目录')
    ap.add_argument('--title', default='', help='可选：方案正式全称（用于自动匹配 schedule_nodes.json 进度节点）')
    ap.add_argument('--auto-ocr', action='store_true', default=True, help='开启无配对/残缺CAD扫描PDF、独立图片与图像密集型Word全页自动OCR（默认开启）')
    ap.add_argument('--no-auto-ocr', dest='auto_ocr', action='store_false', help='关闭自动OCR')
    ap.add_argument('--ocr-backend', choices=['auto', 'vlm', 'ocr'], default='auto', help='大幅面工程蓝图识读后端（默认 auto：百炼 VLM 优先，自动回退内网 GLM-OCR）')
    ap.add_argument('--cache-dir', default='', help='可选：持久化 OCR 缓存目录')
    ap.add_argument('--rag-url', default='', help='rag-go 服务地址（默认 $RAG_V2_BASE_URL 或 http://127.0.0.1:8082）')
    ap.add_argument('--max-chars', type=int, default=25000000, help='单文件最大保留字符数（默认 2500万字无损保留）')
    ap.add_argument('--filter', default='', help='仅处理路径包含该关键词的文件')
    ap.add_argument('--exclude', action='append', default=[], help='附加隔离排除正则（可多次传入）')
    # 兼容旧命令行参数，不再触发页数截断
    ap.add_argument('--vlm-fallback', action='store_true', default=True, help=argparse.SUPPRESS)
    ap.add_argument('--no-vlm-fallback', dest='vlm_fallback', action='store_false', help=argparse.SUPPRESS)
    ap.add_argument('--vlm-max-pages', type=int, default=0, help=argparse.SUPPRESS)
    ap.add_argument('--max-pages', type=int, default=0, help=argparse.SUPPRESS)
    ap.add_argument('--blueprint-max-pages', type=int, default=0, help=argparse.SUPPRESS)
    ap.add_argument('--render-scanned', action='store_true', help=argparse.SUPPRESS)
    args = ap.parse_args()

    src = pathlib.Path(args.source)
    out = pathlib.Path(args.out)
    ext_dir = out / 'extracted'
    work_root = out / 'ocr_work'
    unpack_root = out / 'unpacked_archives'
    ext_dir.mkdir(parents=True, exist_ok=True)
    out_resolved = out.resolve()
    cache_dir = resolve_cache_dir(out, args.cache_dir)
    rag_url = (args.rag_url or os.environ.get('RAG_V2_BASE_URL') or 'http://127.0.0.1:8082').rstrip('/')

    unpacked_archives = unpack_web_archives(src, out_resolved, unpack_root)
    all_entries, skipped = _collect_source_files(src, out_resolved, unpack_root, args.filter, args.exclude)

    cad_entries = [(p, rel) for p, rel in all_entries if p.suffix.lower() in ('.dwg', '.dxf')]
    pdf_entries = [(p, rel) for p, rel in all_entries if p.suffix.lower() == '.pdf']
    other_entries = [(p, rel) for p, rel in all_entries if p.suffix.lower() not in ('.dwg', '.dxf', '.pdf')]
    cad_files = [p.resolve() for p, _rel in cad_entries]

    records: list[dict] = []
    cad_drawings: list[dict] = []
    vlm_fallback_files: list[dict] = []
    cad_meta_by_path: dict[pathlib.Path, dict] = {}
    paired_cads_with_pdf: set[pathlib.Path] = set()

    # Pass 1: CAD first so PDF pass knows whether paired CAD is stroked/sparse
    for p, rel in cad_entries:
        safe = _make_safe_stem(rel)
        out_txt = ext_dir / f'{safe}.txt'
        cat = classify_category(rel)
        tier = compute_authority_tier(rel, cat)
        frames_dir = out / 'cad_frames'
        frames_dir.mkdir(parents=True, exist_ok=True)
        cad_json_p = frames_dir / f'{safe}.json'
        info = extract_cad(p.resolve(), out_txt, max_chars=args.max_chars, cad_frames_json=cad_json_p)
        meta: dict = {'path': str(p.resolve()), 'rel': rel, 'category': cat, 'authority_tier': tier, 'ext': p.suffix.lower()}
        meta.update(info)
        cad_meta_by_path[p.resolve()] = meta
        records.append(meta)

    # Pass 2: PDFs (paired sparse CAD does NOT skip PDF!)
    for p, rel in pdf_entries:
        safe = _make_safe_stem(rel)
        out_txt = ext_dir / f'{safe}.txt'
        cat = classify_category(rel)
        tier = compute_authority_tier(rel, cat)
        paired = find_paired_cad(p, cad_files)
        paired_is_sparse = False
        if paired is not None:
            paired_cads_with_pdf.add(paired)
            paired_is_sparse = bool((cad_meta_by_path.get(paired) or {}).get('is_stroked_sparse_cad'))
        info = extract_pdf_full(
            p, out_txt, paired_cad=paired, paired_is_sparse=paired_is_sparse,
            cache_dir=cache_dir, work_root=work_root, ocr_backend=args.ocr_backend,
            auto_ocr=args.auto_ocr, max_chars=args.max_chars,
        )
        meta = {'path': str(p.resolve()), 'rel': rel, 'category': cat, 'authority_tier': tier, 'ext': '.pdf'}
        meta.update(info)
        if paired is not None and paired_is_sparse:
            cad_meta_by_path[paired]['paired_pdf_backfill'] = rel
        if info.get('needs_vlm'):
            vlm_fallback_files.append({
                'path': str(p.resolve()),
                'rel': rel,
                'authority_tier': tier,
                'pages': info.get('pages', 1),
                'status': info.get('status'),
                'ocr_errors': info.get('ocr_errors', []),
            })
        records.append(meta)

    # Pass 2b: Standalone stroked/sparse DWGs with NO paired PDF -> render & visual OCR fallback
    if args.auto_ocr:
        for cad_p, cmeta in cad_meta_by_path.items():
            if cmeta.get('is_stroked_sparse_cad') and cad_p not in paired_cads_with_pdf:
                safe = _make_safe_stem(cmeta['rel'])
                out_txt = ext_dir / f'{safe}.txt'
                _ocr_standalone_sparse_cad(
                    cad_p, cmeta, out_txt, cache_dir=cache_dir, work_root=work_root,
                    ocr_backend=args.ocr_backend, max_chars=args.max_chars,
                )

    # Rebuild cad_drawings after potential sparse-DWG render OCR updates
    for cad_p in cad_files:
        info = cad_meta_by_path[cad_p]
        cad_drawings.append({
            'path': info['path'],
            'rel': info['rel'],
            'category': info['category'],
            'authority_tier': info['authority_tier'],
            'status': info.get('status'),
            'read_mode': info.get('read_mode'),
            'frames_count': info.get('frames_count', 0),
            'tables_count': info.get('tables_count', 0),
            'grid_callouts_count': info.get('grid_callouts_count', 0),
            'notes_count': info.get('notes_count', 0),
            'is_stroked_sparse_cad': bool(info.get('is_stroked_sparse_cad')),
            'paired_pdf_backfill': info.get('paired_pdf_backfill', ''),
            'stroked_render_ocr': bool(info.get('stroked_render_ocr')),
            'cad_frames_json': info.get('cad_frames_json', ''),
            'orientation_verified': info.get('orientation_verified'),
            'axis_horizontal_totals_mm': info.get('axis_horizontal_totals_mm', []),
            'axis_vertical_totals_mm': info.get('axis_vertical_totals_mm', []),
            'table_titles': info.get('table_titles', []),
            'frames': info.get('frames', []),
        })

    # Pass 3: Office, standalone images, and plain text
    standalone_images_count = 0
    for p, rel in other_entries:
        safe = _make_safe_stem(rel)
        out_txt = ext_dir / f'{safe}.txt'
        suf = p.suffix.lower()
        cat = classify_category(rel)
        tier = compute_authority_tier(rel, cat)
        meta = {'path': str(p.resolve()), 'rel': rel, 'category': cat, 'authority_tier': tier, 'ext': suf}

        if suf in ('.docx', '.docm'):
            meta.update(extract_docx(p, out_txt, cache_dir=cache_dir, auto_ocr=args.auto_ocr, max_chars=args.max_chars))
        elif suf == '.doc':
            meta.update(extract_legacy_office(p, out_txt, '.docx', cache_dir=cache_dir, auto_ocr=args.auto_ocr, max_chars=args.max_chars))
        elif suf == '.xlsx':
            meta.update(extract_xlsx(p, out_txt, max_chars=args.max_chars))
        elif suf == '.xls':
            meta.update(extract_legacy_office(p, out_txt, '.xlsx', cache_dir=cache_dir, auto_ocr=args.auto_ocr, max_chars=args.max_chars))
        elif suf in EMBEDDED_IMG_EXTS:
            standalone_images_count += 1
            meta.update(extract_image_file(p, out_txt, cache_dir=cache_dir, auto_ocr=args.auto_ocr, max_chars=args.max_chars))
            if meta.get('needs_vlm'):
                vlm_fallback_files.append({
                    'path': str(p.resolve()),
                    'rel': rel,
                    'authority_tier': tier,
                    'pages': 1,
                    'status': meta.get('status'),
                })
        elif suf in ('.md', '.txt'):
            text = p.read_text(encoding='utf-8', errors='ignore')
            w = write_extracted_text(out_txt, text, max_chars=args.max_chars)
            meta.update({
                'status': 'ok',
                'read_mode': 'text_direct',
                'chars': w['chars'],
                'truncated': w['truncated'],
                'needs_vlm': False,
                'extracted': w['extracted'],
                'extracted_parts': w['extracted_parts'],
                'parts_count': w['parts_count'],
            })
        else:
            meta.update({'status': 'unsupported_ext_needs_convert', 'read_mode': 'unsupported', 'chars': 0, 'needs_vlm': False})
        records.append(meta)

    shutil.rmtree(work_root, ignore_errors=True)
    records.sort(key=lambda r: (r.get('authority_tier', 3), 0 if r.get('ext') in ('.dwg', '.dxf') else 1, r.get('rel', '')))
    cad_drawings.sort(key=lambda c: (c.get('authority_tier', 3), c.get('rel', '')))

    cad_catalog_path = out / 'cad_catalog.json'
    cad_catalog_path.write_text(json.dumps({
        'routing_policy': 'VECTOR_PLUGIN_FIRST_SPARSE_BACKFILL — CAD 矢量图走 maiyulao-cad 全量解析；炸散反导空壳 DWG 自动回补同名 PDF 或渲染视觉识读；无配对扫描/描边蓝图全页识读无页数截断。',
        'total_cad_drawings': len(cad_drawings),
        'drawings': cad_drawings,
        'total_vlm_fallback_pdfs': len(vlm_fallback_files),
        'vlm_fallback_files': vlm_fallback_files,
    }, ensure_ascii=False, indent=2), encoding='utf-8')

    index = {
        'source': str(src),
        'runtime_python': sys.executable,
        'pymupdf_available': _fitz is not None,
        'cache_dir': str(cache_dir),
        'cad_catalog': str(cad_catalog_path),
        'unpacked_archives': unpacked_archives,
        'standalone_images': standalone_images_count,
        'total_processed': len(records),
        'total_cad_drawings': len(cad_drawings),
        'total_vlm_fallback_pdfs': len(vlm_fallback_files),
        'total_skipped_isolated': len(skipped),
        'skipped_files': skipped,
        'vlm_fallback_files': vlm_fallback_files,
        'records': records,
    }
    idx_path = out / 'index.json'
    idx_path.write_text(json.dumps(index, ensure_ascii=False, indent=2), encoding='utf-8')

    valid_modes = {
        'maiyulao_cad_vector',
        'maiyulao_cad_stroked_render_ocr',
        'text_direct',
        'docx_inspect',
        'docx_inspect_plus_ocr',
        'openpyxl',
        'openpyxl_islands',
        'full_page_ocr',
        'full_page_ocr_sparse_cad_backfill',
        'hybrid_native_and_ocr',
        'hybrid_native_and_paired_cad',
        'standalone_image_ocr',
    }
    manifest_entries = []
    for r in records:
        rm = r.get('read_mode', '')
        ext_p = r.get('extracted') or ''
        is_paired = (rm in ('paired_cad_use_maiyulao_plugin', 'hybrid_native_and_paired_cad') and bool(r.get('paired_cad')))
        actually_extracted = (
            r.get('status') == 'ok'
            and rm in valid_modes
            and bool(ext_p)
            and pathlib.Path(ext_p).is_file()
        )
        manifest_entries.append({
            'basename': pathlib.Path(r.get('rel', '')).name,
            'rel': r.get('rel', ''),
            'authority_tier': r.get('authority_tier', 3),
            'ext': r.get('ext', ''),
            'status': r.get('status', ''),
            'read_mode': rm,
            'pages': r.get('pages'),
            'native_pages': r.get('native_pages'),
            'sandwich_ocr_pages': r.get('sandwich_ocr_pages'),
            'ocr_pages': r.get('ocr_pages'),
            'toc_source': r.get('toc_source', ''),
            'embedded_images_total': r.get('embedded_images_total'),
            'embedded_images_ocr_ok': r.get('embedded_images_ocr_ok'),
            'embedded_images_rotated': r.get('embedded_images_rotated'),
            'orientation_rotated': r.get('orientation_rotated'),
            'is_stroked_sparse_cad': r.get('is_stroked_sparse_cad'),
            'paired_is_sparse': r.get('paired_is_sparse'),
            'chars': int(r.get('chars') or 0),
            'effective_chars': int(r.get('effective_chars') or r.get('chars') or 0),
            'actually_extracted': actually_extracted,
            'paired_cad_extracted': is_paired,
            'needs_vlm': bool(r.get('needs_vlm', False)),
            'extracted': ext_p,
            'extracted_parts': r.get('extracted_parts') or ([ext_p] if ext_p else []),
        })
    manifest_path = out / 'read_manifest.json'
    extracted_ok_cnt = sum(1 for e in manifest_entries if e['actually_extracted'] or e['paired_cad_extracted'])
    manifest_path.write_text(json.dumps({
        'source': str(src),
        'total_files': len(manifest_entries),
        'extracted_count': extracted_ok_cnt,
        'directly_extracted_count': sum(1 for e in manifest_entries if e['actually_extracted']),
        'paired_cad_only_count': sum(1 for e in manifest_entries if e['paired_cad_extracted'] and not e['actually_extracted']),
        'pending_vlm_count': sum(1 for e in manifest_entries if e['needs_vlm']),
        'note': '仅 actually_extracted=true 或 paired_cad_extracted=true 的文件，方可在第 2 章编制依据中标注已读取；未读取文件必须诚实标明待补/未核。',
        'files': manifest_entries,
    }, ensure_ascii=False, indent=2), encoding='utf-8')

    cat_path, nav_path, mc_path, fig_path = build_navigation_artifacts(out, src, records, cad_drawings, unpacked_archives, rag_url)
    # Generic schedule ingestion (Primavera P6 .xer / Gantt PDF / schedule .xlsx — zero project hardcoding)
    sched_info = ''
    try:
        sp_script = pathlib.Path(__file__).resolve().parent / 'schedule_parser.py'
        if sp_script.is_file():
            sched_out = out / 'schedule_nodes.json'
            cmd_sp = [sys.executable, str(sp_script), '--source', str(src), '--out', str(sched_out)]
            if args.title:
                cmd_sp += ['--title', args.title]
            if unpack_root.is_dir():
                cmd_sp += ['--source', str(unpack_root)]
            r_sp = subprocess.run(cmd_sp, capture_output=True, text=True, timeout=120, check=False)
            if r_sp.returncode == 0 and sched_out.is_file():
                sched_obj = json.loads(sched_out.read_text(encoding='utf-8'))
                sched_info = f", schedule_sources={sched_obj.get('sources_count', 0)}, schedule_matched={sched_obj.get('matched_count', 0)}"
    except Exception as exc:
        sched_info = f', schedule_err={str(exc)[:60]}'
    print(
        f'INGEST DONE: processed={len(records)}, extracted_or_paired={extracted_ok_cnt}/{len(records)}, '
        f'cad_drawings={len(cad_drawings)}, archives={len(unpacked_archives)}, images={standalone_images_count}, '
        f'pending_vlm={len(vlm_fallback_files)}, isolated_skipped={len(skipped)}{sched_info}, '
        f'nav={nav_path} ({nav_path.stat().st_size}B), catalog={cat_path}, figures={fig_path}, checklist={mc_path}, manifest={manifest_path}'
    )


if __name__ == '__main__':
    main()
