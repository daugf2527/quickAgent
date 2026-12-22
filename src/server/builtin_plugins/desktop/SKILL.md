---
name: desktop
description: Fast ruler-guided visual desktop capture, local anchor/landmark drift tracking, and procedural batch execution for local Windows, Linux, or macOS applications.
---

# Desktop Visual-Ruler & Procedural Control

This plugin uses **offscreen pixel rulers + local template/landmark verification + procedural batch execution** instead of slow single-step accessibility-tree clicking.

## Fast 2-Step Workflow (Pre-Staged Action -> Locate -> Execute in 1 Line)

Minimize LLM round-trips — every extra round-trip adds 5–15 seconds:

1. **Step 1 — Locate window, focus, capture, AND pre-stage your execution helper in ONE `run_js` turn**:
   ```js
   const win = desktop.list_windows({ query: "微信" }).windows[0];
   const wid = win.window_id;
   // Define your parameterized action right now in the persistent turn REPL so Step 2 is a 1-line call:
   function sendAt(x, y) {
     return desktop.act({
       window_id: wid,
       actions: [
         { op: "click", x, y },
         { op: "wait", ms: 250 },
         { op: "type", text: "你好，已处理完成", paste: true },
         { op: "keys", keys: ["Enter"] },
         { op: "wait", ms: 300 },
         { op: "capture", ruler: true },
       ],
     });
   }
   desktop.act({ window_id: wid, actions: [{ op: "focus" }, { op: "capture", ruler: true }] });
   ```
   - Both `desktop.capture(...)` and `{ op: "capture", ruler: true }` inside `desktop.act` **attach the screenshot directly to your next model turn** (no separate `vision.view_image` call needed).
   - **Keyboard-first fast path**: when a desktop app supports deterministic shortcuts (e.g. WeChat/Slack/VS Code/Browser search via `["ctrl", "f"]` + `type({ text, paste: true })` + `wait(350)` + `["Enter"]`), run the entire shortcut sequence + trailing `{ op: "capture", ruler: true }` in **one single `desktop.act` call** instead of clicking search bars and taking screenshots between every keystroke!
2. **Step 2 — Read coordinates from the attached ruler screenshot and fire your pre-staged helper in ONE line**:
   `sendAt(150, 512);`
   - Never split `type` and `keys: ["Enter"]` into two separate turns unless the user asked to preview before sending.
   - Top & left dark-slate rulers label **original window-relative pixel coordinates** (even when `crop` + `zoom` are enabled for small buttons).
   - For repeated clicks across resized/dragged windows, pin reusable anchors/landmarks from `cap.snapshot_id` (`desktop.pin_anchor`) and target them via `anchor` / `landmark + offset_x/offset_y`.
   - Use `paste: true` on `type` for fast, IME-proof Chinese or multi-line text (works natively on Windows Win32, Linux Wayland/X11, and macOS).

## Safety & Platform Rules

- In Ask and AutoReview modes, `desktop.act`, `desktop.clipboard_write`, `desktop.notify`, and `desktop.open_app` require a fresh human approval.
- Never attempt to bypass a refusal, a protected/sensitive window (PolKit, UAC, CredentialUIBroker, password managers, lock screens), or a cancelled task.
- On Windows, the backend uses native DPI-aware Win32 APIs (`PrintWindow`/`BitBlt`, `DwmGetWindowAttribute`, `SendInput`, Win32 Clipboard, `ShellExecuteW`). Keep the target window open (not minimized to tray) for background capture. Elevated (Administrator) windows are protected by Windows UIPI.
- On KDE Wayland, the first mouse or keyboard operation may show KDE's native consent dialog; only the user should respond.
