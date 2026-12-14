param(
  [string]$OutDir = "",
  [string]$Version = "",
  [switch]$InstallDeps,
  [switch]$InternalDailyReport,
  [switch]$IncludeSmartSearch
)
$ErrorActionPreference = "Stop"
$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
if (-not $Version) {
  $match = Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
  if (-not $match) { throw "无法从 Cargo.toml 读取版本号" }
  $Version = $match.Matches[0].Groups[1].Value
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "Windows 安装包版本需要是数字版本，例如 0.2.1" }
if (-not $OutDir) { $OutDir = Join-Path $root "dist" }
if (-not (Test-Path (Join-Path $root "bundled_plugins\word\plugin.json"))) {
  Write-Warning "未检测到预生成的 Office 插件包。内置工作台和服务仍会打包。如需插件页面清单，请先运行 scripts\bundle-all-plugins.ps1。"
}
$drive = Get-PSDrive -Name ((Get-Item $root).PSDrive.Name)
if ($null -ne $drive.Free -and $drive.Free -lt 20GB) { throw "构建所在磁盘可用空间不足 20 GiB" }
$params = @{OutDir=$OutDir; Version=$Version}
if ($InstallDeps) { $params.InstallDeps = $true }
if ($InternalDailyReport) { $params.InternalDailyReport = $true }
if ($IncludeSmartSearch) { $params.IncludeSmartSearch = $true }
& (Join-Path $PSScriptRoot "package-windows-iced.ps1") @params
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$installer = Join-Path $OutDir "QuickAgent-Setup-$Version-x64.exe"
if (-not (Test-Path -LiteralPath $installer)) {
  throw "未生成安装程序，请安装 Inno Setup 6 并重新运行。"
}
