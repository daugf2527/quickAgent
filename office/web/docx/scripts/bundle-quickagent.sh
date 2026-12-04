#!/usr/bin/env bash
set -euo pipefail

if [[ $# -gt 1 ]]; then
  printf 'Usage: %s [target-directory]\n' "$0" >&2
  exit 2
fi
if [[ ${1:-} == --help || ${1:-} == -h ]]; then
  printf 'Usage: %s [target-directory]\n' "$0"
  exit 0
fi

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
target=${1:-/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/word}
while [[ $target == */ && $target != / ]]; do target=${target%/}; done
name=$(basename -- "$target")
case "$name" in
  /|.|..) printf 'Invalid plugin target: %s\n' "$target" >&2; exit 2;;
esac
parent=$(dirname -- "$target")
mkdir -p -- "$parent"
parent=$(cd -- "$parent" && pwd -P)
target="$parent/$name"

check_target() {
  if [[ -L $target ]]; then
    printf 'Refusing to replace a symbolic link: %s\n' "$target" >&2
    return 1
  fi
  if [[ -e $target ]]; then
    if [[ ! -d $target ]]; then
      printf 'Plugin target is not a directory: %s\n' "$target" >&2
      return 1
    fi
    # Never replace an unrelated non-empty directory.
    node --input-type=module -e '
      import { readFileSync, readdirSync } from "node:fs";
      import { join } from "node:path";
      const [target] = process.argv.slice(1);
      if (readdirSync(target).length === 0) process.exit(0);
      try {
        const manifest = JSON.parse(readFileSync(join(target, "plugin.json"), "utf8"));
        if (manifest.id === "word") process.exit(0);
      } catch {}
      console.error("Refusing to replace an unrelated directory: " + target);
      process.exit(1);
    ' "$target"
  fi
}
check_target

cd -- "$repo"
npm run build:word
cargo build --release --locked --manifest-path rust-docx/Cargo.toml --target-dir "$repo/rust-docx/target" --bin rust-docx
cargo build --release --locked --manifest-path rust-iced/Cargo.toml --target-dir "$repo/rust-iced/target" --bin word-iced

# Put the entire validated payload on the target filesystem before any rename.
stage=$(mktemp -d "$parent/.word-bundle.XXXXXXXX")
cleanup() {
  local rc=$?
  if [[ -e $stage/previous && ! -e $target && ! -L $target ]]; then
    if ! mv -T -- "$stage/previous" "$target"; then
      printf 'Could not restore the previous bundle, left at %s\n' "$stage/previous" >&2
      return "$rc"
    fi
  fi
  rm -rf -- "$stage"
  return "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
payload="$stage/payload"
install -d -m 0755 "$payload" "$payload/page" "$payload/bin"
cp -R -- packages/word-editor/dist/. "$payload/page/"
install -m 0755 rust-docx/target/release/rust-docx "$payload/bin/word-server"
install -m 0755 rust-iced/target/release/word-iced "$payload/bin/word-iced"
install -m 0644 scripts/quickagent/SKILL.md "$payload/SKILL.md"
node scripts/quickagent/manifest.mjs "$payload"

check_target
if [[ -d $target ]]; then mv -T -- "$target" "$stage/previous"; fi
mv -T -- "$payload" "$target"
printf 'QuickAgent Word bundle: %s\n' "$target"
