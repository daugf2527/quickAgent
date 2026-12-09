import json,os,shutil,sys,subprocess,tempfile,zipfile,xml.etree.ElementTree as ET
from pathlib import Path
path=Path(sys.argv[1]);name=sys.argv[2];ext=Path(name).suffix.lower();warnings=[]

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
    cache_dir = Path(tempfile.gettempdir()) / 'qa_cad_read_cache'
    cache_dir.mkdir(parents=True, exist_ok=True)
    target = cache_dir / f'{cad_path.name}{cad_ext}'
    if not target.exists():
        shutil.copyfile(cad_path, target)
    result = subprocess.run([cadpeek, 'inspect', str(target)], capture_output=True, timeout=60, check=False)
    if result.returncode != 0:
        err = (result.stderr or result.stdout).decode('utf-8', errors='replace')[:300]
        raise RuntimeError(f'cadpeek-rs 解析失败: {err}')
    raw = result.stdout.decode('utf-8', errors='replace').strip()
    return f'CAD 图纸: {cad_name}\n工作区镜像路径: uploads/{cad_name}\n\n{raw}'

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
