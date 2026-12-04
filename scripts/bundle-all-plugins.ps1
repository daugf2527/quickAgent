<#
.SYNOPSIS
  Build and bundle all 6 Office / workbench plugins (word, markdown, excel, db,
  pdf, ppt) from the unified in-repo `office/` workspace into `bundled_plugins/`
  on Windows.
#>
param(
  [string[]]$Only = @('word','markdown','excel','db','pdf','ppt'),
  [switch]$RustOnly,
  [switch]$CleanOfficeTarget
)

$ErrorActionPreference = 'Stop'
$RepoRoot = Split-Path -Parent $PSScriptRoot
$OfficeRoot = Join-Path $RepoRoot 'office'
$OfficeManifest = Join-Path $OfficeRoot 'Cargo.toml'
$OfficeTarget = Join-Path $OfficeRoot 'target'
$OfficeRelease = Join-Path $OfficeTarget 'release'
$OfficeWeb = Join-Path $OfficeRoot 'web'
$BundledRoot = Join-Path $RepoRoot 'bundled_plugins'
New-Item -ItemType Directory -Force -Path $BundledRoot | Out-Null

# Prefer Node 22.14+ / 24 via fnm when available (Vite 7 requires Node >= 22.12).
if (Get-Command fnm -ErrorAction SilentlyContinue) {
  $fnmVersions = (& fnm list 2>$null) -join "`n"
  if ($fnmVersions -match 'v24\.21\.0') {
    & fnm env --shell power-shell | Out-String | Invoke-Expression
    & fnm use v24.21.0 | Out-Null
  } elseif ($fnmVersions -match 'v22\.14\.0') {
    & fnm env --shell power-shell | Out-String | Invoke-Expression
    & fnm use v22.14.0 | Out-Null
  }
}

$Selected = @($Only | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim().ToLowerInvariant() } | Where-Object { $_ })

function Should-Build([string[]]$Ids) {
  foreach ($id in $Ids) {
    if ($Selected -contains $id) { return $true }
  }
  return $false
}

function Invoke-Checked {
  param([string]$Label, [string]$WorkDir, [scriptblock]$Action)
  Write-Host "`n==> $Label" -ForegroundColor Cyan
  Push-Location $WorkDir
  try {
    & $Action
    if ($LASTEXITCODE -and $LASTEXITCODE -ne 0) {
      throw "$Label failed with exit code $LASTEXITCODE"
    }
  } finally {
    Pop-Location
  }
}

function Reset-Dir([string]$Path) {
  if (Test-Path -LiteralPath $Path) {
    cmd /c rmdir /s /q "`"$Path`"" 2>$null
    if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Recurse -Force }
  }
  New-Item -ItemType Directory -Force -Path $Path | Out-Null
}

function Copy-DirContents([string]$Src, [string]$Dst, [string[]]$ExcludeExts = @()) {
  New-Item -ItemType Directory -Force -Path $Dst | Out-Null
  Get-ChildItem -LiteralPath $Src -Force | ForEach-Object {
    if (-not $_.PSIsContainer -and ($ExcludeExts -contains $_.Extension.ToLowerInvariant())) {
      return
    }
    Copy-Item -LiteralPath $_.FullName -Destination $Dst -Recurse -Force
  }
}

# =========================================================================
# 0. Build all selected Rust server + Iced studio binaries in ONE workspace pass
# =========================================================================
$CargoBins = New-Object System.Collections.Generic.List[string]
if (Should-Build @('word'))     { $CargoBins.Add('word-server');     $CargoBins.Add('word-iced') }
if (Should-Build @('markdown')) { $CargoBins.Add('markdown-iced') }
if (Should-Build @('excel'))    { $CargoBins.Add('excel-server');    $CargoBins.Add('excel-iced') }
if (Should-Build @('db'))       { $CargoBins.Add('db-server');       $CargoBins.Add('db-iced') }
if (Should-Build @('pdf'))      { $CargoBins.Add('pdf-server');      $CargoBins.Add('pdf-iced') }
if (Should-Build @('ppt'))      { $CargoBins.Add('ppt-font-server'); $CargoBins.Add('ppt-iced') }

if ($CargoBins.Count -gt 0) {
  $binArgs = @('build', '--release', '--locked', '--manifest-path', $OfficeManifest)
  foreach ($b in $CargoBins) { $binArgs += @('--bin', $b) }
  Invoke-Checked "office workspace: build Rust release binaries ($($CargoBins -join ', '))" $RepoRoot {
    & cargo @binArgs
  }
}

# =========================================================================
# 1 & 2. office/web/docx -> bundled_plugins/word & bundled_plugins/markdown
# =========================================================================
if (Should-Build @('word','markdown')) {
  $DocxWeb = Join-Path $OfficeWeb 'docx'
  if (-not $RustOnly) {
    if (-not (Test-Path (Join-Path $DocxWeb 'node_modules'))) {
      Invoke-Checked 'office/web/docx: npm ci' $DocxWeb { npm ci --no-audit --no-fund }
    }
    Invoke-Checked 'office/web/docx: build word & markdown frontends' $DocxWeb {
      if (Should-Build @('word')) {
        npm run build:word
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
      }
      if (Should-Build @('markdown')) {
        npm run build:md
      }
    }
  }

  if (Should-Build @('word')) {
    $WordOut = Join-Path $BundledRoot 'word'
    if (-not $RustOnly) {
      Reset-Dir $WordOut
      New-Item -ItemType Directory -Force -Path (Join-Path $WordOut 'page'), (Join-Path $WordOut 'bin') | Out-Null
      Copy-DirContents (Join-Path $DocxWeb 'packages\word-editor\dist') (Join-Path $WordOut 'page')
    } else {
      New-Item -ItemType Directory -Force -Path (Join-Path $WordOut 'bin') | Out-Null
    }
    Copy-Item -Force (Join-Path $OfficeRelease 'word-server.exe') (Join-Path $WordOut 'bin\word-server.exe')
    Copy-Item -Force (Join-Path $OfficeRelease 'word-iced.exe') (Join-Path $WordOut 'bin\word-iced.exe')
    Copy-Item -Force (Join-Path $DocxWeb 'scripts\quickagent\SKILL.md') (Join-Path $WordOut 'SKILL.md')
    if (-not $RustOnly) {
      Invoke-Checked 'word: validate binary & generate plugin.json' $DocxWeb {
        node 'scripts\quickagent\manifest.mjs' $WordOut
      }
    }
  }

  if (Should-Build @('markdown')) {
    $MdOut = Join-Path $BundledRoot 'markdown'
    if (-not $RustOnly) {
      Reset-Dir $MdOut
      New-Item -ItemType Directory -Force -Path (Join-Path $MdOut 'page'), (Join-Path $MdOut 'bin') | Out-Null
      Copy-DirContents (Join-Path $DocxWeb 'packages\markdown-editor\dist') (Join-Path $MdOut 'page')
    } else {
      New-Item -ItemType Directory -Force -Path (Join-Path $MdOut 'bin') | Out-Null
    }
    Copy-Item -Force (Join-Path $OfficeRelease 'markdown-iced.exe') (Join-Path $MdOut 'bin\markdown-iced.exe')
    Copy-Item -Force (Join-Path $DocxWeb 'scripts\quickagent\markdown-SKILL.md') (Join-Path $MdOut 'SKILL.md')
    if (-not $RustOnly) {
      Invoke-Checked 'markdown: validate & generate plugin.json' $DocxWeb {
        node 'scripts\quickagent\markdown-manifest.mjs' $MdOut
      }
    }
  }
}

# =========================================================================
# 3 & 4. office/web/excel -> bundled_plugins/excel & bundled_plugins/db
# =========================================================================
if (Should-Build @('excel','db')) {
  $ExcelWeb = Join-Path $OfficeWeb 'excel'
  if (-not $RustOnly) {
    if (-not (Test-Path (Join-Path $ExcelWeb 'node_modules'))) {
      Invoke-Checked 'office/web/excel: npm ci' $ExcelWeb { npm ci --no-audit --no-fund }
    }
    Invoke-Checked 'office/web/excel: build excel-studio & db-studio frontends' $ExcelWeb {
      if (Should-Build @('excel')) {
        npm run build
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
      }
      if (Should-Build @('db')) {
        npm run build --workspace db-studio
      }
    }
  }

  if (Should-Build @('excel')) {
    $ExcelOut = Join-Path $BundledRoot 'excel'
    if (-not $RustOnly) {
      Reset-Dir $ExcelOut
      New-Item -ItemType Directory -Force -Path (Join-Path $ExcelOut 'page'), (Join-Path $ExcelOut 'bin') | Out-Null
      Copy-DirContents (Join-Path $ExcelWeb 'packages\excel-studio\dist') (Join-Path $ExcelOut 'page')
    } else {
      New-Item -ItemType Directory -Force -Path (Join-Path $ExcelOut 'bin') | Out-Null
    }
    Copy-Item -Force (Join-Path $OfficeRelease 'excel-server.exe') (Join-Path $ExcelOut 'bin\excel-server.exe')
    Copy-Item -Force (Join-Path $OfficeRelease 'excel-iced.exe') (Join-Path $ExcelOut 'bin\excel-iced.exe')
    Copy-Item -Force (Join-Path $ExcelWeb 'scripts\quickagent\SKILL.md') (Join-Path $ExcelOut 'SKILL.md')
    Invoke-Checked 'excel: generate plugin.json' $ExcelWeb {
      node 'scripts\quickagent\manifest.mjs' (Join-Path $ExcelOut 'plugin.json')
    }
  }

  if (Should-Build @('db')) {
    $DbOut = Join-Path $BundledRoot 'db'
    if (-not $RustOnly) {
      Reset-Dir $DbOut
      New-Item -ItemType Directory -Force -Path (Join-Path $DbOut 'page'), (Join-Path $DbOut 'bin') | Out-Null
      Copy-DirContents (Join-Path $ExcelWeb 'packages\db-studio\dist') (Join-Path $DbOut 'page')
    } else {
      New-Item -ItemType Directory -Force -Path (Join-Path $DbOut 'bin') | Out-Null
    }
    Copy-Item -Force (Join-Path $OfficeRelease 'db-server.exe') (Join-Path $DbOut 'bin\db-server.exe')
    Copy-Item -Force (Join-Path $OfficeRelease 'db-iced.exe') (Join-Path $DbOut 'bin\db-iced.exe')
    Copy-Item -Force (Join-Path $ExcelWeb 'scripts\quickagent-db\SKILL.md') (Join-Path $DbOut 'SKILL.md')
    Invoke-Checked 'db: generate plugin.json' $ExcelWeb {
      node 'scripts\quickagent-db\manifest.mjs' (Join-Path $DbOut 'plugin.json')
    }
  }
}

# =========================================================================
# 5. office/web/pdf -> bundled_plugins/pdf
# =========================================================================
if (Should-Build @('pdf')) {
  $PdfWeb = Join-Path $OfficeWeb 'pdf'
  $PdfOut = Join-Path $BundledRoot 'pdf'
  if (-not $RustOnly) {
    if (-not (Test-Path (Join-Path $PdfWeb 'node_modules'))) {
      Invoke-Checked 'office/web/pdf: npm ci' $PdfWeb { npm ci --no-audit --no-fund }
    }
    if (-not (Test-Path (Join-Path $PdfWeb 'node_modules\@rollup\rollup-win32-x64-msvc'))) {
      $rollupVer = (Get-Content -Raw (Join-Path $PdfWeb 'node_modules\rollup\package.json') | ConvertFrom-Json).version
      Invoke-Checked "office/web/pdf: install Windows Rollup native addon ($rollupVer)" $PdfWeb {
        npm install --no-save --no-audit --no-fund "@rollup/rollup-win32-x64-msvc@$rollupVer"
      }
    }
    Invoke-Checked 'office/web/pdf: build pdf-studio frontend' $PdfWeb {
      npm run build -w pdf-studio
    }
    Reset-Dir $PdfOut
    New-Item -ItemType Directory -Force -Path (Join-Path $PdfOut 'page'), (Join-Path $PdfOut 'bin') | Out-Null
    Copy-DirContents (Join-Path $PdfWeb 'packages\pdf-studio\dist') (Join-Path $PdfOut 'page')
  } else {
    New-Item -ItemType Directory -Force -Path (Join-Path $PdfOut 'bin') | Out-Null
  }

  Copy-Item -Force (Join-Path $OfficeRelease 'pdf-server.exe') (Join-Path $PdfOut 'bin\pdf-server.exe')
  Copy-Item -Force (Join-Path $OfficeRelease 'pdf-iced.exe') (Join-Path $PdfOut 'bin\pdf-iced.exe')
  Copy-Item -Force (Join-Path $PdfWeb 'scripts\quickagent\SKILL.md') (Join-Path $PdfOut 'SKILL.md')
  Invoke-Checked 'pdf: generate plugin.json' $PdfWeb {
    node 'scripts\quickagent\manifest.mjs' (Join-Path $PdfOut 'plugin.json')
  }
}

# =========================================================================
# 6. office/web/ppt -> bundled_plugins/ppt
# =========================================================================
if (Should-Build @('ppt')) {
  $PptWeb = Join-Path $OfficeWeb 'ppt'
  $PptOut = Join-Path $BundledRoot 'ppt'
  if (-not $RustOnly) {
    if (-not (Test-Path (Join-Path $PptWeb 'node_modules'))) {
      Invoke-Checked 'office/web/ppt: npm ci' $PptWeb { npm ci --no-audit --no-fund }
    }
    Invoke-Checked 'office/web/ppt: build WASM & Rspack bundle' $PptWeb {
      wasm-pack build rust-engine --target bundler --out-dir pkg --no-opt
      if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
      npx rspack build
    }

    Reset-Dir $PptOut
    New-Item -ItemType Directory -Force -Path (Join-Path $PptOut 'page'), (Join-Path $PptOut 'bin') | Out-Null
    Copy-DirContents (Join-Path $PptWeb 'dist') (Join-Path $PptOut 'page') -ExcludeExts @('.map')

    $PptIndex = Join-Path $PptOut 'page\index.html'
    @'
import pathlib, sys
path = pathlib.Path(sys.argv[1])
html = path.read_text(encoding="utf-8")
boot_head = """<style id="ppt-boot-style">
  html, body { margin: 0; height: 100%; background: #f5f5f7; overflow: hidden; }
  html:not([data-ppt-ready="1"]) .app-container { opacity: 0; visibility: hidden; pointer-events: none; }
  html[data-ppt-ready="1"] .app-container { opacity: 1; visibility: visible; transition: opacity 220ms ease; }
  #ppt-boot-loader {
    position: fixed; inset: 0; z-index: 99999;
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 14px;
    background: #f5f5f7;
    color: #1d1d1f;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Text", "Segoe UI", system-ui, sans-serif;
    transition: opacity 220ms ease, visibility 220ms ease;
  }
  #ppt-boot-loader.is-done { opacity: 0; visibility: hidden; pointer-events: none; }
  .ppt-boot-badge {
    width: 48px; height: 48px; border-radius: 14px;
    display: flex; align-items: center; justify-content: center;
    background: #ffffff;
    box-shadow: 0 6px 20px rgba(15, 23, 42, 0.08), inset 0 0 0 1px rgba(60, 60, 67, 0.1);
    position: relative;
  }
  .ppt-boot-ring {
    width: 24px; height: 24px; border-radius: 50%;
    border: 2.5px solid rgba(16, 185, 129, 0.18);
    border-top-color: #10b981;
    animation: ppt-boot-spin 0.78s linear infinite;
  }
  .ppt-boot-title { font-size: 14px; font-weight: 600; letter-spacing: -0.01em; color: #1d1d1f; }
  .ppt-boot-sub { font-size: 12px; color: #6e6e73; }
  @keyframes ppt-boot-spin { to { transform: rotate(360deg); } }
</style>
<script>(function(){
  const origFetch = window.fetch.bind(window);
  const localApiBase = new URL("../../local-api/", window.location.href).toString();
  window.fetch = function(input, init) {
    const raw = typeof input === "string" ? input : (input instanceof Request ? input.url : String(input));
    if (raw.startsWith("http://127.0.0.1:8080/")) {
      const rewritten = localApiBase + raw.slice("http://127.0.0.1:8080/".length);
      return origFetch(input instanceof Request ? new Request(rewritten, input) : rewritten, init);
    }
    return origFetch(input, init);
  };
  let revealed = false;
  function reveal() {
    if (revealed) return;
    revealed = true;
    requestAnimationFrame(() => requestAnimationFrame(() => {
      document.documentElement.setAttribute("data-ppt-ready", "1");
      const el = document.getElementById("ppt-boot-loader");
      if (el) {
        el.classList.add("is-done");
        setTimeout(() => el.remove(), 260);
      }
    }));
  }
  function hasAppStyles() {
    return Array.from(document.head.querySelectorAll("style")).some(s => s.id !== "ppt-boot-style");
  }
  if (hasAppStyles()) {
    reveal();
  } else {
    const observer = new MutationObserver(() => {
      if (hasAppStyles()) { observer.disconnect(); reveal(); }
    });
    observer.observe(document.head, { childList: true });
    setTimeout(() => { observer.disconnect(); reveal(); }, 6000);
  }
})();</script>"""
boot_body = """<div id="ppt-boot-loader" role="status" aria-live="polite">
  <div class="ppt-boot-badge"><span class="ppt-boot-ring" aria-hidden="true"></span></div>
  <div class="ppt-boot-title">PPT 编辑器</div>
  <div class="ppt-boot-sub">正在加载 Rust WASM 渲染引擎…</div>
</div>"""
marker = '<script src="index.js"'
if marker not in html:
    raise SystemExit("Expected index.js script tag in dist/index.html")
html = html.replace(marker, boot_head + "\n" + marker, 1)
if "<body>" not in html:
    raise SystemExit("Expected <body> tag in dist/index.html")
html = html.replace("<body>", "<body>\n" + boot_body, 1)
path.write_text(html, encoding="utf-8")
'@ | python - $PptIndex
    if ($LASTEXITCODE -ne 0) { throw 'Failed to patch PPT index.html' }
  } else {
    New-Item -ItemType Directory -Force -Path (Join-Path $PptOut 'bin') | Out-Null
  }

  Copy-Item -Force (Join-Path $OfficeRelease 'ppt-font-server.exe') (Join-Path $PptOut 'bin\ppt-font-server.exe')
  Copy-Item -Force (Join-Path $OfficeRelease 'ppt-iced.exe') (Join-Path $PptOut 'bin\ppt-iced.exe')

  Set-Content -Path (Join-Path $PptOut 'plugin.json') -Encoding UTF8 -Value @'
{
  "version": 1,
  "id": "ppt",
  "library": "ppt",
  "title": "PPT 编辑器",
  "enabled_by_default": true,
  "skill": "SKILL.md",
  "pages": [
    {
      "id": "studio",
      "title": "PPT 编辑器",
      "entry": "page/index.html",
      "renderer": "html"
    },
    {
      "id": "studio-iced",
      "title": "PPT 编辑器（原生）",
      "entry": "bin/ppt-iced",
      "renderer": "iced"
    }
  ],
  "local_service": {
    "program": "bin/ppt-font-server"
  }
}
'@

  Set-Content -Path (Join-Path $PptOut 'SKILL.md') -Encoding UTF8 -Value @'
---
name: ppt
description: 本地 Rust WASM PPTX 演示文稿渲染与编辑工作台模块
---

# PPT 编辑器模块

本模块随 QuickAgent 模块化打包自动启用，提供基于 Rust WASM（`cosmic-text`）与 HTML5 Canvas 的本地 `.pptx` 渲染、编辑、模板预览与导出工作台。

- 点击左侧导航栏的 **PPT 编辑器** 图标即可直接打开工作台；
- 支持加载示例文稿、打开/拖入本地 `.pptx` 文件、编辑页面元素与排版、以及导出修改后的 `.pptx` 文件；
- 系统字体由随包附带的 `ppt-font-server` 本地助手按需自动提供，无需手工启动额外端口。
'@
}

if ($CleanOfficeTarget) {
  foreach ($t in @($OfficeTarget, (Join-Path $OfficeWeb 'ppt\rust-engine\target'))) {
    if (Test-Path $t) { cmd /c rmdir /s /q "`"$t`"" 2>$null }
  }
}

Write-Host "`n==> Summary of bundled_plugins:" -ForegroundColor Green
Get-ChildItem -LiteralPath $BundledRoot -Directory | ForEach-Object {
  $pj = Join-Path $_.FullName 'plugin.json'
  $hasManifest = Test-Path $pj
  $bins = (Get-ChildItem -LiteralPath (Join-Path $_.FullName 'bin') -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Name) -join ', '
  Write-Host ("  - {0,-10} manifest={1,-5} bins=[{2}]" -f $_.Name, $hasManifest, $bins)
}
