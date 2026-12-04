#!/usr/bin/env bash
# Sync a clean, fast source snapshot of this repository into the VirtualBox Win11
# shared folder so Windows can run `scripts\package-windows-iced.ps1` directly.
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:-/home/goodtime/win11_data/shared/quickagent-win-src}"

mkdir -p "$DEST"

rsync -a --delete \
  --exclude='.git/' \
  --exclude='target/' \
  --exclude='desktop-iced/target/' \
  --exclude='desktop/target/' \
  --exclude='office/target/' \
  --exclude='office/web/' \
  --include='frontend/' \
  --include='frontend/src/' \
  --include='frontend/src/assets/' \
  --include='frontend/src/assets/star.png' \
  --exclude='frontend/**' \
  --exclude='bundled_plugins/*/bin/' \
  --exclude='node_modules/' \
  --exclude='scratch/' \
  --exclude='.codex-workspace-mcp/' \
  --exclude='.vite/' \
  --exclude='dist/' \
  "$REPO_ROOT/" "$DEST/"

echo "Synced clean Windows build source -> $DEST"
du -sh "$DEST"
