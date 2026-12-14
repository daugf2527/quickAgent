---
name: design
description: 矢量绘图、SVG 插画、UI 界面原型与 Krita 风格分块位图手绘工作台的 AI 实时操控指南。
---

# 矢量绘图与 UI 设计工作台（`design.*`）

你可以像人类设计师一样直接操控 QuickAgent 内置的「矢量绘图与 UI 设计」工作台，所有写操作（创建、组合 SVG、增删改图层、对齐、位图手绘）会自动落盘并**实时同步刷新到桌面端绘图画布**，同时支持 `design.focus_view` 主动切到绘图页、选中特定图层、切换工具或展开 SVG 源码。

## 核心工作流

1. **先看再改**：修改已有 `.svg` 或 `.qdesign` 前，先调 `design.inspect({ path })` 获取画板尺寸、全部图层 ID/名称/边界框与色板。
2. **整图/原型快速成稿（推荐首选）**：画 SVG 图标、Logo、海报、UI 卡片或移动端页面时，优先调用 `design.compose_svg({ path, mode: "create", svg })`：
   - 直接输出干净、语义化的 `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 W H">`；
   - 善用 `<defs><linearGradient>`、圆角 `<rect rx="...">`、平滑三次贝塞尔 `<path d="M ... C ... Z">`、`<ellipse>`、`<line>` 与 `<text>`，并在每个元素上标注 `data-qa-name="中文图层名"`，这样解析后的图层树清晰可读且每个元素都原生可二次编辑。
3. **精细微调与局部编辑**：
   - `design.add_layer`：精准新增单个矩形、椭圆、直线、贝塞尔路径、文本或稀疏位图图层；
   - `design.update_layer`：按 `layer_id` 或 `layer_name` 局部修改位置、尺寸、填充/线性渐变、描边/虚线、圆角、文字内容/字号/对齐、不透明度、混合模式（`normal`/`multiply`/`screen`/`overlay`）、可见性或贝塞尔路径；
   - `design.reorder_layer` / `design.delete_layer` / `design.align_layers`：调整图层层级、删除冗余元素或一键对齐/等距分布。
4. **Krita 风格位图笔刷手绘**：
   - 需叠加油画/水彩/光影/手绘笔触时，调用 `design.paint_stroke({ path, strokes: [{ preset, points, color, radius, hardness, erase }] })`（支持 8 款预设：`ink_pen`/`soft_airbrush`/`charcoal_pencil`/`marker_chisel`/`watercolor`/`calligraphy`/`sparkle_scatter`/`soft_eraser`）。
5. **纯 Rust 确定性 PS + 局部 AI 创成式填充混合修图闭环（主体 100% 原始像素不走样）**：
   - 把照片修成专业单反效果时，采用 **「看图 → 抠主体锁像素 → 确定性工具/局部 AI 补全背景 → 视觉检查 → 迭代精修」** 闭环：
     1. `design.import_image` 导入原图（`.qdesign` 保留无损像素与遮罩）；
     2. `design.crop_artboard` 按 `1:1` / `4:3` 或精确框二次构图；
     3. `design.build_mask({ fg_rect, fg_strokes, bg_strokes, preview_path })` 建立 GrabCut + 导向滤波毛发遮罩，查看 `preview_path` 红底蒙版图，若有漏抠/多抠则补前景或背景笔触迭代直到边缘贴合；
     4. 需要大面积消除背景杂物或无缝补全被遮挡的墙面/踢脚线/家具结构时：
        - 可先调 `design.extract_subject` 把主体提取为独立的透明前景图层（100% 原始像素锁死在顶层），底层保留可自由编辑的背景层；
        - 小面积简单杂物用 `design.inpaint_remove` / `design.clone_stamp`（纯 Rust 零延迟）；
        - 复杂结构断层（如墙角/踢脚线衔接、大面积遮挡补全）调用 `design.generative_fill({ path, layer_id, rect/polygons/strokes, prompt, protect_subject: true, poisson_blend: true })`——只让 AI 补全选区内部，再经纯 Rust 羽化与泊松融合无缝贴回，选区外与主体 100% 零改动！
     5. `design.apply_lens_blur({ radius, focal_y, far_y })` 对背景层施加防前景溢色的大光圈纵深虚化；
     6. 进阶商业人像/建筑/风格精修（全部 100% 纯 Rust 确定性执行）：
        - `design.perspective_warp`：建筑垂直/水平透视矫正（`mode: "keystone"`，自动去黑边）或四角自由贴图/拉正文档（`mode: "quad"`）；
        - `design.liquify`：向前推动（`push` 瘦脸/收轮廓）、收缩（`pucker`）、膨胀（`bloat`）、旋转（`twirl`），配合 `freeze_background: true` 绝不拉歪背景直线；
        - `design.frequency_separation`：商业双频分离磨皮（平滑低频肤色斑驳 + 保留真实毛孔纹理，支持 `auto_skin_mask: true` 自动避开五官头发）；
        - `design.color_grade_pro`：RGB/R/G/B 样条曲线 + 8 通道 Camera Raw HSL 分色（含 `film_warm` / `teal_orange` / `japanese_fresh` / `portrait_skin` 预设，支持 `scope: "subject" | "background"`）；
     7. `design.adjust_photo`（Camera Raw 曝光/对比度/高光/阴影/色温/饱和度/毛发锐化/暗角，支持 `scope: "subject"` 单独提亮主体细节）完成成片。
6. **导出与视觉自检**：
   - 调用 `design.export_png({ path, output_path, scale: 2.0 })` 渲染高清透明/带底色 PNG，必要时配合视觉工具核对构图与排版；
   - 最后调用 `design.focus_view({ path, layer_id, tool, message })` 将用户视角聚焦到完成的作品上。
