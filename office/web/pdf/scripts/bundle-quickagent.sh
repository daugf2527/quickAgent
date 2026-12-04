#!/usr/bin/env bash
set -euo pipefail
root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
default_parent=/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins
parent="${QUICKAGENT_BUNDLED_PLUGINS_DIR:-$default_parent}"
cd -- "$root"
mkdir -p -- "$parent"
parent="$(cd -- "$parent" && pwd)"
dest="$parent/pdf"
if [[ -L "$dest" || ( -e "$dest" && ! -d "$dest" ) ]]; then
  printf "Refusing to replace non-directory PDF plugin: %s
" "$dest" >&2
  exit 1
fi
npm run build -w pdf-studio -- --logLevel warn
CARGO_TARGET_DIR="$root/rust-pdf/target" cargo build --locked --release --manifest-path rust-pdf/Cargo.toml
CARGO_TARGET_DIR="$root/rust-iced/target" cargo build --locked --release --manifest-path rust-iced/Cargo.toml --bin pdf-iced
stage="$(mktemp -d "$parent/.pdf-stage.XXXXXXXX")"
backup=""
cleanup() {
  if [[ -n "$backup" && -d "$backup/pdf" && ! -e "$dest" ]]; then mv -T -- "$backup/pdf" "$dest"; fi
  if [[ -n "$backup" ]]; then rm -rf -- "$backup"; fi
  if [[ -n "$stage" ]]; then rm -rf -- "$stage"; fi
}
trap cleanup EXIT
trap "exit 130" INT
trap "exit 143" TERM
chmod 755 "$stage"
mkdir -- "$stage/bin" "$stage/page"
cp -R -- packages/pdf-studio/dist/. "$stage/page/"
install -m 755 -- rust-pdf/target/release/pdf-server "$stage/bin/pdf-server"
install -m 755 -- rust-iced/target/release/pdf-iced "$stage/bin/pdf-iced"
install -m 644 -- scripts/quickagent/SKILL.md "$stage/SKILL.md"
node scripts/quickagent/manifest.mjs "$stage/plugin.json"
node scripts/quickagent/verify-bundle.mjs "$stage"
if [[ -d "$dest" ]]; then
  backup="$(mktemp -d "$parent/.pdf-old.XXXXXXXX")"
  mv -T -- "$dest" "$backup/pdf"
fi
mv -T -- "$stage" "$dest"
stage=""
printf "Bundled PDF plugin: %s
" "$dest"
