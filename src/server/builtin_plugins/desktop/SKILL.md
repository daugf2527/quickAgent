---
name: desktop
description: Fast ruler-guided visual desktop capture, local anchor/landmark drift tracking, and procedural batch execution for local Windows, Linux, or macOS applications.
---

# Desktop Visual-Ruler & Procedural Control

This plugin uses **offscreen pixel rulers + local template/landmark verification + procedural batch execution** instead of slow single-step accessibility-tree clicking.

## Recommended Workflow (1 Vision Call -> Procedural Local Execution)

1. **Find the target window**:
   `const win = desktop.list_windows({ query: "微信" }).windows[0];`
2. **Capture with precision rulers** (background-safe; no need to bring the window to front first):
   `const cap = desktop.capture({ window_id: win.window_id });`
   The screenshot is **attached directly to your next model turn** so you can inspect the pixels and read coordinates immediately without calling a separate vision tool (or pass any saved ID to `vision.view_image({ artifact_id })` to re-inspect).
   - Top & left dark-slate rulers label **original window-relative pixel coordinates** (even when `crop` + `zoom` are enabled for small buttons).
   - For tiny or dense icons, refine in one step with `desktop.capture({ window_id: win.window_id, crop: [x-120, y-120, 240, 240], zoom: 2 })`.
3. **Pin reusable anchors or nearby landmarks** (sliced free from `cap.snapshot_id` — zero extra screenshot):
   - For a visually distinct button (e.g. Send button): `desktop.pin_anchor({ snapshot_id: cap.snapshot_id, name: "send_btn", x: 820, y: 610 })`
   - For a blank/dynamic target (e.g. empty chat input box): pin the **nearest distinctive fixed icon** (e.g. emoji/scissors toolbar icon) as a `landmark`, then target it with `offset_x` / `offset_y`.
4. **Execute a fast procedural batch in one `desktop.act` call**:
   ```js
   desktop.act({
     window_id: win.window_id,
     restore_cursor: true,
     actions: [
       { op: "click", landmark: "emoji_icon", offset_x: 0, offset_y: 45 },
       { op: "type", text: "你好，已处理完成", paste: true },
       { op: "click", anchor: "send_btn" },
       { op: "wait_change", rect: [280, 100, 560, 460], timeout_ms: 2500 },
     ],
   });
   ```
   - **Drag-safe & resize-safe**: `desktop.act` re-reads live window geometry right before clicking and runs fast local RGB/luma template matching against pinned `anchor`/`landmark` (or on-the-fly `verify_snapshot`) to auto-correct `(dx, dy)` drift in milliseconds.
   - **Fail-safe**: If a button is obscured, closed, or changed below `min_score`, `desktop.act` stops immediately and returns `failure_artifact_id` + `failure_snapshot_id` so you can inspect and recover safely.
   - Use `paste: true` on `type` for fast, IME-proof Chinese or multi-line text.

## Safety & Platform Rules

- In Ask and AutoReview modes, `desktop.act`, `desktop.clipboard_write`, `desktop.notify`, and `desktop.open_app` require a fresh human approval.
- Never attempt to bypass a refusal, a protected/sensitive window (PolKit, UAC, CredentialUIBroker, password managers, lock screens), or a cancelled task.
- On Windows, the backend uses native DPI-aware Win32 APIs (`PrintWindow`/`BitBlt`, `DwmGetWindowAttribute`, `SendInput`, Win32 Clipboard, `ShellExecuteW`). Keep the target window open (not minimized to tray) for background capture. Elevated (Administrator) windows are protected by Windows UIPI.
- On KDE Wayland, the first mouse or keyboard operation may show KDE's native consent dialog; only the user should respond.
