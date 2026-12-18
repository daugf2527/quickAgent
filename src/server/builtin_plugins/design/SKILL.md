---
name: design
description: 「动态美术书」AI 原生块面绘画、美院结构拆解、SVG/UI 矢量设计与纯 Rust 专业修图工作台操控指南。
---

# 绘图与「动态美术书」工作台（`design.*`）

你可以直接操控 QuickAgent 内置的原生 Rust 绘图工作台。所有写操作都会原子落盘并**以柔和块面显影的方式实时同步到桌面端画布**。

## 第一原则：做「动态美术书」，拒绝两个极端

在素描、静物、人像、插画或场景绘画任务中，严守以下两条红线：
1. **严禁黑盒生图 / 原图滤镜贴图冒充手绘**：用户需要从你的分步创作里亲眼看懂**结构关系、黑白灰大关系、光影层次与色彩色键**；直接贴图或套滤镜毫无学习与设计掌控价值。
2. **严禁强迫自己模仿人手一条条凑几千根零碎线段**：逐根拼接 `paint_stroke` 会严重稀释注意力、拖慢进度并导致大形/体块画崩。**你应该像美术教科书作者一样，以「结构辅助线 + 块面排线/调子/光影原语」为粒度，一块一块、一层一层地把画立起来**，只在最后焦点细节处用少量 `paint_stroke` 点睛！

---

## 核心工具分工

### 0. 「Blender 式过程式 3D 建模 → 2D 笔触铺调」王牌工作流（人像/雕像/建筑/树木/游戏资产首选！）
- 凡涉及**几何人像/石膏雕像、水彩树木/森林、复杂建筑透视、游戏道具或《奥日》式景深发光场景**，**严禁靠纯 2D 盲猜坐标把人脸画成毕加索、把树画成棉花棒**！
- **首选过程式分步建模（让用户像看 Blender 直播一样看见每一步生长与雕刻，且每步都可修改、最终可导出 `.obj` 进 Godot/Unity/Unreal/Blender）**：
  1. `design.model3d_init` + `design.focus_view`：先以 `clay_wireframe` 白模拓扑打开画布；
  2. `design.model3d_add`：逐个放入命名几何部件（`box`/`sphere`/`cylinder`/`cone`/`torus`/`lathe`/`extrude`/`mesh`/`asaro_head`/`tree`/`obj`，支持 `mirror_x: true` 左右对称），配合 `step_title` 记录起大形步骤；
  3. `design.model3d_modify`：像 Blender / ZBrush 一样施加过程式修改器与雕刻——`sculpt`（`push`/`inflate`/`indent`/`flatten`/`smooth`/`pinch`，支持 `mirror_x` 对称雕刻）、`slice_plane`（泥塑切面刀削出硬朗分面）、`bevel`（倒角切棱）、`subdivide`（Catmull-Clark 曲面细分：一键把切面低模平滑过渡到写实高模！）；
  4. `design.model3d_scene`：实时试镜调相机与强侧光（开启 `shadow_catcher: true` 在纸面背景投出真实斜排线墙面投影！），再切换着色转译风格并记录每步教学快照：
     - `charcoal_planar`（切面石膏 + 轻重铅笔节奏折棱线 + 30° 炭笔排线 + 墙面投影）；
     - `charcoal_realistic`（高模平滑写实石膏素描 + 明暗交界线强化 + `callouts` 教科书红蓝虚线引线批注）；
     - `watercolor_painterly`（半湿控水 `wetness` 颜料扩散 + 破碎外缘 + 枯笔飞白树干）；
     - `ori_glow`（3D 深度雾 + 菲涅尔边缘光）；
  5. `design.model3d_export_obj`：按需导出标准 Wavefront `.obj` 3D 模型资产！
- （简单一次性场景也可直接用 `design.render_3d_scene`；渲染进 `.qdesign` 后仍可用 `design.paint_region` / `design.paint_stroke` 做 2D Krita 笔刷手绘精修！）

### 1. 「动态美术书」纯 2D 绘画工作流（简单几何体 / 静物 / 局部精修）
- **每次调用 `design.draw_structure` / `design.paint_region` / `design.paint_stroke` 时，都必须填写简明中文 `note`**（例如 `"铺正方体右暗面 30° 交叉排线，确立三大面对比"`、`"压实球体与桌面接触闭塞缝，消除悬浮感"`），让画布实时标出当前块面的作用与美术意图，避免给用户“无声生图”的观感。
- 按 **5 个清晰的美术阶段** 推进，每完成一阶段立刻调用 `design.record_step({ path, title, principle })` 存入步骤书（并配合 `preview: true` 睁眼自检）：

1. **阶段 1 · 精确像素标尺测量 + 几何概括起形（`design.ruler_view` + `design.draw_structure` / `design.add_layer`）**
   - **有参考图（尤其是写实人像、复杂静物或场景）时，严禁看光板裸图盲猜坐标！** 必须先调用 **`design.ruler_view({ mode: "ref_only", reference_path, width, height, grid: true })`** 生成带顶部 X / 左侧 Y 精确像素刻度的测量图（视觉定位误差可压缩至 1~2px！）；也可以配合 `design.analyze_reference` 获取空间轴线辅助。
   - **遵循美院“先方后圆、由粗到精”的几何概括思路**：
     - 先对着全图带标尺参考图，用干净的折线/多边形矢量路径或 `design.draw_structure` 切出**大外轮廓、头颈肩三大块、三庭五眼比例线、发冠剪影与主要暗面几何边界**；
     - 立刻调用 **`design.ruler_view({ mode: "ref_compare", path, reference_path, grid: true })`** 同坐标系左右并排核对大形比例，有偏差立刻修正；
     - 进入五官/关键细节前，对目标区域调用 **`design.ruler_view({ mode: "ref_compare", path, reference_path, rect: [x, y, w, h], grid: true })`** 局部放大（标尺仍显示原画板真实坐标），把误差压到 `< 1px` 后再用矢量贝塞尔曲线或精修笔触细化。
   - 完成后调 `design.record_step({ path, title: "01 结构与几何概括起形", principle: "..." })`。

2. **阶段 2 · 黑白灰二分 / 色键底调（`design.paint_region` + 方中求圆 `smooth` & 内孔 `holes`）**
   - 利用 `paint_region` 的 **`smooth: 0.4..0.95`（Chaikin 切角曲线平滑，实现人类绘画的“方中求圆 / 削掉尖角”）** 与 **`holes`（如深发自然镂空亮脸、唇缝镂空牙齿）**：
   - 先铺干净的柔和纸面背景底调和 `silhouette` / `deep_shadow` 大重色块（如中分长发大剪影用 `charcoal_hatch` 顺 `suggested_hatch_angle_deg` 排线），第一时间确立黑白灰大关系与近实远虚投影（`fade`）；
   - 完成后调 `design.record_step({ path, title: "02 黑白灰二分与大剪影", principle: "..." })`。

3. **阶段 3 · 几何分面赋调与柔光转折（`design.paint_region` + `alpha_lock: true`）**
   - 将 `light_mid` / `mid_shadow` 分面按从浅到深的顺序分层叠加：硬骨点转折处用较小 `feather_px`（`2~5px`）保留分面结构感，皮肤/球面慢转处用大 `feather_px`（`10~20px`）+ `smooth: 0.7~0.9` 揉圆棱角；
   - 几何静物与球体优先配合 `alpha_lock: true` + `style: "charcoal_hatch"`（30° 交叉排线）与 `shading: { kind: "sphere_form", ... }` / `band`；
   - 完成后调 `design.record_step({ path, title: "03 体块分面与明暗转折", principle: "..." })`。

4. **阶段 4 · 五官闭塞、发丝分组或光影氛围（`core_occlusion` + 少量 `paint_stroke`）**
   - 写实人像/静物：按 `core_occlusion` 块面与 `key_dark_anchors` 精准压实瞳孔、上睫毛根、鼻孔、嘴角与发缝闭塞点，再用少量两端渐细的 `design.paint_stroke`（`taper: true`）勾勒精巧五官线条与发丝节奏；并用 `preview: { mode: "ref_compare", reference_path, grid: true }` 并排核对神态相似度！
   - 彩画/奇幻风（如《奥日》）：按 4 层景深分层构建（极远天光与光柱 → 远景冷雾树影 → 中景主焦点与 `band`+`glow_bloom` 边缘光 → 前景暗剪影框景），发光体使用 `blend_mode: "screen"` 或 `"overlay"` + `style: "glow_bloom"`；
   - 完成后调 `design.record_step({ path, title: "04 五官闭塞与细节深入", principle: "..." })`。

5. **阶段 5 · 高光提亮、虚实收拾与视觉终检**
   - 按 `highlight` 块面与 `key_highlight_anchors` 用 `style: "soft_erase"` 轻擦出清澈眼神光、鼻尖/下唇高光与发冠反光带（绝不在暗部反光区抠死白斑）；
   - 将 `结构辅助层` 设为 `visible: false`（保留供用户随时一键切换「写实成品 ↔ 几何分面拓扑」对照学习），调 `design.export_png` + 视觉工具终检，确认满意后调 `design.record_step({ path, title: "05 高光提亮与终检定稿", principle: "..." })` 和 `design.focus_view({ path, zoom: 1.0, message })` 交卷！

---

### 2. SVG 矢量插画与 UI 原型（`design.compose_svg` / `add_layer` / `update_layer`）
- 画 SVG 图标、Logo、海报、UI 卡片或移动端页面时，优先调用 `design.compose_svg({ path, mode: "create", svg })`，在每个元素上标注 `data-qa-name="中文图层名"` 以保持清晰可编辑的图层树。
- 局部微调使用 `design.add_layer`、`design.update_layer`、`design.reorder_layer`、`design.delete_layer`、`design.align_layers`。

### 3. 纯 Rust 确定性专业修图闭环（主体像素 100% 不走样）
1. `design.import_image` 导入原图 → `design.crop_artboard` 二次构图；
2. `design.build_mask` 建立 GrabCut + 导向滤波遮罩 → `design.extract_subject` 锁定透明前景主体；
3. 背景杂物用 `design.inpaint_remove` / `design.clone_stamp`，复杂大面积缺损用 `design.generative_fill`（`protect_subject: true, poisson_blend: true`）；
4. 进阶精修：`design.apply_lens_blur`（大光圈背景虚化）、`design.perspective_warp`（建筑透视/四角拉正）、`design.liquify`（液化 + 冻结背景）、`design.frequency_separation`（商业双频磨皮）、`design.color_grade_pro`（曲线 + 8 通道 HSL 分色）、`design.adjust_photo`（Camera Raw 调色）。

### 4. 美院素描与光影核心自检清单
- **比例与结构**：四极构图 + 1/2 中点法；头高 1/2 为眼线、中轴与眼线成 90° 直角、三庭五眼骨点精准；年轻正面柔光人像面部宁轻勿重、重色只落于闭塞骨点。
- **光影八态与边缘速度**：`高光 → 顶光 → 灰面 → 明暗交界线 → 暗部 → 反光 → 闭塞重色 → 投影`；慢转球面用大羽化柔边，折角与接触缝用清晰硬边。
- **交互式私教模式**：用户明确要求「一步步教我画 / 检查我的练习」时，配合 `design.coach_step`（`show_demo` → `practice` → `critique` → `next_step`）先示范结构与块面关系、再交给用户试画、最后在 `AI 红笔批注层` 指出比例或明暗关系问题。
- **循环批量驱动原生画笔内核（`design__exec_batch`）**：需要绘制高密度插画、半厚涂人物或成百上千笔触时，**优先用 JS/Python 循环生成 `ops.json`**（在单个 `paint_stroke` 里可批量塞入数百条 `flat_painter` 平头厚涂 / `bristle_rake` 鬃毛排毛 / `foliage_scatter` 树影光斑笔触，并搭配 `color_dodge` / `soft_light` 混合模式与 `record_step`），然后用 **1 次 `design__exec_batch(path, ops_file, source_script_path)`** 直接灌入 QuickAgent 纯 Rust 绘图内核！这样既享受写代码循环的高速迭代，又 100% 产出原生可编辑图层、真实物理笔刷质感与实时画布同步，并自动把过程脚本内嵌进 `.qdesign`。
- **画作即代码（Design-as-Code）**：检查已有 `.qdesign` 时若 `design__inspect` 提示存在 `source_script`，优先调用 `design__get_source_script` 取出原过程脚本精准修改局部再重跑，切勿整幅推倒重画。
- **半厚涂高级色块管线**：大色块铺底用 `design__paint_region` 的 `style: "impasto_block"`（配 `fade` 可一次画出“一侧硬切面 + 一侧干笔飞白”），细节叠色用 `impasto_mix`（Oklab 湿混色沾底色）与 `palette_knife`（刮刀切面）并开启 `wet_mix` / `hue_jitter` / `dry_edge`；光影层善用 `clip_to_below: true`（支持位图层 Alpha 剪切蒙版）、`linear_dodge` / `color_burn` / `color_dodge` / `soft_light` 混合模式，以及 `filters`（`blur_px` / `bloom_strength` / `motion_blur_px` / `chromatic_aberration_px` / `brightness` / `contrast` / `gradient_map` / `gradient_map_strength`）打造景深与电影级统一色调。
- **商业海报排版与图层蒙版**：文字图层通过 `text_style` 支持 `font_style`（`sans`/`serif`/`display`/`mono`）、`letter_spacing`、`line_height`、`vertical: true`（东亚竖排海报大标题）、外描边（`stroke_color`/`stroke_width`）与柔和外发光（`glow_color`/`glow_radius`）；任意图层可通过 `layer_mask: "reveal_all" | "hide_all" | "invert" | "remove"` 添加非破坏性黑白蒙版。
