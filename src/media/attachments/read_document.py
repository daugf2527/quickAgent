import json,os,shutil,sys,subprocess,tempfile,zipfile,xml.etree.ElementTree as ET
from pathlib import Path
path=Path(sys.argv[1]);name=sys.argv[2];ext=Path(name).suffix.lower();warnings=[]

def _format_cad_inspect_summary(ins: dict) -> str:
    sections: list[str] = []
    stats = ins.get('bbox') or {}
    hdr_bits = [
        f"layout={ins.get('active_layout') or 'Model'}",
        f"visible_entities={ins.get('visible_entities') or 0}",
        f"texts={ins.get('texts_total') or len(ins.get('texts') or [])}",
        f"dims={ins.get('dims_total') or len(ins.get('dims') or [])}",
    ]
    if isinstance(stats, dict) and stats:
        hdr_bits.append(
            f"bbox=[{stats.get('xmin')}, {stats.get('ymin')}, {stats.get('xmax')}, {stats.get('ymax')}]"
        )
    umw = ins.get('unit_mismatch_warning')
    if isinstance(umw, dict) and umw.get('message'):
        hdr_bits.append(f"UNIT_WARNING={umw['message']}")
    if ins.get('needs_oda_fallback'):
        hdr_bits.append(f"ODA_FALLBACK={ins.get('oda_fallback_reason') or 'true'}")
    sections.append('## 概览\n' + ' | '.join(hdr_bits))

    tb = ins.get('title_block')
    if isinstance(tb, dict) and tb:
        tb_lines = [
            f"- {k}: {v}"
            for k, v in tb.items()
            if v is not None and str(v).strip() and k not in ('fields', 'raw_rows', 'title_block_raw_cells', 'grid')
        ]
        fields = tb.get('fields') if isinstance(tb.get('fields'), dict) else {}
        for k, v in fields.items():
            if v:
                tb_lines.append(f"- {k}: {v}")
        grid = tb.get('grid') if isinstance(tb.get('grid'), list) else []
        if grid:
            for row in grid:
                if isinstance(row, list):
                    cells = [str(c).strip() for c in row if str(c).strip()]
                    if cells:
                        tb_lines.append('| ' + ' | '.join(cells) + ' |')
        elif isinstance(tb.get('raw_rows'), list):
            for r in tb.get('raw_rows') or []:
                s = str(r).strip()
                if s:
                    tb_lines.append(f'| {s} |')
        if tb_lines:
            sections.append('## 图签\n' + '\n'.join(tb_lines))

    clusters = ins.get('callout_clusters') or []
    if clusters:
        cl_lines = [f"- {c.get('text')}" for c in clusters if isinstance(c, dict) and c.get('text')]
        if cl_lines:
            sections.append('## 引线标注聚类\n' + '\n'.join(cl_lines))

    notes = ins.get('design_notes') or []
    if notes:
        n_lines = []
        for n in notes:
            txt = n.get('text') if isinstance(n, dict) else str(n)
            if txt and str(txt).strip():
                n_lines.append(f"- {str(txt).strip()}")
        if n_lines:
            sections.append('## 设计说明\n' + '\n'.join(n_lines))

    for src_key, label in (('native_tables', '原生表格'), ('grid_tables', '网格表格'), ('stitched_tables', '拼接表格'), ('ole_tables', 'OLE表格')):
        for idx, tbl in enumerate(ins.get(src_key) or []):
            if not isinstance(tbl, dict):
                continue
            grid = tbl.get('grid') or []
            rows = tbl.get('rows') or []
            title = tbl.get('table_title') or tbl.get('title') or f'{label}#{idx+1}'
            body = [' | '.join(str(c).strip() for c in r) for r in grid] if grid else [str(r) for r in rows]
            if body:
                sections.append(f'## {title} ({label})\n' + '\n'.join(body))

    dims = ins.get('dims') or []
    if dims:
        d_lines = []
        for d in dims[:500]:
            if isinstance(d, dict):
                s = str(d.get('shown') or d.get('override') or d.get('measured_cad') or '').strip()
                if s:
                    d_lines.append(s)
        if d_lines:
            sections.append('## 尺寸标注\n' + ' ; '.join(d_lines))

    texts = ins.get('texts') or []
    if texts:
        t_lines = []
        for t in texts:
            v = t.get('text') if isinstance(t, dict) else str(t)
            if v and str(v).strip():
                t_lines.append(str(v).strip())
        if t_lines:
            sections.append('## 文本内容\n' + '\n'.join(t_lines))

    return '\n\n'.join(sections)


def extract_cad_text(cad_path: Path, cad_name: str, cad_ext: str) -> str:
    candidates = [
        os.environ.get('MAIYULAO_CAD_BIN') or '',
        os.environ.get('CADPEEK_BIN') or '',
        shutil.which('maiyulao-cad') or '',
        shutil.which('cadpeek-rs') or '',
        str(Path.home() / '.local' / 'bin' / 'maiyulao-cad'),
        str(Path.home() / '.local' / 'bin' / 'cadpeek-rs'),
    ]
    cadpeek = next((c for c in candidates if c and Path(c).is_file()), None)
    if not cadpeek:
        raise ValueError('已保存 CAD 图纸，但未找到 maiyulao-cad / cadpeek-rs 解析引擎。请直接调用 十四局工程.解析CAD图纸 或 maiyulao-cad MCP 工具。')
    # Read-only in-place inspect preserves relative XREF/raster attachments alongside cad_path.
    result = subprocess.run([cadpeek, 'inspect', str(cad_path), '--full', '--json'], capture_output=True, timeout=60, check=False)
    if result.returncode != 0:
        err = (result.stderr or result.stdout).decode('utf-8', errors='replace')[:300]
        raise RuntimeError(f'cadpeek-rs 解析失败: {err}')
    raw = result.stdout.decode('utf-8', errors='replace').strip()
    try:
        payload = json.loads(raw)
        ins = payload.get('inspect') if isinstance(payload, dict) and isinstance(payload.get('inspect'), dict) else payload
        if isinstance(ins, dict):
            formatted = _format_cad_inspect_summary(ins)
            return f'CAD 图纸: {cad_name}\n工作区原始路径: uploads/{cad_name}\n\n{formatted}'
    except Exception:
        pass
    return f'CAD 图纸: {cad_name}\n工作区原始路径: uploads/{cad_name}\n\n{raw}'

def extract_pdf_text(pdf_path: Path) -> str:
    if shutil.which('pdftotext'):
        result=subprocess.run(['pdftotext','-layout','-enc','UTF-8',str(pdf_path),'-'],capture_output=True,timeout=30,check=True)
        return result.stdout.decode('utf-8')
    try:
        import fitz  # PyMuPDF
        with fitz.open(str(pdf_path)) as doc:
            return '\n\f\n'.join(page.get_text('text') or '' for page in doc)
    except ImportError:
        pass
    for mod_name in ('pypdf', 'PyPDF2'):
        try:
            mod=__import__(mod_name)
            reader=mod.PdfReader(str(pdf_path))
            return '\n\f\n'.join((page.extract_text() or '') for page in reader.pages)
        except ImportError:
            pass
    try:
        import pdfplumber
        with pdfplumber.open(str(pdf_path)) as pdf:
            return '\n\f\n'.join((page.extract_text() or '') for page in pdf.pages)
    except ImportError:
        pass
    raise RuntimeError('PDF 文本提取需要安装 Poppler (pdftotext) 或 Python pypdf/pymupdf (pip install pypdf)')

try:
    if ext=='.pdf':
        text=extract_pdf_text(path)
        if not text.strip(): warnings.append('PDF 未提取到文字；可能为扫描件，需要将相关页渲染为图片后进行视觉分析。')
    elif ext=='.docx':
        with zipfile.ZipFile(path) as z:
            entry=z.getinfo('word/document.xml')
            if entry.file_size>32*1024*1024: raise ValueError('DOCX 正文解压后超过限制')
            root=ET.fromstring(z.read(entry));ns={'w':'http://schemas.openxmlformats.org/wordprocessingml/2006/main'}
            text='\n'.join(''.join(p.itertext()) for p in root.findall('.//w:p',ns))
            # itertext includes inline text and preserves paragraph/table traversal order.
            if z.namelist().count('word/document.xml')!=1:raise ValueError('DOCX 正文结构无效')
            warnings.append('已提取正文和表格文字；图片和复杂版式不包含在文字提取结果中。')
    elif ext in ('.dwg', '.dxf'):
        text=extract_cad_text(path, name, ext)
        warnings.append(f'已通过 cadpeek-rs 提取 CAD 结构化摘要；工作区原始图纸位于 uploads/{name}，可进一步调用 十四局工程.解析CAD图纸。')
    elif ext in ('.txt','.md','.csv','.json','.xml','.html','.css','.js','.ts','.py','.rs','.go','.yaml','.yml','.svg'):
        raw=path.read_bytes()
        try:text=raw.decode('utf-8-sig')
        except UnicodeDecodeError:text=raw.decode('gb18030');warnings.append('文件按 GB18030 解码。')
    else: raise ValueError('该格式已保存，但尚无对应的内容解析器。')
    if len(text)>8_000_000:raise ValueError('提取文本超过限制')
    # The host consumes UTF-8 JSON regardless of the Windows console code page.
    sys.stdout.buffer.write(json.dumps({'text':text,'warnings':warnings},ensure_ascii=True).encode('ascii'))
except Exception as e:
    print(str(e),file=sys.stderr);sys.exit(1)
