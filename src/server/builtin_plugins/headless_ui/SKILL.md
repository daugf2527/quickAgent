---
name: headless-ui
description: Drive, inspect, interact with, and screenshot any desktop UI application implementing the `--headless-repl` JSONL protocol offscreen without spawning GUI windows.
---

# Headless UI Protocol Driver (`headless_ui`)

Use the `headless_ui` library whenever a desktop application implements the `--headless-repl` JSONL protocol (Iced, Slint, egui, Qt, Electron, GTK, or custom renderers). Never launch a real GUI window or take OS desktop screenshots when an offscreen headless runner is available.

## Typical Verification Flow

```js
// 1. Open (or reuse) an offscreen session.
//    If `.quickagent/headless-ui.json` exists, `binary` can be omitted.
headless_ui.open({ scale: 1.25, theme: "light", state: "right_preview_tabs" });

// 2. Inspect widget tree / locate clickable text before acting
const tree = headless_ui.dump_tree({ filter: "预览" });
const hits = headless_ui.find_text({ text: "设置" });

// 3. Run single or batched Playwright-like interactions
headless_ui.act({
  actions: [
    { op: "click_text", text: "设置" },
    { op: "wait", ms: 50 },
    { op: "theme", name: "dark" },
  ],
});

// 4. Capture screenshot (auto-registers a visual artifact for vision inspection)
const shot = headless_ui.screenshot({ crop: [0, 0, 420, 420], zoom: 2 });
// Inspect via `vision.analyze_images({ artifact_ids: [shot.artifact_id], question: "..." })`
// or `vision.view_image({ artifact_id: shot.artifact_id })`.

// 5. Close when done (also cleaned up automatically on idle/unmount/cancel)
headless_ui.close({});
```

## Project Auto-Configuration (`.quickagent/headless-ui.json`)

Any workspace can declare its default headless UI runner so callers can omit `binary`:

```json
{
  "binary": "desktop-iced/target/debug/quickagent-iced",
  "binary_windows": "desktop-iced/target/debug/quickagent-iced.exe",
  "repl_flag": "--headless-repl",
  "presets_flag": "--list-presets",
  "scale": 1.25,
  "backend": "wgpu"
}
```

## Implementing the `--headless-repl` JSONL Protocol in Any Desktop App

Any desktop framework can plug into `headless_ui` by supporting:

1. **Startup flag**: `--headless-repl` (optional standard flags: `--size WxH`, `--scale F`, `--backend NAME`, `--state NAME`, `--dock NAME`, `--theme NAME`, `--kernel-url URL`, `--settle-ms MS`).
2. **Ready handshake** on stdout (one JSON line):
   ```json
   {"ready": true, "backend": "wgpu", "size": [1420, 880], "scale": 1.25}
   ```
3. **Request / Response loop** (one JSON object per line on stdin → one JSON object per line on stdout):
   - Request: `{"op": "<action>", ...}`
   - Response: `{"ok": true, "result": ...}` or `{"ok": false, "error": "..."}`
   - Recommended ops: `state`, `dock`, `theme`, `modal`, `resize`, `scale`, `move`, `click`, `click_text`, `scroll`, `type`, `key`, `wait`, `dump_tree`, `find_text`, `screenshot`, `info`, `quit`.
4. **Optional presets query**: `--list-presets` prints a JSON array of preset names to stdout and exits `0`.
