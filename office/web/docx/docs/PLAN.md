# `docx-editor-engine` 架构与分阶段实施计划

> **目标仓库**：`/home/goodtime/project/docx-editor-engine`（远端：`https://github.com/hahaliangchen/docx-editer-engine.git`）
> **宿主集成目标**：QuickAgent 模块化随包插件 `bundled_plugins/word/`（自动发现、自动启用、左侧 `CodexDock` 自动出现 Word 图标、无 FOUC 闪屏）。

---

## 1. 核心设计原则：通用编辑器内核 + 领域适配层

Word（富文本流式块树）与 VS Code（行/PieceTable 文本缓冲）在**内核层高度一致**，在**文档数据结构与视口渲染层必须解耦**。项目采用 Monorepo 分层结构，保证后续扩展代码编辑器 / Markdown 编辑器时，内核 100% 复用、零改造：

```mermaid
flowchart TB
    subgraph Core["packages/editor-core（通用编辑器内核，零领域依赖）"]
        Store["DocumentStore&lt;Doc, Op&gt;\n修订号 / 原子事务 / 无损 Undo-Redo / 脏状态"]
        Sel["Selection &amp; Anchor\n统一节点/偏移寻址（人机共用）"]
        Cmd["CommandRegistry &amp; Keymap\n声明式命令 / 快捷键 / 工具栏绑定"]
        Deco["DecorationLayer\n搜索命中 / 选区 / AI Diff 高亮批注"]
        Shell["WorkbenchShell\n顶栏 / 左侧导航 / 主画布 / 状态栏 / 无闪屏加载态"]
    end

    subgraph Word["packages/word-editor（适配层 #1：Word .docx）"]
        Adapter["WordDocumentAdapter\n实现 DocumentAdapter&lt;DocxAst, WordOp&gt;"]
        Canvas["A4 WordSurface\n流式纸张所见即所得画布 + 表格/列表/图片"]
        Inspector["格式工具栏 + 文档大纲 + 查找替换 + AI 调试面板"]
    end

    subgraph Rust["rust-docx（纯 Rust .docx 引擎 + 本地服务 + AI 工具）"]
        Codec["OOXML Codec (zip + quick-xml)\n无损解析与增量写回，保留未知 XML 部件与关系"]
        Http["axum local_service\n读 BIND/PORT，提供 /api/health /parse /export /apply /fonts"]
        Cli["JSON-RPC command_tools\n供 QuickAgent AI 直接操作本地 .docx 文件"]
    end

    Future["未来扩展：packages/code-editor\nPieceTable + Tree-sitter + 虚拟行视口"]

    Core --> Word
    Core -.-> Future
    Word <-->|HTTP / local-api| Rust
```

---

## 2. 目录结构规范

```text
/home/goodtime/project/docx-editor-engine/
├── package.json                      # npm workspaces: packages/editor-core, packages/word-editor
├── tsconfig.base.json
├── README.md
├── packages/
│   ├── editor-core/                  # 通用内核（可独立测试，无 DOM 强耦合内核 + 轻量 UI Shell）
│   │   ├── package.json
│   │   ├── src/
│   │   │   ├── index.ts
│   │   │   ├── adapter.ts            # DocumentAdapter<Doc, Op, Selection, OutlineItem> 接口
│   │   │   ├── store.ts              # EditorStore: dispatch(tx), undo, redo, revision, dirty, subscribe
│   │   │   ├── history.ts            # 事务栈 + 连续输入合并窗口（coalesceWindowMs）
│   │   │   ├── commands.ts           # CommandRegistry + 快捷键解析/分发（Ctrl+Z/Y/S/F 等）
│   │   │   ├── decorations.ts        # DecorationStore（搜索高亮 / AI 修改标记 / 诊断）
│   │   │   ├── search.ts             # 通用查找替换控制器接口
│   │   │   └── shell.ts / shell.css  # WorkbenchShell 通用布局与主题变量
│   │   └── tests/
│   │       ├── store.test.ts         # 事务、撤销/重做、合并、冲突校验单测
│   │       └── commands.test.ts      # 命令与快捷键分发单测
│   │
│   └── word-editor/                  # Word (.docx) 编辑器前端（Vite + TypeScript）
│       ├── package.json
│       ├── vite.config.ts            # 独立抽离 CSS，禁止 style-loader 防止 FOUC，base: "./"
│       ├── index.html
│       ├── src/
│       │   ├── main.ts
│       │   ├── ast.ts                # DocxDocument / Block / Run / Table / Image 类型定义
│       │   ├── adapter.ts            # WordDocumentAdapter（所有 Op 均可逆）
│       │   ├── api-client.ts         # 自动适配独立模式(:8081)与 QuickAgent ../../../local-api/
│       │   ├── sample-doc.ts         # 内置高质量中文示例文档（含标题、样式、列表、表格）
│       │   ├── surface/              # A4 纸张编辑器（块级编辑、Run 样式、表格单元格、图片）
│       │   ├── components/           # 顶栏工具条、大纲树、查找替换栏、字数统计状态栏
│       │   └── styles/
│       └── tests/
│           └── word-adapter.test.ts  # 块增删改、样式切换、表格修改、撤销重做单测
│
├── rust-docx/                        # 纯 Rust .docx 无损引擎（独立 Cargo crate）
│   ├── Cargo.toml                    # axum, tokio, tower-http, zip, quick-xml, serde, serde_json, base64, anyhow
│   └── src/
│       ├── main.rs                   # 双模式入口：默认 HTTP 服务（BIND/PORT）；--tool 走 JSON-RPC stdio
│       ├── ast.rs                    # 稳定 block_id 文档模型（与 TS ast.ts 严格对齐）
│       ├── ooxml/
│       │   ├── mod.rs
│       │   ├── reader.rs             # 解析 document.xml / styles.xml / numbering.xml / rels / media
│       │   ├── writer.rs             # 增量写回新 document.xml + 新增 media + rels + Content_Types；未识别部件原样保留
│       │   └── template.rs           # 从零生成标准合规最小 .docx 骨架（Word/WPS/LibreOffice 零报错）
│       ├── ops.rs                    # 后端语义操作（供 AI 工具与 HTTP 复用）
│       ├── server.rs                 # HTTP 路由：/api/health, /api/docx/parse, /api/docx/export, /api/docx/create
│       └── tool_rpc.rs               # QuickAgent command_tools JSON-RPC 2.0 协议处理
│
└── scripts/
    └── bundle-quickagent.sh          # 一键打包成 QuickAgent bundled_plugins/word/（page/ + bin/word-server + plugin.json + SKILL.md）
```

---

## 3. 核心数据契约与协议边界

### 3.1 通用文档适配接口（`packages/editor-core/src/adapter.ts`）
```ts
export interface TransactionResult<Doc, Op> {
  doc: Doc
  inverseOps: Op[]
}

export interface DocumentAdapter<Doc, Op, Selection = unknown, OutlineItem = unknown> {
  readonly kind: string // 'word-docx' | 'code-text' | ...
  apply(doc: Doc, ops: readonly Op[]): TransactionResult<Doc, Op>
  extractOutline?(doc: Doc): OutlineItem[]
  stats?(doc: Doc): Record<string, number | string>
  findMatches?(doc: Doc, query: string, options?: { caseSensitive?: boolean }): Array<{ id: string; start: number; end: number }>
}
```
> 这样以后新增 `code-editor` 时，只需实现 `CodeDocumentAdapter<TextBuffer, TextEditOp>`，即可直接复用 `EditorStore`、`HistoryStack`、`CommandRegistry`、`DecorationStore`、`WorkbenchShell`。

### 3.2 Word 结构化 AST（Rust 与 TS 严格对齐，稳定 `block_id`）
- `DocxDocument`: `{ version: 1, title, page: { widthMm, heightMm, marginsMm }, blocks: Block[], media: Record<mediaId, { mime, dataBase64 }>, preservedPackageBase64?: string }`
  - `preservedPackageBase64`（或后端 session token）：保存原始 `.docx` 压缩包，用于无损增量导出（保留原页眉/页脚/主题/样式/批注等未知部件）。
- `Block`（每块必有稳定 `id: string`，如 `b_1`, `b_2`）：
  1. `heading`: `{ id, type: "heading", level: 1 | 2 | 3, align, runs: TextRun[] }`
  2. `paragraph`: `{ id, type: "paragraph", align, runs: TextRun[] }`
  3. `list_item`: `{ id, type: "list_item", ordered: boolean, level: number, runs: TextRun[] }`
  4. `table`: `{ id, type: "table", rows: Array<{ id, cells: Array<{ id, blocks: Array<ParagraphBlock> }> }> }`
  5. `image`: `{ id, type: "image", mediaId, widthPx, heightPx, alt }`
  6. `page_break`: `{ id, type: "page_break" }`
- `TextRun`: `{ text: string, bold?: boolean, italic?: boolean, underline?: boolean, strike?: boolean, color?: string, fontSizePt?: number, fontFamily?: string }`

### 3.3 QuickAgent 随包插件协议（严格遵守宿主规范）
- `bundled_plugins/word/plugin.json`：
  - `version: 1`, `id: "word"`, `library: "word"`, `title: "Word 编辑器"`, `enabled_by_default: true`
  - `skill: "SKILL.md"`
  - `pages: [{ id: "studio", title: "Word 编辑器", entry: "page/index.html", renderer: "html" }]`
  - `local_service: { program: "bin/word-server" }`（监听 `BIND` / `PORT` 环境变量）
  - `tools` + `command_tools`（均指向 `bin/word-server --tool`，遵守 QuickAgent JSON-RPC 2.0 规范，单次输出严格 <= 200 KiB，超长内容分页返回）：
    1. `word__get_outline`：读取 `.docx` 标题树、总字数、块数与表格数
    2. `word__read_blocks`：按 `start_index`/`limit` 或 `block_ids` 分页读取结构化块
    3. `word__replace_block`：按 `block_id` 替换段落/标题/列表内容与样式
    4. `word__insert_blocks`：在指定 `after_block_id` 后批量插入块（`null` 表示开头）
    5. `word__delete_blocks`：按 `block_id` 列表删除块
    6. `word__update_table_cell`：按 `table_id + row + col` 修改表格单元格
    7. `word__search_replace`：查找替换（支持预览 `dry_run` 与实际写回）
    8. `word__create_docx`：从结构化标题/段落/列表/表格一键创建新 `.docx` 文件
- **前端路由自适应**：
  - 当页面运行在 QuickAgent iframe（`window.location.pathname` 包含 `/agent/skill-packages/`）时，`api-client.ts` 自动请求相对路径 `../../../local-api/api/...`；
  - 独立开发/预览时请求同源 `/api/...`（Vite dev proxy 转发至 `127.0.0.1:8081`）。

---

## 4. 分阶段实施路线与验收闸门

### Phase W1：通用编辑器内核 `packages/editor-core`
- **交付物**：Monorepo 初始化 + `editor-core`（`DocumentAdapter`、`EditorStore`、可合并事务的 `HistoryStack`、`CommandRegistry` + `Keymap`、`DecorationStore`、`WorkbenchShell` 布局样式）。
- **验证闸门**：
  - `npm --workspace=@quick-editor/core run typecheck` 0 错误；
  - `vitest` 单测覆盖：事务应用、连续输入合并、多步 Undo/Redo、分支清空 Redo 栈、快捷键分发、装饰层增删改。

### Phase W2：纯 Rust `.docx` 无损编解码与服务 `rust-docx`
- **交付物**：
  - `ooxml::template`（最小合规 `.docx` 生成器）+ `ooxml::reader`（解析标题/段落/Run 样式/列表/表格/图片）+ `ooxml::writer`（保留原包未知 XML 部件与关系，增量写回 `word/document.xml`、新增图片、更新 `rels` 与 `[Content_Types].xml`）；
  - `axum` HTTP 服务（`GET /api/health`、`POST /api/docx/parse`、`POST /api/docx/export`、`POST /api/docx/create`），支持 `BIND`/`PORT` 环境变量；
  - `--tool` JSON-RPC 2.0 入口，实现全部 8 个 AI 语义工具（校验路径边界、大输出分页防超 256 KiB 上限）。
- **验证闸门**：
  - `cargo test` 全绿、0 警告：
    - 构造含 H1–H3、粗斜下划线颜色字号、有序/无序列表、多行多列表格、PNG 图片的文档 → 导出 `.docx` → 重新解析校验 AST 100% 往返一致；
    - 保留测试：往 `.docx` 中注入自定义 `word/header1.xml` 与自定义部件 → 修改正文并导出 → 验证未知部件与关系原样存活；
    - 验证全部 8 个 JSON-RPC `command_tools` 的真实 stdio 读写与错误边界；
    - 如本机有 `python3` / `zipfile`，校验导出 ZIP 结构合法性（`[Content_Types].xml`、`_rels/.rels`、`word/document.xml` 均 XML well-formed）。

### Phase W3：Word A4 可视化编辑器前端 `packages/word-editor`
- **交付物**：
  - 基于 `editor-core` 的 `WordDocumentAdapter` 与完整现代极简 A4 纸张编辑器 UI（浅色纸张质感，参考 Apple Pages / 飞书文档克制审美，无花哨渐变）：
    - 顶部工具栏：新建空白、载入示例、打开 `.docx`（支持拖放）、导出 `.docx`（`Ctrl+S`）、撤销/重做（`Ctrl+Z`/`Ctrl+Shift+Z`）、段落类型（正文/H1/H2/H3/列表）、加粗/斜体/下划线/文字颜色/字号/对齐、插入表格、插入图片、查找替换（`Ctrl+F`）；
    - 左侧面板：实时文档大纲（点击平滑滚动定位）+ 可折叠；
    - 中央画布：A4 纸张卡片，所见即所得直接编辑文字、切换块类型、增删表格行列、编辑单元格、插入/删除图片；
    - 底部状态栏：实时字数、段落数、保存状态（已修改 / 已导出）、缩放比例；
  - Vite 生产构建使用独立 CSS 文件 + `base: "./"`，确保首帧无 FOUC 闪屏。
- **验证闸门**：
  - `npm run typecheck` + `vitest` 单测全绿 + `npm run build` 成功；
  - 启动 `rust-docx` + 前端服务，用 `browser` 工具真实打开页面截图自检：
    1. 载入示例文档渲染美观、大纲可点跳；
    2. 实际编辑正文/加粗/改表格单元格 + 撤销重做；
    3. 触发导出 `.docx` 并重新导入校验内容不丢；
    4. 确认 Console 0 Error、无 FOUC。

### Phase W4：QuickAgent 随包打包脚本与真实宿主联调
- **交付物**：
  - `scripts/bundle-quickagent.sh`（接受目标目录参数，默认 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/word`）：构建前端到 `page/`、编译 release `rust-docx` 到 `bin/word-server`、生成合法 `plugin.json` 与 `SKILL.md`；
  - 完整文档 `README.md`（说明通用内核 `editor-core` 如何供未来代码编辑器复用、开发启动方式、打包进 QuickAgent 方式）。
- **验证闸门**：
  - 运行 `scripts/bundle-quickagent.sh` 生成 `bundled_plugins/word/`；
  - 校验 `plugin.json`、`SKILL.md` frontmatter、`page/index.html`、`bin/word-server` 完整合规；
  - 在 `/home/goodtime/project/docx-editor-engine` 提交清晰中文 commit（如需推送由用户确认）。
