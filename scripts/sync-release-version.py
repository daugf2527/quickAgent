#!/usr/bin/env python3
"""Synchronize release version across Cargo manifests before building release binaries.

Ensures `CURRENT_APP_VERSION` compiled into `quickagent-iced` always matches
the GitHub Release tag so the in-app self-updater never loops.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

MANIFESTS = (
    "Cargo.toml",
    "desktop-iced/Cargo.toml",
    "desktop-iced/crates/qa-iced-kernel/Cargo.toml",
)


def main() -> int:
    if len(sys.argv) != 2:
        raise SystemExit("Usage: sync-release-version.py <version>")
    version = sys.argv[1].strip().lstrip("vV")
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", version):
        raise SystemExit(f"Invalid semantic version: {version!r}")

    root = Path(__file__).resolve().parent.parent
    pattern = re.compile(r'^(version\s*=\s*)"[^"]+"', re.MULTILINE)
    for rel in MANIFESTS:
        path = root / rel
        text = path.read_text(encoding="utf-8")
        new_text, count = pattern.subn(rf'\1"{version}"', text, count=1)
        if count != 1:
            raise SystemExit(f"Failed to update version field in {rel}")
        path.write_text(new_text, encoding="utf-8")
        print(f"Synced {rel} -> {version}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
