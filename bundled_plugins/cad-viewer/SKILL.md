---
name: cad-viewer
description: 工程 CAD 图纸（.dwg/.dxf/.pdf）在线矢量预览、新建绘图（maiyulao-cad v13.3.0）、图层控制、结构化图签/说明/表格解析、图内坐标检索与一键同步至 AI 方案工作区。凡涉及工程支护/结构/受力/布置/断面/节点/详图等绘图与生图需求，一律使用 maiyulao-cad 的 cad_eval（new cad.Drawing / cad.sketch / cad.ir / cad.importPdf）生成 .dxf/.dwg 并用 cad.render 自查，禁止手搓 SVG 充当工程图。
---

# CAD 图纸中心（`maiyulao-cad v13.3.0` 新建绘图、预览与解析）

面向水利水电、地下洞室、边坡基坑与土建工程图纸的独立原生插件工作台（底层内核 **`maiyulao-cad v13.3.0`**，纯 Rust 无 AutoCAD/ODA/Python），支持**新建 CAD 工程图（`.dxf`/`.dwg`）**、**矢量 PDF 恢复为 CAD（`cad.importPdf`）**以及已有 `.dwg`、`.dxf`、`.dst` 和扫描/矢量 `.pdf` 工程蓝图的在线交互看图与结构化数据抽取。

## 强制绘图与防幻觉规则（对齐 `v13.3.0`）

- `maiyulao-cad` MCP 仅暴露 **`cad_eval`** 工具（进程内执行 JS/TS，通过全局 `cad` 直调纯 Rust CAD 内核；**禁止传旧 `--profile` 参数**；不确定 API 时先调用 `{"code":"return cad.dts();"}` 或 `maiyulao-cad eval --dts` 获取最新 TypeScript 声明）。
- 只要用户要求画**支护图、锚杆受力图、结构图、布置图、剖面/断面图、节点详图、施工平面图、工艺流程图等任何工程图**：
  1. **必须优先调用 `maiyulao-cad` MCP 工具的 `cad_eval`**，使用 `new cad.Drawing({ units: "mm" })`、`cad.sketch()`（2D 约束求解）或 `cad.ir()`（参数化依赖图）新建规范 `.dxf` / `.dwg`（支持一等方法 `ellipse` / `spline` / `hatch`（含 `453=2` 双色渐变）/ `leader` / `multileader` / `table` / `wipeout` / `attdef` / `point`；TrueColor 一律写 `{ rgb: [r, g, b] }`，禁传裸 `[r, g, b]`，并支持整数 `transparency` 与 `dimension_styles.based_on` 继承；未知选项键会被严格拒绝）；**尽量在同一个 `cad_eval` 脚本里一次完成建模、`d.save(dxfPath)`、`cad.open(dxfPath).saveAs(dwgPath)`、`cad.render(...)` 与 `cad.audit(...)`**（注意 `d.save()` 单次消费且禁覆盖已存在文件），尺寸标注尽量外置以免在洞室/构件内部交叉；
  2. 修改已有图纸时使用 `const doc = cad.open(path); doc.beginEdit()...protect({ layers: [...] }).commit(newOutPath)`（同一事务内同一 handle 不可修改两次），并配合 `cad.diff(oldPath, newPath)` 校验差异（严禁覆盖原稿；输出路径须位于工作区边界内，勿写 `/tmp`）；
  3. 生成后结合 `analyze_images` 自查一次文字重叠、尺寸外置与标注，仅在发现实际缺陷时再修复复渲染交付；
  4. **防幻觉读取口径（`v13.3.0` 必守）**：
     - 报“缺图/缺文字”前必先核查 `active_layout`、`layouts`、`other_layouts`、`paper_layouts_summary`、`direct_native_tables`（必要时切 `--layout "<sheet>"` 或 `--layout all`）；
     - 汇总工程量前必看 `xref_status`（未解析外参）与 `degraded_hints` / `degraded_reasons`；
     - 物理面积双层防幻觉：`total_net_area_m2` 仅在比例/单位核实后才有值，未标定时为 `null`（`header_insunits_area_m2` 仅为未验证图头兜底，严禁当作已核实面积汇报），须核对 `scale_source` / `unit_mismatch_warning` / `scale_zones`；
     - CLI 模式 `inspect --json` 默认 `summary_mode: true`（按需用 `--fields` / `--budget-tokens`）；
  5. **工程 PDF 施工图优先分流**：遇到施工蓝图/布置图/剖面图/节点详图 PDF，**不要用通用 `pdf__search` 反复盲搜**——先调 `十四局工程.识别扫描蓝图`（原生文字页 `0.065s` 秒级提取，扫描页走百炼 VLM / 内网 `glm-ocr`）；若需精确矢量坐标/比例尺/图层或转为可编辑 CAD，调 `cad.importPdf(pdfPath, outDxf, { page: 1, mode: "recover" })` 恢复为 `AC1027` `.dxf`/`.dwg`；
  6. **严禁直接手搓 `.svg` 充当工程图纸**（除非用户明确点名只要网页 SVG 示意图）。

## 审图「一键看全貌」标准脚本（防 64MiB JS 堆爆 + 防漏嵌图）

`v13.3.0` 的 Rust 工作集内存上限已升至 `3 GiB`，但 **QuickJS 脚本堆上限仍为 `64 MiB`**（`DEFAULT_MAX_HEAP_BYTES`）。审查已有 `.dwg`/`.dxf` 时，**禁止**在同一脚本里同时保留 `doc.entities({expand_blocks:true})` 和 `doc.entities({expand_blocks:false})` 两个大数组，**优先用下面单次 `cad_eval` 一次拿齐全景体检**：

```js
const doc = cad.open("<path>", { layout: "Model", auto_rotate: false });
const s = doc.summary({ include_frames: true });
const txtEnts = doc.entities({ expand_blocks: true, types: ["TEXT","MTEXT","ATTDEF","ATTRIB"] });
const texts = []; const eqRe = /(?:机|车|钻|泵|吊|平台|台车|风机|喷射|凿岩|出渣|运输|开挖|支护)/;
const riskRe = /(?:湿式|降尘|粉尘|瓦斯|气体|监测|废水|沉淀|噪声|逃生|应急|栏杆|验收|安全|防护)/;
const eqHits = []; let riskCnt = 0; const drawNos = new Set();
for (const e of txtEnts) {
  const t = String(e.text || e.contents || "").replace(/\s+/g, " ").trim();
  if (!t) continue;
  if (eqRe.test(t) && eqHits.length < 50) eqHits.push({ t: t.slice(0,80), layer: e.layer, h: e.handle });
  if (riskRe.test(t)) riskCnt++;
  const m = t.match(/[A-Z]{2,6}\d{2,4}\/[A-Z0-9-]+-\d+/); if (m) drawNos.add(m[0]);
  if (texts.length < 60 && t.length <= 40) texts.push(t);
}
const rawTypes = {}; let oleCnt = 0;
for (const e of doc.entities({ expand_blocks: false, types: ["OLE2FRAME","IMAGE","PDFUNDERLAY","WIPEOUT"] })) {
  rawTypes[e.type] = (rawTypes[e.type] || 0) + 1;
  if (e.type === "OLE2FRAME" || e.type === "IMAGE") oleCnt++;
}
const badLayers = (s.layers || []).filter(l => l.raw_top_level_count > 0 && l.visible_count === 0).map(l => ({ name: l.name, raw: l.raw_top_level_count }));
const dims = doc.dimensions({ include_hidden: true });
// 按图层把“显示数值/实测值”聚类为精确比例桶，按对数偏离度 |ln(r/多数派)| 降序输出前 15（零魔法阈值）
const ratioBuckets = {};
for (const d of dims) if (d.is_overridden && d.actual_measurement > 0 && Number.isFinite(d.numeric_text) && d.numeric_text > 0) {
  const r = Number((d.numeric_text / d.actual_measurement).toFixed(2));
  const bk = (ratioBuckets[d.layer] ||= {});
  (bk[r] ||= []).push({ h: d.handle, disp: d.display_text, meas: Number(d.actual_measurement.toFixed(3)), exact_r: d.numeric_text / d.actual_measurement });
}
const dimAnomalies = [];
for (const [layer, bk] of Object.entries(ratioBuckets)) {
  const groups = Object.entries(bk).sort((a,b) => b[1].length - a[1].length);
  if (groups.length <= 1) continue;
  const maj = Number(groups[0][0]) || groups[0][1][0].exact_r;
  for (const [, items] of groups.slice(1)) {
    const r = items[0].exact_r;
    dimAnomalies.push({ layer, majority_ratio: Number(maj.toFixed(3)), ratio: Number(r.toFixed(4)), log_dev: Number(Math.abs(Math.log(r / maj)).toFixed(3)), count: items.length, samples: items.slice(0,3).map(({exact_r, ...rest}) => rest) });
  }
}
dimAnomalies.sort((a,b) => b.log_dev - a.log_dev);
return { vis: s.visible_entity_count, raw: s.raw_top_level_entity_count, hidden: s.hidden_layer_entity_count, frame_count: s.frame_count, drawing_nos: [...drawNos], special_entities: rawTypes, ole_image_warning: oleCnt > 0 ? "含嵌图/OLE，必须联动 PDF/渲染图做 VLM 视觉复核（纯文字扫看不到图面图形）" : null, anomalous_layers: badLayers, equipment_process_hits: eqHits, safety_env_text_hits: riskCnt, dim_total: dims.length, dim_anomaly_top15: dimAnomalies.slice(0,15), sample_texts: texts.slice(0,30) };
```

## 核心能力（`v13.3.0` 七大核心 CLI 动词 + 兼容别名）

1. **纯 Rust 原生矢量看图（`maiyulao-cad v13.3.0`，兼容 `cadpeek-rs` 软链）**
   - 直接解析二进制 DWG（AC1009–AC1032）、DXF 与 `.dst` 图纸集，无需 AutoCAD 或 ODA 转换；
   - 7 大正交核心命令：`inspect`（总览/目录索引）、`query`（文本/正则/空间查询）、`measure`（算量/闭合净面积）、`render`（`.jpg`/`.png`/OCG `.pdf`/`.svg`/`--split-frames`/`--tiles`）、`audit`（工程体检/标准校验）、`diff`（RANSAC 自动对齐比图）、`annotate`（批注/JSON 建改）；旧别名 `crop`/`pdf`/`svg`/`search` 仍向后兼容；
   - 矢量 SVG 无级缩放（10%–2000% 指针中心缩放）、鼠标拖拽平移、CAD 经典黑底 / 打印白底一键切换，按 `<g data-layer="...">` 图层一键过滤；
   - 若超大复杂图纸 SVG 渲染异常，自动降级至 `render` 高清光栅预览兜底，并支持一键导出矢量 PDF 与原图下载（拆图框导 PDF 必带 `--split-frames --format pdf`）。
2. **右侧工程结构化解析与图内坐标搜索**
   - 调用 `inspect --json`（默认 `summary_mode: true`）提取图签（图号、图名、设计/校核/审查、比例）、设计说明条文、工程量表/明细表、尺寸标注与实体统计；
   - 实时调用 `query --text "<关键词>" --json`（或兼容别名 `search`）检索关键词（如 `锚杆`、`C30`、`纵坡`），展示命中文字、所属图层与 CAD 世界坐标 `(x, y)`，点击即可定位画布。
3. **扫描蓝图 PDF 预览与 AI 识别**
   - 原生内嵌浏览器 PDF 预览，自动检测页数与文本密度；
   - 按需触发 `scan_blueprint_parser.py`（支持内网 PaddleOCR VL 与百炼 VLM），自动抽取图签、洞室尺寸、支护参数与工程量表。
4. **一键同步至 AI 工作区**
   - 将图纸原件与结构化 Markdown 解析台账安全复制至工作区 `input/` 目录（冲突自动加时间戳防覆盖），供 AI 编写施工方案时直接引用。
