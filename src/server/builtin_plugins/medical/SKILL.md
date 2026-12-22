---
name: medical
description: Control QuickAgent's pure-Rust Medical Workbench (医学工作台) for AI-assisted DICOM viewing, windowing, longitudinal comparison, quantitative HU/mm measurements, and PHI de-identification.
---

# Medical Workbench (医学工作台)

> **定位声明**：医学工作台用于 **辅助阅片**（自动排片、调窗、找层、定量测量、前后对比、隐私脱敏与结构化所见整理），**不替代临床医生的最终诊断决策**。

## 标准辅助阅片流程

1. **打开与总览**：
   - 使用 `medical__open_study` 打开本地 `.dcm` / 病例目录（或 `demo: true` 载入双期胸部 CT 体模演示）；
   - 调用 `medical__get_state` 确认序列列表（如 `S01` 当前薄层、`S02` 历史复查）、层数、像素间距（mm）与默认窗位。
2. **多视口对比与同步**：
   - 存在历史复查或多序列时，调用 `medical__set_layout({ layout: "1x2", sync_scroll: true })` 并用 `medical__load_series` 绑定到 `viewport: 0` / `viewport: 1`。
3. **高效看图（避免逐层盲猜）**：
   - 先用 `medical__capture_viewport({ mode: "slices" })` 一次浏览关键层拼图定位可疑区域；
   - 定位到目标层后用 `medical__goto_slice` 精确定位，再用 `medical__capture_viewport({ mode: "windows" })` 同时核对 **肺窗 / 纵隔窗 / 骨窗 / 当前窗**，确认是否含钙化或软组织成分。
4. **三维重建（MPR / 厚层投影 / 3D 容积渲染）**：
   - 调用 `medical__set_mpr({ quad_mpr_3d: true })` 一键切到经典放射科 2×2 四联视图（轴位 + 冠位 + 矢位 + 3D 容积渲染）并开启三维十字线联动；
   - 使用 `medical__set_slab({ slab_mode: "mip", slab_thickness_mm: 15 })` 突出肺血管/结节，或 `minip` 突出支气管树；
   - 使用 `medical__set_3d({ preset: "bone" | "thorax" | "vessels" | "airways" | "soft_tissue" | "skin", yaw_deg, pitch_deg, clip })` 旋转 3D 视角或用前壁裁剪面（`clip: 0.35`）切开胸廓观察内部，并用 `medical__capture_viewport({ mode: "layout" })` 直看四联图。
5. **精准定量与标注**：
   - 使用 `medical__probe_hu` 测单点真实 HU；
   - 使用 `medical__measure` 在界面上实时绘制 `ruler`（毫米长度）、`recist`（长短径）、`roi_ellipse` / `roi_polygon`（面积 mm² + Mean/Min/Max/SD HU）、`angle` / `cobb` 或 `arrow` / `text` 标注，让医生在桌面端同步核查。
5. **隐私保护**：
   - 截屏分享或导出病例前，开启 `medical__set_layout({ mask_identity: true })` 或调用 `medical__anonymize_export` 剥离患者 PHI 标签。
