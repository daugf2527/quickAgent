---
name: cad-viewer
description: 工程 CAD 图纸（.dwg/.dxf/.pdf）在线矢量预览、新建绘图（maiyulao-cad）、图层控制、结构化图签/说明/表格解析、图内坐标检索与一键同步至 AI 方案工作区。凡涉及工程支护/结构/受力/布置/断面/节点/详图等绘图与生图需求，一律使用 maiyulao-cad 的 cad_eval（new cad.Drawing / cad.sketch / cad.ir / cad.importPdf）生成 .dxf/.dwg 并用 cad.render 自查，禁止手搓 SVG 充当工程图。
---

# CAD 图纸中心（CAD 图纸新建绘图、预览与解析）

面向水利水电、地下洞室、边坡基坑与土建工程图纸的独立原生插件工作台，支持**新建 CAD 工程图（`.dxf`/`.dwg`）**、**矢量 PDF 恢复为 CAD（`cad.importPdf`）**以及已有 `.dwg`、`.dxf` 和扫描/矢量 `.pdf` 工程蓝图的在线交互看图与结构化数据抽取。

## 强制绘图路由规则

- `maiyulao-cad` MCP 默认处于 `compiler` 模式，只暴露 **`cad_eval`** 工具（进程内执行 JS/TS，通过全局 `cad` 直调纯 Rust CAD 内核；不确定 API 时先调用 `{"code":"return cad.dts();"}` 获取完整 TypeScript 声明）。
- 只要用户要求画**支护图、锚杆受力图、结构图、布置图、剖面/断面图、节点详图、施工平面图、工艺流程图等任何工程图**：
  1. **必须优先调用 `maiyulao-cad` MCP 工具的 `cad_eval`**，使用 `new cad.Drawing({ units: "mm" })`、`cad.sketch()`（2D 约束求解）或 `cad.ir()`（参数化依赖图）新建规范的 `.dxf` 或 `.dwg` 图纸（含规范图层、线型、样条/圆弧、填充、标注、文字、图框/图签）；**尽量在同一个 `cad_eval` 脚本里一次完成建模、`d.save(dxfPath)`、`cad.open(dxfPath).saveAs(dwgPath)`、`cad.render(...)` 与 `cad.audit(...)`**（避免拆成几十次零碎脚本来回修改），尺寸标注尽量外置以免在洞室/构件内部交叉；
  2. 修改已有图纸时使用 `const doc = cad.open(path); doc.beginEdit()...protect({ layers: [...] }).commit(newOutPath)`，并配合 `cad.diff(oldPath, newPath)` 校验差异（严禁覆盖原稿；输出路径须位于工作区边界内，勿写 `/tmp`）；
  3. 生成后结合 `analyze_images` 自查一次文字重叠、尺寸外置与标注，仅在发现实际缺陷时再修复复渲染交付；
  4. **工程 PDF 施工图优先分流**：遇到施工蓝图/布置图/剖面图/节点详图 PDF，**不要用通用 `pdf__search` 反复盲搜**——先调 `十四局工程.识别扫描蓝图`（原生文字页 `0.065s` 秒级提取，扫描页走百炼 VLM / 内网 `glm-ocr`）；若需精确矢量坐标/比例尺/图层或转为可编辑 CAD，调 `cad.importPdf(pdfPath, outDxf, { page: 1, mode: "recover" })` 恢复为 `AC1027` `.dxf`/`.dwg`；
  5. **严禁直接手搓 `.svg` 充当工程图纸**（除非用户明确点名只要网页 SVG 示意图）。

## 核心能力

1. **纯 Rust 原生矢量看图（`cadpeek-rs`）**
   - 直接解析二进制 DWG（AC1009–AC1032）与 DXF，无需 AutoCAD 或 ODA 转换；
   - 矢量 SVG 无级缩放（10%–2000% 指针中心缩放）、鼠标拖拽平移、CAD 经典黑底 / 打印白底一键切换；
   - 自动解析 SVG `<g data-layer="...">` 图层分组，支持按图层一键开关显示与过滤；
   - 若超大复杂图纸 SVG 渲染异常，自动降级至 `cadpeek-rs crop` 高清光栅预览兜底，并支持一键导出矢量 PDF 与原图下载。
2. **右侧工程结构化解析与图内坐标搜索**
   - 自动调用 `cadpeek-rs inspect --json` 提取图签（图号、图名、设计/校核/审查、比例）、设计说明条文、工程量表/明细表、尺寸标注与实体统计；
   - 实时调用 `cadpeek-rs search` 检索关键词（如 `锚杆`、`C30`、`纵坡`），展示命中文字、所属图层与 CAD 世界坐标 `(x, y)`，点击即可定位画布。
3. **扫描蓝图 PDF 预览与 AI 识别**
   - 原生内嵌浏览器 PDF 预览，自动检测页数与文本密度；
   - 按需触发 `scan_blueprint_parser.py`（支持内网 PaddleOCR VL 与百炼 VLM），自动抽取图签、洞室尺寸、支护参数与工程量表。
4. **一键同步至 AI 工作区**
   - 将图纸原件与结构化 Markdown 解析台账安全复制至工作区 `input/` 目录（冲突自动加时间戳防覆盖），供 AI 编写施工方案时直接引用。
