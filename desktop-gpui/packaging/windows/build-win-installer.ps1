param(
    [switch]$SkipKernelBuild,
    [string]$Version = "0.1.0"
)

$ErrorActionPreference = "Stop"

$ScriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$GpuiRoot  = Resolve-Path (Join-Path $ScriptDir "..\..")
$RepoRoot  = Resolve-Path (Join-Path $GpuiRoot "..")
$DistDir   = Join-Path $GpuiRoot "dist"
$StageDir  = Join-Path $DistDir "staging"
$IconPath  = Join-Path $ScriptDir "icon.ico"
$NsiPath   = Join-Path $ScriptDir "installer.nsi"
$OutExe    = Join-Path $DistDir "QuickAgent-GPUI-$Version-x64-setup.exe"

Write-Host "[1/5] Locating NSIS (makensis.exe)..." -ForegroundColor Cyan
$MakeNsisCandidates = @(
    (Get-Command makensis -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
    (Join-Path $env:LOCALAPPDATA "tauri\NSIS\makensis.exe"),
    "C:\Program Files (x86)\NSIS\makensis.exe",
    "C:\Program Files\NSIS\makensis.exe"
) | Where-Object { $_ -and (Test-Path $_) }

$MakeNsis = $MakeNsisCandidates | Select-Object -First 1
if (-not $MakeNsis) {
    throw "makensis.exe not found. Install NSIS 3.x or run Tauri build once so %LOCALAPPDATA%\tauri\NSIS\makensis.exe is available."
}
Write-Host "      Using NSIS: $MakeNsis"

if (-not (Test-Path $IconPath)) {
    $FallbackIcon = Join-Path $RepoRoot "desktop\icons\icon.ico"
    if (Test-Path $FallbackIcon) {
        Copy-Item $FallbackIcon $IconPath -Force
    } else {
        throw "App icon not found at $IconPath or $FallbackIcon"
    }
}

$KernelExe = Join-Path $RepoRoot "target\release\codex-workspace-mcp.exe"
if (-not $SkipKernelBuild -or -not (Test-Path $KernelExe)) {
    Write-Host "[2/5] Building Rust kernel (codex-workspace-mcp --release)..." -ForegroundColor Cyan
    Push-Location $RepoRoot
    try {
        cargo build --release --bin codex-workspace-mcp
        if ($LASTEXITCODE -ne 0) { throw "Kernel release build failed with exit code $LASTEXITCODE" }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "[2/5] Reusing existing release kernel: $KernelExe" -ForegroundColor Yellow
}

Write-Host "[3/5] Building QuickAgent GPUI shell (quickagent-gpui --release)..." -ForegroundColor Cyan
if (-not $env:GPUI_FXC_PATH -or -not (Test-Path $env:GPUI_FXC_PATH)) {
    $FxcRoots = @(
        "C:\Program Files (x86)\Windows Kits\10\bin",
        "C:\Program Files\Windows Kits\10\bin",
        "D:\Windows Kits\10\bin"
    )
    try {
        $RegRoot = (Get-ItemProperty -Path "HKLM:\SOFTWARE\Microsoft\Windows Kits\Installed Roots" -Name KitsRoot10 -ErrorAction SilentlyContinue).KitsRoot10
        if ($RegRoot) { $FxcRoots = @((Join-Path $RegRoot "bin")) + $FxcRoots }
    } catch {}
    foreach ($Root in $FxcRoots) {
        if (Test-Path $Root) {
            $Found = Get-ChildItem -Path $Root -Recurse -Filter "fxc.exe" -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -match '\\x64\\fxc\.exe$' } |
                Sort-Object FullName -Descending |
                Select-Object -First 1
            if ($Found) {
                $env:GPUI_FXC_PATH = $Found.FullName
                Write-Host "      Auto-detected GPUI_FXC_PATH: $($env:GPUI_FXC_PATH)"
                break
            }
        }
    }
}
cargo build --release --manifest-path (Join-Path $GpuiRoot "Cargo.toml")
if ($LASTEXITCODE -ne 0) { throw "GPUI release build failed with exit code $LASTEXITCODE" }

$GpuiExe = Join-Path $GpuiRoot "target\release\quickagent-gpui.exe"
if (-not (Test-Path $GpuiExe)) { throw "Missing built binary: $GpuiExe" }

Write-Host "[4/5] Staging self-contained package layout in $StageDir..." -ForegroundColor Cyan
if (Test-Path $StageDir) { Remove-Item $StageDir -Recurse -Force }
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $GpuiExe (Join-Path $StageDir "quickagent-gpui.exe") -Force
Copy-Item $KernelExe (Join-Path $StageDir "grow-agent.exe") -Force
Copy-Item $IconPath (Join-Path $StageDir "icon.ico") -Force

$RgPath = Join-Path $RepoRoot "desktop\binaries\rg.exe"
if (Test-Path $RgPath) {
    Copy-Item $RgPath (Join-Path $StageDir "rg.exe") -Force
}

$BundledSrc = Join-Path $RepoRoot "bundled_plugins"
if (Test-Path $BundledSrc) {
    $BundledDst = Join-Path $StageDir "bundled_plugins"
    New-Item -ItemType Directory -Force -Path $BundledDst | Out-Null
    Get-ChildItem -Path $BundledSrc -Directory | ForEach-Object {
        Copy-Item $_.FullName (Join-Path $BundledDst $_.Name) -Recurse -Force
    }
}

$BuiltinPlugins = @("blueprint", "code_index", "web", "desktop", "git", "ssh")
foreach ($Plug in $BuiltinPlugins) {
    $Src = Join-Path $RepoRoot "src\server\builtin_plugins\$Plug"
    if (Test-Path $Src) {
        $Dst = Join-Path $StageDir "src\server\builtin_plugins\$Plug"
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Dst) | Out-Null
        Copy-Item $Src $Dst -Recurse -Force
    }
}

$Licenses = @(
    (Join-Path $RepoRoot "third_party\DSH-LICENSE.txt"),
    (Join-Path $RepoRoot "desktop\binaries\ripgrep-COPYING"),
    (Join-Path $RepoRoot "desktop\binaries\ripgrep-LICENSE-MIT"),
    (Join-Path $RepoRoot "desktop\binaries\ripgrep-UNLICENSE")
)
foreach ($Lic in $Licenses) {
    if (Test-Path $Lic) {
        Copy-Item $Lic (Join-Path $StageDir (Split-Path -Leaf $Lic)) -Force
    }
}

Write-Host "[5/5] Compiling NSIS Windows Installer -> $OutExe..." -ForegroundColor Cyan
& $MakeNsis "/V2" "/DAPP_VERSION=$Version" "/DSTAGING_DIR=$StageDir" "/DICON_FILE=$IconPath" "/DOUT_FILE=$OutExe" $NsiPath
if ($LASTEXITCODE -ne 0) { throw "NSIS build failed with exit code $LASTEXITCODE" }

$Item = Get-Item $OutExe
$Hash = (Get-FileHash $OutExe -Algorithm SHA256).Hash
$SizeMB = [math]::Round($Item.Length / 1MB, 2)
Write-Host ""
Write-Host "SUCCESS: $OutExe" -ForegroundColor Green
Write-Host "SIZE:    $SizeMB MB ($($Item.Length) bytes)"
Write-Host "SHA256:  $Hash"
