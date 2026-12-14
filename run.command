#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH"
available_kb=$(df -Pk . | awk 'NR == 2 {print $4}')
if (( available_kb < 20 * 1024 * 1024 )); then
    echo "QuickAgent requires 20 GiB of free space before building." >&2
    exit 1
fi

exec cargo run --manifest-path desktop-iced/Cargo.toml --bin quickagent-iced -- "$@"
