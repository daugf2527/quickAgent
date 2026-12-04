#!/usr/bin/env bash
set -euo pipefail

# Build and bundle all 6 Office / workbench plugins (word, markdown, excel, db,
# pdf, ppt) from the unified in-repo `office/` workspace into `bundled_plugins/`
# on Linux and macOS.
#
# Usage:
#   scripts/bundle-all-plugins.sh [--only word,markdown,excel,db,pdf,ppt] [--rust-only]

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OFFICE_ROOT="$REPO_ROOT/office"
OFFICE_MANIFEST="$OFFICE_ROOT/Cargo.toml"
OFFICE_RELEASE="$OFFICE_ROOT/target/release"
OFFICE_WEB="$OFFICE_ROOT/web"
BUNDLED_ROOT="$REPO_ROOT/bundled_plugins"

ONLY="word,markdown,excel,db,pdf,ppt"
RUST_ONLY=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --only)
      ONLY="${2:-}"
      shift 2
      ;;
    --rust-only)
      RUST_ONLY=1
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--only word,markdown,excel,db,pdf,ppt] [--rust-only]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

should_build() {
  local target="$1"
  [[ ",$ONLY," == *",$target,"* ]]
}

mkdir -p "$BUNDLED_ROOT"

# 1. Build all selected Rust server + native Iced studio binaries in ONE workspace pass
CARGO_BINS=()
if should_build word;     then CARGO_BINS+=(--bin word-server --bin word-iced); fi
if should_build markdown; then CARGO_BINS+=(--bin markdown-iced); fi
if should_build excel;    then CARGO_BINS+=(--bin excel-server --bin excel-iced); fi
if should_build db;       then CARGO_BINS+=(--bin db-server --bin db-iced); fi
if should_build pdf;      then CARGO_BINS+=(--bin pdf-server --bin pdf-iced); fi
if should_build ppt;      then CARGO_BINS+=(--bin ppt-font-server --bin ppt-iced); fi

if [[ ${#CARGO_BINS[@]} -gt 0 ]]; then
  echo "==> Building unified office workspace binaries: ${CARGO_BINS[*]}"
  cargo build --release --locked --manifest-path "$OFFICE_MANIFEST" "${CARGO_BINS[@]}"
fi

# 2. Word & Markdown
if should_build word || should_build markdown; then
  DOCX_WEB="$OFFICE_WEB/docx"
  if [[ $RUST_ONLY -eq 0 ]]; then
    if [[ ! -d "$DOCX_WEB/node_modules" ]]; then
      (cd "$DOCX_WEB" && npm ci --no-audit --no-fund)
    fi
    if should_build word;     then (cd "$DOCX_WEB" && npm run build:word); fi
    if should_build markdown; then (cd "$DOCX_WEB" && npm run build:md); fi
  fi

  if should_build word; then
    OUT="$BUNDLED_ROOT/word"
    if [[ $RUST_ONLY -eq 0 ]]; then
      rm -rf "$OUT"
      mkdir -p "$OUT/page" "$OUT/bin"
      cp -R "$DOCX_WEB/packages/word-editor/dist/." "$OUT/page/"
    else
      mkdir -p "$OUT/bin"
    fi
    install -m 0755 "$OFFICE_RELEASE/word-server" "$OUT/bin/word-server"
    install -m 0755 "$OFFICE_RELEASE/word-iced" "$OUT/bin/word-iced"
    cp "$DOCX_WEB/scripts/quickagent/SKILL.md" "$OUT/SKILL.md"
    if [[ $RUST_ONLY -eq 0 ]]; then
      (cd "$DOCX_WEB" && node scripts/quickagent/manifest.mjs "$OUT")
    fi
  fi

  if should_build markdown; then
    OUT="$BUNDLED_ROOT/markdown"
    if [[ $RUST_ONLY -eq 0 ]]; then
      rm -rf "$OUT"
      mkdir -p "$OUT/page" "$OUT/bin"
      cp -R "$DOCX_WEB/packages/markdown-editor/dist/." "$OUT/page/"
    else
      mkdir -p "$OUT/bin"
    fi
    install -m 0755 "$OFFICE_RELEASE/markdown-iced" "$OUT/bin/markdown-iced"
    cp "$DOCX_WEB/scripts/quickagent/markdown-SKILL.md" "$OUT/SKILL.md"
    if [[ $RUST_ONLY -eq 0 ]]; then
      (cd "$DOCX_WEB" && node scripts/quickagent/markdown-manifest.mjs "$OUT")
    fi
  fi
fi

# 3. Excel & DB
if should_build excel || should_build db; then
  EXCEL_WEB="$OFFICE_WEB/excel"
  if [[ $RUST_ONLY -eq 0 ]]; then
    if [[ ! -d "$EXCEL_WEB/node_modules" ]]; then
      (cd "$EXCEL_WEB" && npm ci --no-audit --no-fund)
    fi
    if should_build excel; then (cd "$EXCEL_WEB" && npm run build); fi
    if should_build db;    then (cd "$EXCEL_WEB" && npm run build --workspace db-studio); fi
  fi

  if should_build excel; then
    OUT="$BUNDLED_ROOT/excel"
    if [[ $RUST_ONLY -eq 0 ]]; then
      rm -rf "$OUT"
      mkdir -p "$OUT/page" "$OUT/bin"
      cp -R "$EXCEL_WEB/packages/excel-studio/dist/." "$OUT/page/"
    else
      mkdir -p "$OUT/bin"
    fi
    install -m 0755 "$OFFICE_RELEASE/excel-server" "$OUT/bin/excel-server"
    install -m 0755 "$OFFICE_RELEASE/excel-iced" "$OUT/bin/excel-iced"
    cp "$EXCEL_WEB/scripts/quickagent/SKILL.md" "$OUT/SKILL.md"
    (cd "$EXCEL_WEB" && node scripts/quickagent/manifest.mjs "$OUT/plugin.json")
  fi

  if should_build db; then
    OUT="$BUNDLED_ROOT/db"
    if [[ $RUST_ONLY -eq 0 ]]; then
      rm -rf "$OUT"
      mkdir -p "$OUT/page" "$OUT/bin"
      cp -R "$EXCEL_WEB/packages/db-studio/dist/." "$OUT/page/"
    else
      mkdir -p "$OUT/bin"
    fi
    install -m 0755 "$OFFICE_RELEASE/db-server" "$OUT/bin/db-server"
    install -m 0755 "$OFFICE_RELEASE/db-iced" "$OUT/bin/db-iced"
    cp "$EXCEL_WEB/scripts/quickagent-db/SKILL.md" "$OUT/SKILL.md"
    (cd "$EXCEL_WEB" && node scripts/quickagent-db/manifest.mjs "$OUT/plugin.json")
  fi
fi

# 4. PDF
if should_build pdf; then
  PDF_WEB="$OFFICE_WEB/pdf"
  OUT="$BUNDLED_ROOT/pdf"
  if [[ $RUST_ONLY -eq 0 ]]; then
    if [[ ! -d "$PDF_WEB/node_modules" ]]; then
      (cd "$PDF_WEB" && npm ci --no-audit --no-fund)
    fi
    (cd "$PDF_WEB" && npm run build -w pdf-studio)
    rm -rf "$OUT"
    mkdir -p "$OUT/page" "$OUT/bin"
    cp -R "$PDF_WEB/packages/pdf-studio/dist/." "$OUT/page/"
  else
    mkdir -p "$OUT/bin"
  fi
  install -m 0755 "$OFFICE_RELEASE/pdf-server" "$OUT/bin/pdf-server"
  install -m 0755 "$OFFICE_RELEASE/pdf-iced" "$OUT/bin/pdf-iced"
  cp "$PDF_WEB/scripts/quickagent/SKILL.md" "$OUT/SKILL.md"
  (cd "$PDF_WEB" && node scripts/quickagent/manifest.mjs "$OUT/plugin.json")
fi

# 5. PPT
if should_build ppt; then
  if [[ $RUST_ONLY -eq 0 ]]; then
    "$REPO_ROOT/scripts/bundle-ppt.sh" "$OFFICE_WEB/ppt" --skip-rust-build
  else
    mkdir -p "$BUNDLED_ROOT/ppt/bin"
  fi
  install -m 0755 "$OFFICE_RELEASE/ppt-font-server" "$BUNDLED_ROOT/ppt/bin/ppt-font-server"
  install -m 0755 "$OFFICE_RELEASE/ppt-iced" "$BUNDLED_ROOT/ppt/bin/ppt-iced"
fi

echo ""
echo "==> Summary of bundled_plugins:"
for dir in "$BUNDLED_ROOT"/*/; do
  [[ -d "$dir" ]] || continue
  name="$(basename "$dir")"
  has_manifest="false"
  [[ -f "$dir/plugin.json" ]] && has_manifest="true"
  bins="$(ls "$dir/bin" 2>/dev/null | tr '\n' ',' | sed 's/,$//')"
  printf "  - %-10s manifest=%-5s bins=[%s]\n" "$name" "$has_manifest" "$bins"
done
