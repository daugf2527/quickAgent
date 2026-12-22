---
name: desktop
description: Fast ruler-guided visual desktop capture, local anchor/landmark drift tracking, and procedural batch execution for local Windows, Linux, or macOS applications.
---

# Desktop Visual-Ruler & Procedural Control

This plugin uses **offscreen pixel rulers + local template/landmark verification + procedural batch execution** instead of slow single-step accessibility-tree clicking.

## Fast General-Purpose Workflow (Discover+Capture -> Batch Execute -> Verify)

Minimize LLM round-trips across any desktop application (chat apps, browsers, IDEs, office tools, dialogs) — every extra image turn costs 5–40 seconds of model latency:

1. **Step 1 — Discover window, focus, capture, and optionally pre-stage a helper in ONE `run_js` turn**:
   ```js
   const win = desktop.list_windows({ query: "<app title or keyword>" }).windows[0];
   const wid = win.window_id;
   // Optional: pre-stage a parameterized multi-step helper in the persistent turn REPL
   // so Step 2 fires the entire sequence in one short line once coordinates are read.
   function applyAt(targetX, targetY, inputX, inputY, text) {
     return desktop.act({
       window_id: wid,
       actions: [
         { op: "click", x: targetX, y: targetY },
         { op: "wait", ms: 250 },
         { op: "click", x: inputX, y: inputY },
         { op: "type", text, paste: true },
         { op: "keys", keys: ["Enter"] },
         { op: "wait", ms: 300 },
         { op: "capture", ruler: true },
       ],
     });
   }
   desktop.act({ window_id: wid, actions: [{ op: "focus" }, { op: "capture", ruler: true }] });
   ```
   - Never spend a separate turn only calling `desktop.list_windows`.
   - Both `desktop.capture(...)` and `{ op: "capture", ruler: true }` inside `desktop.act` **attach the screenshot directly to your next model turn** (no separate `vision.view_image` call needed).
2. **Step 2 — Batch the entire known sequence into ONE `desktop.act` call**:
   - Once all relevant targets (or deterministic keyboard shortcuts such as `["ctrl", "f"]`, `Tab`, `Enter`, `Escape`) are visible/known, execute the **complete sequence** (select → focus field → paste/type → confirm/submit → trailing `{ op: "capture", ruler: true }`) in a single `desktop.act` call.
   - Do **not** pause between clicking an item, typing text, and pressing Enter/submit just to take intermediate screenshots, unless the next UI element only appears dynamically after an action or the user asked to review before committing.
   - Top & left dark-slate rulers label **original window-relative pixel coordinates** (even when `crop` + `zoom` are enabled for small buttons).
   - For repeated clicks across resized/dragged windows, pin reusable anchors/landmarks from `snapshot_id` (`desktop.pin_anchor`) and target them via `anchor` / `landmark + offset_x/offset_y`.
   - Use `paste: true` on `type` for fast, IME-proof Unicode or multi-line text (uses native clipboard APIs on Windows, Linux, and macOS).

## Safety & Platform Rules

- In Ask and AutoReview modes, `desktop.act`, `desktop.clipboard_write`, `desktop.notify`, and `desktop.open_app` require a fresh human approval.
- Never attempt to bypass a refusal, a protected/sensitive window (PolKit, UAC, CredentialUIBroker, password managers, lock screens), or a cancelled task.
- On Windows, the backend uses native DPI-aware Win32 APIs (`PrintWindow`/`BitBlt`, `DwmGetWindowAttribute`, `SendInput`, Win32 Clipboard, `ShellExecuteW`). Keep the target window open (not minimized to tray) for background capture. Elevated (Administrator) windows are protected by Windows UIPI.
- On KDE Wayland, the first mouse or keyboard operation may show KDE's native consent dialog; only the user should respond.
