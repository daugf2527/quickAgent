#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
usage() {
  cat <<'EOF'
用法：./package.sh [--internal-daily-report] [--smart-search]
在 macOS 生成 DMG，在 Linux 生成 tar.gz 和（安装 dpkg-deb 时）DEB。
Windows 请运行 package.cmd 或 scripts/package-windows-iced.ps1。
VERSION 和 OUT_DIR 环境变量可覆盖版本号和输出目录。
EOF
}
if [[ "${1:-}" == "--help" || "${1:-}" == "-h" ]]; then usage; exit 0; fi
export VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$ROOT/Cargo.toml" | head -n 1)}"
export OUT_DIR="${OUT_DIR:-$ROOT/dist}"
if [[ "${CARGO_TARGET_DIR:-}" != "" && "${CARGO_TARGET_DIR:0:1}" != "/" ]]; then
  echo "请将 CARGO_TARGET_DIR 设置为绝对路径。" >&2
  exit 2
fi
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$ ]]; then
  echo "无效的版本号：$VERSION" >&2
  exit 2
fi
mkdir -p "$OUT_DIR"
if [[ ! -f "$ROOT/bundled_plugins/word/plugin.json" ]]; then
  echo "提示：未检测到预生成的 Office 插件包，安装包将包含内置桌面工作台和服务，但不包含这些外部插件的页面清单。" >&2
  echo "如需完整插件，请先运行 scripts/bundle-all-plugins.sh。" >&2
fi
available_kb=$(df -Pk "$ROOT" | awk 'NR == 2 {print $4}')
if (( available_kb < 20 * 1024 * 1024 )); then
  echo "构建所在磁盘可用空间不足 20 GiB。" >&2
  exit 1
fi
case "$(uname -s)" in
  Darwin) exec "$ROOT/scripts/package-macos-iced.sh" "$@" ;;
  Linux) exec "$ROOT/scripts/package-linux-iced.sh" "$@" ;;
  *) echo "请在 macOS、Linux 或 Windows 上运行对应的打包入口。" >&2; exit 1 ;;
esac
