---
name: nes
description: Control the built-in pure-Rust NES/Famicom/GBA/Arcade retro console (load demo or local cartridge, capture native screenshots, read RAM, step frames, record frame-aligned training traces, save/load states, or join as 2P AI co-op player).
---

# NES Retro Console (`nes__*`)

- Use `nes__status` to inspect loaded cartridge, frame count, and connected 1P/2P peers (including mobile WebSocket controllers at `/agent/nes/pad`).
- Use `nes__capture` to capture a native pre-filter screenshot (unaffected by xBRZ 4x / NTSC filters) as a visual artifact for direct inspection.
- Use `nes__read_ram` to inspect read-only NES WRAM or Arcade System RAM (`offset`, `len`, `format: "hex" | "base64" | "bytes"`).
- Use `nes__load_demo` to boot the built-in 2-player 6502 demo cartridge, or `nes__load_rom` to load a user's local `.nes` / `.zip` file.
- Use `nes__press` to act as a 1P–4P co-op player (`buttons: ["right", "a"]` or raw `mask: u16`, `player: 1..4`, `frames: 1..240`).
- Use `nes__step_frames` to deterministically advance frames (`frames`, or per-frame `masks` via headless fast stepping).
- Use `nes__record` (`op: "start" | "stop" | "status"`) to record frame-aligned `.qarec` training traces (`(frame_count, 1P..4P masks, downsampled pixels, RAM)`).
- Use `nes__video_record` (`op: "start" | "stop" | "status" | "list"`) to record pure-Rust H.264+AAC `.mp4` screen videos (downloadable via `GET /agent/nes/recordings/{file_name}`).
- Use `nes__save_state` (`op: "save" | "load"`, `slot: 0..3`) for instant save states, and `nes__set_options` for pause/reset/mute/CRT filter/speed.
