---
name: self-verify-iced
description: Render, interact with, and visually verify desktop-iced changes offscreen using the built-in zero-window headless runner (`--headless` / `--headless-repl`) without opening desktop windows or touching the live QuickAgent database.
---

# Self-Verify `desktop-iced` with Built-In Headless Offscreen Rendering

When modifying `desktop-iced/`, use the built-in headless renderer instead of launching a live GUI window or guessing layout coordinates. It drives the real `QuickAgentApp` offscreen via `iced::advanced::renderer::Headless` (`wgpu` GPU with automatic `tiny-skia` CPU fallback) + `iced_runtime::UserInterface`.

## Preferred Method: `headless_ui` Protocol Tool Methods (QuickAgent Built-In Plugin)

This repository pre-configures `.quickagent/headless-ui.json`, so after building `desktop-iced`, call the typed `headless_ui.*` tool methods directly (no shell quoting or manual REPL piping required; child processes are cleaned up automatically and screenshots auto-register `artifact_id` for `vision.analyze_images` / `vision.view_image`):

```js
// 1. Open or reuse the offscreen session (binary auto-resolved from .quickagent/headless-ui.json)
headless_ui.open({ state: "right_preview_tabs", theme: "light", scale: 1.25 });

// 2. Inspect widget bounds / click targets before acting
headless_ui.dump_tree({ filter: "right_panel" });
headless_ui.find_text({ text: "设置" });

// 3. Run multi-step interactions + capture screenshots (auto-registers artifact_id)
const res = headless_ui.act({
  actions: [
    { op: "click_text", text: "设置" },
    { op: "theme", name: "dark" },
    { op: "screenshot", crop: [0, 0, 420, 420], zoom: 2 },
  ],
});
// Inspect res.results[2].artifact_id with vision.analyze_images / vision.view_image.

// 4. Close when finished
headless_ui.close({});
```

For live backend verification, pass `kernel_url: "http://127.0.0.1:<port>"` to `headless_ui.open` pointing at an `--isolated` QuickAgent server.

## Direct CLI Workflow (Fallback Outside QuickAgent Runtime)

1. **Build and run unit tests**:
   ```bash
   cargo test --offline --manifest-path desktop-iced/Cargo.toml
   cargo build --offline --manifest-path desktop-iced/Cargo.toml
   ```

2. **One-shot headless screenshot + widget tree inspection** (zero window popup, <1–2s):
   ```bash
   # Windows
   .\desktop-iced\target\debug\quickagent-iced.exe --headless --state right_preview_tabs --theme light --scale 1.25 --out target/iced-shot.png --dump-tree --tree-filter right_panel

   # Linux / macOS
   ./desktop-iced/target/debug/quickagent-iced --headless --state right_preview_tabs --theme dark --scale 2.0 --out target/iced-shot-dark.png
   ```
   - List all 50+ built-in UI state presets:
     ```bash
     quickagent-iced --list-presets
     ```
   - Inspect fine font/alignment details with built-in crop & pixel zoom (`--crop x,y,w,h --zoom 2`):
     ```bash
     quickagent-iced --headless --state tool_json_and_table --crop 48,0,360,360 --zoom 2 --out target/sidebar-2x.png
     ```
   - Force software rendering on GPU-less CI / SSH machines with `--backend tiny-skia`.

3. **Multi-step Playwright-like interactive script (`--script actions.json`)**:
   Write a JSON array (or JSONL) of actions to click buttons by text, hover, scroll, type, switch themes/docks, dump widget coordinates, and capture multiple screenshots in one run:
   ```json
   [
     { "op": "state", "name": "composer_multiline" },
     { "op": "screenshot", "out": "target/step1-light.png" },
     { "op": "click_text", "text": "模型设置" },
     { "op": "dump_tree", "filter": "模型" },
     { "op": "theme", "name": "dark" },
     { "op": "screenshot", "out": "target/step2-dark.png" }
   ]
   ```
   Run it:
   ```bash
   quickagent-iced --headless --scale 1.25 --script target/verify.json
   ```

4. **Interactive persistent session (`--headless-repl`)**:
   Start `quickagent-iced --headless-repl --scale 1.25`, send one JSON action per line on stdin, and read one JSON response per line on stdout (supports `state`, `dock`, `theme`, `modal`, `resize`, `scale`, `move`, `click`, `click_text`, `scroll`, `type`, `key`, `wait`, `dump_tree`, `find_text`, `screenshot`, `info`, `quit`).

5. **Optional live backend verification**:
   Pair with `self-verify` (`--isolated` QuickAgent server) by passing `--kernel-url http://127.0.0.1:<port>` so headless `desktop-iced` binds strictly to the isolated kernel without touching live desktop data.

6. **Visual inspection**:
   Inspect every generated PNG via `read_file` / `vision.analyze_images` before claiming a visual or layout fix is complete. Check both light (`light`/`paper`) and dark (`dark`) themes, clipping, overflow, and crispness.
   - **Multi-DPI & GPU backend check**: Do NOT rely solely on `--scale 1.25` or `--backend tiny-skia`. For icons, thin strokes, anti-aliasing, or color/fringe bugs, always verify with the real GPU backend (`wgpu`) at **both `--scale 1.0` and `--scale 1.25`** (100% DPI exposes subpixel-centered stroke alignment and `iced_wgpu` premultiplied-alpha blending issues that 1.25x or `tiny-skia` can hide).
   - **Test the live widget path**: Unit tests must cover the exact rendering path used by the widget (not a separate helper rasterizer that bypasses `iced::widget::svg` or GPU blending).
