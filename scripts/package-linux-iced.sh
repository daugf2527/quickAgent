#!/usr/bin/env bash
# One-click Linux x86_64 build & installer packager for QuickAgent (`desktop-iced`).
#
# Produces in `dist/` (or $OUT_DIR):
#   1. QuickAgent-<ver>-Linux-<arch>-portable.tar.gz  (green portable package)
#   2. quickagent_<ver>_<deb_arch>.deb                (Debian/Ubuntu .deb installer)
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="${VERSION:-$(sed -n 's/^version = "\([^"]*\)".*/\1/p' "$REPO_ROOT/Cargo.toml" | head -n 1)}"
VERSION="${VERSION:-0.2.5}"
OUT_DIR="${OUT_DIR:-$REPO_ROOT/dist}"
INTERNAL_DAILY_REPORT="${INTERNAL_DAILY_REPORT:-0}"
ENABLE_SMART_SEARCH="${ENABLE_SMART_SEARCH:-0}"
SKIP_DEB="${SKIP_DEB:-0}"
for arg in "$@"; do
  case "$arg" in
    --internal-daily-report) INTERNAL_DAILY_REPORT=1 ;;
    --smart-search) ENABLE_SMART_SEARCH=1 ;;
    --skip-deb) SKIP_DEB=1 ;;
    *)
      echo "ERROR: Unknown argument: $arg (supported: --internal-daily-report, --smart-search, --skip-deb)" >&2
      exit 2
      ;;
  esac
done
ARCH="$(uname -m)"
case "$ARCH" in
  x86_64)  DEB_ARCH="amd64" ;;
  aarch64) DEB_ARCH="arm64" ;;
  *)       DEB_ARCH="$ARCH" ;;
esac

HC_MODELS_DIR="${HC_MODELS_DIR:-$REPO_ROOT/models/hermitcrab}"
if [[ "$ENABLE_SMART_SEARCH" == "1" && ! -d "$HC_MODELS_DIR" ]]; then
  echo "ERROR: HermitCrab model weights directory not found: $HC_MODELS_DIR" >&2
  exit 1
fi

step() {
  printf '\n==> %s\n' "$1"
}

mkdir -p "$OUT_DIR"

ICED_FEATURES=()
if [[ "$INTERNAL_DAILY_REPORT" == "1" ]]; then
  ICED_FEATURES+=(internal-daily-report)
fi
if [[ "$ENABLE_SMART_SEARCH" == "1" ]]; then
  ICED_FEATURES+=(experimental-smart-search)
fi
ICED_CARGO_FEATURES=()
if [[ ${#ICED_FEATURES[@]} -gt 0 ]]; then
  FEAT_CSV="$(IFS=,; echo "${ICED_FEATURES[*]}")"
  ICED_CARGO_FEATURES+=(--features "$FEAT_CSV")
  step "Building quickagent-iced (release, Linux $ARCH, features: $FEAT_CSV)"
else
  step "Building quickagent-iced (release, Linux $ARCH)"
fi
cargo build --release --manifest-path "$REPO_ROOT/desktop-iced/Cargo.toml" --bin quickagent-iced "${ICED_CARGO_FEATURES[@]}"

step "Building bundled Office plugin services (release, Linux $ARCH)"
cargo build --release --manifest-path "$REPO_ROOT/office/Cargo.toml" \
  --bin db-server \
  --bin excel-server \
  --bin word-server \
  --bin pdf-server \
  --bin ppt-server \
  --bin ppt-font-server

MAIN_BIN="${CARGO_TARGET_DIR:-$REPO_ROOT/desktop-iced/target}/release/quickagent-iced"
if [[ ! -f "$MAIN_BIN" ]]; then
  echo "ERROR: Expected binary not found: $MAIN_BIN" >&2
  exit 1
fi

STAGE_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/quickagent-linux-pkg.XXXXXX")"
trap 'rm -rf "$STAGE_ROOT"' EXIT
APP_DIR="$STAGE_ROOT/QuickAgent-$VERSION-Linux-$ARCH"
mkdir -p "$APP_DIR"

step "Staging clean runtime bundle ($APP_DIR)"
install -m 0755 "$MAIN_BIN" "$APP_DIR/quickagent-iced"

# Copy only runtime built-in plugin manifests/skills/schemas (never leak .rs sources;
# exclude internal daily_report and experimental smart_search assets unless explicitly enabled)
while IFS= read -r -d '' src_file; do
  rel="${src_file#"$REPO_ROOT"/}"
  if [[ "$INTERNAL_DAILY_REPORT" != "1" && "$rel" == src/server/builtin_plugins/daily_report/* ]]; then
    continue
  fi
  if [[ "$ENABLE_SMART_SEARCH" != "1" && "$rel" == src/server/builtin_plugins/smart_search/* ]]; then
    continue
  fi
  mkdir -p "$APP_DIR/$(dirname "$rel")"
  cp -p "$src_file" "$APP_DIR/$rel"
done < <(find "$REPO_ROOT/src/server/builtin_plugins" -type f \( -name '*.json' -o -name '*.md' -o -name '*.sql' \) -print0)

# Stage all 6 bundled Office plugins (manifests, SKILL.md, page assets, and Linux service binaries)
if [[ -d "$REPO_ROOT/bundled_plugins" ]]; then
  mkdir -p "$APP_DIR/bundled_plugins"
  rsync -a --exclude='bin/' "$REPO_ROOT/bundled_plugins/" "$APP_DIR/bundled_plugins/"

  PLUGIN_BINS=(
    "db:db-server"
    "excel:excel-server"
    "word:word-server"
    "pdf:pdf-server"
    "ppt:ppt-server"
    "ppt:ppt-font-server"
  )
  for entry in "${PLUGIN_BINS[@]}"; do
    plugin="${entry%%:*}"
    bin_name="${entry#*:}"
    src_bin="${CARGO_TARGET_DIR:-$REPO_ROOT/office/target}/release/$bin_name"
    if [[ ! -f "$src_bin" ]]; then
      echo "ERROR: Expected plugin service binary not found: $src_bin" >&2
      exit 1
    fi
    mkdir -p "$APP_DIR/bundled_plugins/$plugin/bin"
    install -m 0755 "$src_bin" "$APP_DIR/bundled_plugins/$plugin/bin/$bin_name"
  done
fi

# In-process HermitCrab (`qa-hermitcrab`) is compiled directly into `quickagent-iced`
# when `--smart-search` is passed — bundle only its compact frozen weights!
if [[ "$ENABLE_SMART_SEARCH" == "1" && -d "$HC_MODELS_DIR" ]]; then
  step "Staging HermitCrab Smart-RAG weights (HCE1 + HCOM1)"
  mkdir -p "$APP_DIR/models/hermitcrab"
  shopt -s nullglob
  for wf in "$HC_MODELS_DIR"/*.hce1 "$HC_MODELS_DIR"/*.hcom1; do
    cp -p "$wf" "$APP_DIR/models/hermitcrab/$(basename "$wf")"
  done
  shopt -u nullglob
fi

# Stage Antigravity / MCP control bridge so portable users can connect out of the box
if [[ -f "$REPO_ROOT/scripts/quickagent_mcp.py" ]]; then
  mkdir -p "$APP_DIR/mcp"
  install -m 0755 "$REPO_ROOT/scripts/quickagent_mcp.py" "$APP_DIR/mcp/quickagent_mcp.py"
  if [[ -f "$REPO_ROOT/.agents/skills/quickagent-control/SKILL.md" ]]; then
    install -m 0644 "$REPO_ROOT/.agents/skills/quickagent-control/SKILL.md" "$APP_DIR/mcp/SKILL.md"
  fi
  if [[ -f "$REPO_ROOT/scripts/quickagent_mcp_README.md" ]]; then
    install -m 0644 "$REPO_ROOT/scripts/quickagent_mcp_README.md" "$APP_DIR/mcp/README.md"
  fi
fi

# Copy desktop icon if available
if [[ -f "$REPO_ROOT/desktop-iced/assets/icons/icon.png" ]]; then
  cp -p "$REPO_ROOT/desktop-iced/assets/icons/icon.png" "$APP_DIR/quickagent.png"
fi

# Stage optional FBNeo libretro arcade core if placed in `cores/` (or ~/.quickagent/cores/)
FBNEO_CORE_SRC=""
for cand in \
  "$REPO_ROOT/cores/linux-$ARCH/fbneo_libretro.so" \
  "$REPO_ROOT/cores/fbneo_libretro.so" \
  "${HOME:-}/.quickagent/cores/fbneo_libretro.so"; do
  # The repository fallback is x86-64 only; other architectures supply their own core.
  if [[ "$cand" == "$REPO_ROOT/cores/fbneo_libretro.so" && "$ARCH" != x86_64 ]]; then continue; fi
  if [[ -f "$cand" ]]; then
    FBNEO_CORE_SRC="$cand"
    break
  fi
done
if [[ -n "$FBNEO_CORE_SRC" ]]; then
  step "Staging FBNeo arcade core ($FBNEO_CORE_SRC)"
  mkdir -p "$APP_DIR/cores"
  install -m 0755 "$FBNEO_CORE_SRC" "$APP_DIR/cores/fbneo_libretro.so"
  install -m 0644 "$REPO_ROOT"/cores/{FBNeo-LICENSE.txt,MAME-LICENSE.txt,README.md} "$APP_DIR/cores/"
fi

# Portable launch wrapper
cat > "$APP_DIR/run-quickagent.sh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
export GROW_RESOURCES_DIR="$HERE"
if [[ -d "${HOME:-}/.local/bin" && ":${PATH:-}:" != *":${HOME}/.local/bin:"* ]]; then
  export PATH="${HOME}/.local/bin:${PATH:-/usr/local/bin:/usr/bin:/bin}"
fi
exec "$HERE/quickagent-iced" "$@"
EOF
chmod 0755 "$APP_DIR/run-quickagent.sh"

step "Creating portable directory & tar.gz archive"
PORTABLE_DIR="$OUT_DIR/QuickAgent-$VERSION-Linux-$ARCH-portable"
rm -rf "$PORTABLE_DIR"
cp -a "$APP_DIR" "$PORTABLE_DIR"
TAR_PATH="$OUT_DIR/QuickAgent-$VERSION-Linux-$ARCH-portable.tar.gz"
rm -f "$TAR_PATH"
tar -C "$STAGE_ROOT" -czf "$TAR_PATH" "QuickAgent-$VERSION-Linux-$ARCH"
echo "Portable dir ready: $PORTABLE_DIR"
echo "Portable tar.gz ready: $TAR_PATH"

if [[ "$SKIP_DEB" == "1" ]]; then
  step "Skipping Debian/Ubuntu .deb installer (--skip-deb)"
elif command -v dpkg-deb >/dev/null 2>&1; then
  step "Building Debian/Ubuntu .deb installer"
  DEB_ROOT="$STAGE_ROOT/deb"
  mkdir -p \
    "$DEB_ROOT/DEBIAN" \
    "$DEB_ROOT/opt/quickagent" \
    "$DEB_ROOT/usr/bin" \
    "$DEB_ROOT/usr/share/applications" \
    "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps"

  cp -a "$APP_DIR/." "$DEB_ROOT/opt/quickagent/"

  cat > "$DEB_ROOT/usr/bin/quickagent" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
export GROW_RESOURCES_DIR="/opt/quickagent"
if [[ -d "${HOME:-}/.local/bin" && ":${PATH:-}:" != *":${HOME}/.local/bin:"* ]]; then
  export PATH="${HOME}/.local/bin:${PATH:-/usr/local/bin:/usr/bin:/bin}"
fi
exec /opt/quickagent/quickagent-iced "$@"
EOF
  chmod 0755 "$DEB_ROOT/usr/bin/quickagent"

  if [[ -f "$REPO_ROOT/desktop-iced/assets/icons/icon.png" ]]; then
    install -m 0644 "$REPO_ROOT/desktop-iced/assets/icons/icon.png" \
      "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps/quickagent.png"
  fi

  cat > "$DEB_ROOT/usr/share/applications/quickagent.desktop" <<'EOF'
[Desktop Entry]
Name=QuickAgent
Comment=QuickAgent AI Coding & Office Studio Workbench
Exec=/usr/bin/quickagent %F
Icon=quickagent
Terminal=false
Type=Application
Categories=Development;Utility;Office;
StartupWMClass=quickagent-iced
EOF
  chmod 0644 "$DEB_ROOT/usr/share/applications/quickagent.desktop"

  INSTALLED_KB="$(du -sk "$DEB_ROOT/opt/quickagent" | awk '{print $1}')"
  cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: quickagent
Version: $VERSION
Section: devel
Priority: optional
Architecture: $DEB_ARCH
Installed-Size: $INSTALLED_KB
Maintainer: QuickAgent Team <dev@quickagent.local>
Description: QuickAgent native desktop workbench (iced) with embedded Agent kernel and 6 Office Studios
EOF
  chmod 0644 "$DEB_ROOT/DEBIAN/control"

  DEB_PATH="$OUT_DIR/quickagent_${VERSION}_${DEB_ARCH}.deb"
  rm -f "$DEB_PATH"
  dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DEB_PATH"
  echo "Debian installer ready: $DEB_PATH"
else
  echo "[WARN] dpkg-deb not found; skipped .deb generation."
fi

step "Done! Artifacts in: $OUT_DIR"
ls -lh "$OUT_DIR"/QuickAgent-"$VERSION"-Linux-* "$OUT_DIR"/quickagent_"$VERSION"_* 2>/dev/null || ls -lh "$OUT_DIR"
