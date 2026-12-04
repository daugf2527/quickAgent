# `pdf-editor-engine` 架构与分阶段实施计划

> **目标仓库**：`/home/goodtime/project/pdf-editor-engine`（远端：`https://github.com/hahaliangchen/pdf-editor-engine.git`）
> **宿主集成目标**：QuickAgent 模块化随包插件 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/pdf/`（放入即自动点亮「办公创作台」的 **PDF 阅读与批注** 卡片，并向 AI 提供 8 个结构化与视觉工具）。

---

## 1. 核心定位与技术选型

PDF 是**固定坐标绘图指令流**而非流式文档，因此不做“破坏原版的全文重排”，而是围绕最高频、最稳妥的三大能力构建闭环：

1. **高清阅读与检索**：离线打包 `pdfjs-dist`（Canvas 渲染 + 可选中复制透明文本层 + 全文高亮搜索 + 目录大纲 + 缩略图）；
2. **无损图层批注与页面编排**：
   - 前端提供可撤销/重做（`Ctrl+Z` / `Ctrl+Shift+Z`）的批注覆盖层（荧光笔高亮、方框/箭头、自由画笔、便签/文字批注）与缩略图页面编排（旋转 90°、重排、删除、合并追加 PDF、按页提取导出）；
   - 后端由纯 Rust **`lopdf`** 无损操作 PDF 页面树并固化批注：**原始页面矢量内容绝不降质重栅格化**；矢量高亮/方框/画笔直接写 PDF 绘图流，含中文/CJK 的文字批注与签名支持由前端 2× HiDPI 渲染为透明 PNG 外观层并嵌入为 PDF Image XObject，确保在 Chrome / Adobe / WPS / Evince 中 **100% 精准显示、绝不出现中文乱码或豆腐块**；
3. **AI 原生精读与视觉闭环（8 个 `command_tools`）**：
   - 结构化按页/按关键词提取文本（绝不把 200 页 PDF 一次塞爆上下文）；
   - 复杂图表、架构图、扫描件通过 `pdf__render_pages` 调用本机 `pdftoppm` 按需渲染高清 PNG，交给 QuickAgent 视觉模型用眼睛看！

```mermaid
flowchart TB
    subgraph FE["packages/pdf-studio（Vite + TS，全离线零 CDN，零 FOUC）"]
        PdfJs["pdfjs-dist（本地 Worker）\n高清 Canvas + 透明 TextLayer + 目录/缩略图"]
        Overlay["Annotation &amp; Organizer Store\n高亮 / 方框 / 箭头 / 画笔 / 中文文字批注 / 旋转删页重排 / Undo-Redo"]
        UI["克制工作台 UI（浅/深双主题）\n顶栏工具条 + 左栏(缩略图/大纲/批注) + 主视口 + 全文搜索栏"]
    end

    subgraph Rust["rust-pdf（纯 Rust 双模式二进制 bin/pdf-server）"]
        Lopdf["lopdf 无损 PDF 引擎\n页面旋转/重排/删除/合并/拆分 + 矢量批注与 HiDPI PNG 外观固化"]
        Http["axum local_service\n读 BIND/PORT，/api/health /sample /inspect /export /merge /split"]
        Rpc["JSON-RPC 2.0 command_tools\n8 个 AI 语义工具 + pdftoppm 按页渲染 PNG 视觉通道"]
    end

    FE <-->|独立 :8082 或 QuickAgent ../../../local-api/| Rust
```

---

## 2. 目录结构规范

```text
/home/goodtime/project/pdf-editor-engine/
├── package.json                      # scripts: dev / build / preview / typecheck / test / backend / test:browser
├── tsconfig.base.json
├── README.md
├── docs/PLAN.md
├── packages/
│   └── pdf-studio/                   # PDF 阅读与批注工作台前端
│       ├── package.json              # pdfjs-dist, vite, vitest, typescript
│       ├── tsconfig.json
│       ├── vite.config.ts            # base: "./"，独立抽离 CSS，pdf.worker 本地打包（严禁外链 CDN）
│       ├── index.html
│       ├── public/pdf.svg
│       ├── src/
│       │   ├── main.ts               # 应用装配与键盘快捷键（Ctrl+Z/Shift+Z/F/S/+/-/0）
│       │   ├── state.ts              # 不可变文档编辑状态机（页序/旋转/删除/批注 + 无损 Undo/Redo 历史栈）
│       │   ├── api-client.ts         # 自动适配独立模式(:8082)与 QuickAgent ../../../local-api/
│       │   ├── pdf-viewer.ts         # pdfjs-dist 封装：按需渲染可视页、缩放自适应、TextLayer、缩略图、全文搜索
│       │   ├── annotations.ts        # 批注交互（高亮/框选/箭头/画笔/中文文字/便签）+ 2× HiDPI 中文文本转 PNG 辅助
│       │   ├── components/           # 顶栏工具条、左栏三标签（缩略图/大纲/批注）、搜索浮条、合并/拆分弹窗、状态栏
│       │   └── styles/studio.css     # 浅/深双主题、克制 Apple Preview / Linear 质感
│       └── tests/
│           └── state.test.ts         # 页序重排、旋转、删页、批注增删改、撤销重做、页码范围解析单测
│
├── rust-pdf/                         # 纯 Rust PDF 引擎（独立 Cargo crate）
│   ├── Cargo.toml                    # axum, tokio, tower-http, lopdf, image, flate2, serde, serde_json, base64, anyhow
│   └── src/
│       ├── main.rs                   # 双模式：默认 HTTP（BIND/PORT）；--tool 走 JSON-RPC 2.0 stdio
│       ├── lib.rs
│       ├── sample.rs                 # 生成多页、含目录大纲与结构化文字的示例 PDF（供前端「载入示例」及单测使用）
│       ├── inspect.rs                # 元数据、页尺寸/旋转、书签大纲提取、按页文本提取、关键词搜索
│       ├── transform.rs              # 无损页面编排（旋转/删除/重排）、多文件合并、按页码范围拆分（如 "1-3,5"）
│       ├── annotate.rs               # 无损叠加批注（半透明高亮、方框/箭头、自由画笔、HiDPI PNG 图像 XObject、水印）
│       ├── render.rs                 # 调用本机 pdftoppm 将指定页码渲染为高清 PNG（优雅降级错误提示）
│       ├── server.rs                 # HTTP API：/api/health, /api/pdf/sample, /api/pdf/inspect, /api/pdf/export, /api/pdf/merge, /api/pdf/split
│       └── tool_rpc.rs               # QuickAgent JSON-RPC 2.0 8 工具入口（严格路径边界 + <= 200 KiB 分页）
│   └── tests/
│       └── pdf_engine.rs             # 全链路 Rust 集成测试
│
└── scripts/
    ├── browser-smoke.mjs             # Playwright 真实浏览器冒烟与视觉截屏脚本
    ├── bundle-quickagent.sh          # 一键打包至 QuickAgent bundled_plugins/pdf/
    └── quickagent/
        ├── manifest.mjs              # 生成 plugin.json（local_service + 8 command_tools）
        └── SKILL.md                  # AI 使用说明
```

---

## 3. 核心协议与 8 个 AI 工具规范

### 3.1 `bundled_plugins/pdf/plugin.json`
- `version: 1`, `id: "pdf"`, `library: "pdf"`, `title: "PDF 阅读与批注"`, `enabled_by_default: true`
- `skill: "SKILL.md"`
- `pages: [{ id: "studio", title: "PDF 阅读与批注", entry: "page/index.html", renderer: "html" }]`
- `local_service: { program: "bin/pdf-server" }`
- `tools` + `command_tools`（全部指向 `bin/pdf-server --tool`，严格工作区路径防穿越，单次返回 <= 200 KiB）：
  1. `pdf__inspect`：返回页数、每页宽高与旋转、标题/作者、书签大纲树（Outline）
  2. `pdf__read_pages`：按 `start_page` / `end_page`（1-based）与 `max_chars` 分页提取文本，返回 `next_page`
  3. `pdf__search`：全文关键词检索（支持 `case_sensitive`），返回命中页码与上下文摘录（分页上限）
  4. `pdf__merge`：合并多个工作区 `.pdf` 文件并写出到 `output_path`（默认不覆盖，除非 `overwrite: true`）
  5. `pdf__split`：按页码范围表达式（如 `"1-3,5,7-9"`）无损提取页面写出到新 `.pdf`
  6. `pdf__modify_pages`：对指定 `.pdf` 执行页面旋转（90/180/270°）、删除、重排并写出新 `.pdf`
  7. `pdf__add_annotations`：向指定页叠加高亮、方框、文字水印/印章并无损写出新 `.pdf`
  8. `pdf__render_pages`：用 `pdftoppm` 将指定页码（最多单次 6 页，可配 `dpi` 默认 150）渲染为 PNG 保存到工作区指定目录并返回文件路径，供 QuickAgent 的 `view_image` 直接识图

### 3.2 HTTP 路由（`rust-pdf/src/server.rs`）
- 监听兼容：`BIND` 若为完整 `ip:port`（QuickAgent 托管传入）则直接绑定；否则结合 `PORT`（默认 `8082`）；
- `GET /api/health` → `{"ok": true, "version": 1}`
- `GET /api/pdf/sample` → 返回内置生成的 3 页示例 PDF 二进制（`application/pdf`）
- `POST /api/pdf/inspect` → 接收 PDF 二进制，返回元数据与目录大纲 JSON
- `POST /api/pdf/export` → 接收 JSON `{ pdfBase64, pageOps, annotations }`，无损写出包含页序变换与固化批注的新 PDF 二进制
- `POST /api/pdf/merge` → 接收 JSON `{ filesBase64: string[] }`，返回合并后的 PDF 二进制
- `POST /api/pdf/split` → 接收 JSON `{ pdfBase64, ranges: string }`，返回拆分提取后的 PDF 二进制

---

## 4. 分阶段实施路线与验收闸门

### Phase P1：纯 Rust 无损 PDF 引擎与 8 个 AI 工具（`rust-pdf`）
- 完成 `sample.rs`、`inspect.rs`、`transform.rs`、`annotate.rs`、`render.rs`、`server.rs`、`tool_rpc.rs`；
- **验证闸门**：
  - `cargo test` **0 警告全通过**，覆盖：
    - 生成 3 页示例 PDF → `inspect` 校验页数、尺寸与文本；
    - `modify_pages`（旋转 90° + 换序 + 删页）后重新解析校验页数与旋转角准确；
    - `merge` 合并两份 PDF 校验总页数与各页文本完整；`split("1,3")` 提取校验准确；
    - `add_annotations`（高亮 + 方框 + PNG 外观层）导出后仍可被 `lopdf` 正常解析且原页文本未丢失；
    - `render_pages` 真实调用本机 `pdftoppm` 输出有效 PNG 文件（校验 PNG 文件头 `\x89PNG`）；
    - 全部 8 个 JSON-RPC `command_tools` 的真实 stdio 协议测试、路径穿越拒绝测试、超长分页测试；
    - `server.rs` 绑定解析测试（兼容 QuickAgent `BIND=127.0.0.1:<port>`）。

### Phase P2：PDF 阅读、批注与页面编排前端（`packages/pdf-studio`）
- 完成 `pdfjs-dist` 全离线加载（本地 worker，绝无外链 CDN）、Canvas + 透明 TextLayer、全文搜索高亮、左栏三切换（缩略图页序编排 / 目录大纲 / 批注列表）、顶部工具栏（载入示例、打开/拖入 `.pdf`、追加合并 `.pdf`、提取当前/指定页、导出 `.pdf`、撤销/重做、缩放、工具切换：选择/荧光笔/方框/箭头/画笔/中文文字/便签、搜索、浅/深色主题）；
- 中文文字批注在导出时自动通过离屏 Canvas 2× HiDPI 生成透明 PNG 随坐标传给 `rust-pdf` 固化，确保零乱码；
- **验证闸门**：
  - `npm run typecheck` 0 错误、`npm test`（`state.test.ts`）全绿、`npm run build` 成功且 `dist/` 中无任何外部 CDN URL、CSS 独立抽离无 FOUC。

### Phase P3：真实浏览器交互与视觉验收
- 启动 `rust-pdf` + 前端服务，用浏览器工具 / Playwright 真实打开并截屏审稿（浅色 + 深色）：
  1. 点击「载入示例」，确认 3 页 PDF 清晰渲染、缩略图完整、Console 0 Error；
  2. 测试全文搜索高亮跳转、缩放切换；
  3. 在第 1 页添加荧光笔高亮 + 中文文字批注 + 旋转第 2 页 90°，测试撤销/重做；
  4. 点击导出 `.pdf` 并将导出的 PDF 重新加载进编辑器，验证批注与页面旋转均已无损固化！

### Phase P4：QuickAgent 随包打包与收尾
- 实现并运行 `scripts/bundle-quickagent.sh`，生成 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/pdf/`；
- 校验 `plugin.json`、`SKILL.md`、`page/index.html`、`bin/pdf-server` 合规且总大小紧凑；
- 在 `/home/goodtime/project/pdf-editor-engine` 提交清晰中文 commit（暂不自动 push 远端，留给用户验收）。
