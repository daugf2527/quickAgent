# `packages/markdown-editor` 架构与分阶段实施计划

> **目标仓库**：`/home/goodtime/project/docx-editor-engine`（与 `packages/editor-core`、`packages/word-editor` 同仓协作，验证「一核多端」）
> **宿主集成目标**：QuickAgent 模块化随包插件 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/markdown/`（纯静态前端、**0 后台常驻进程**、放入即自动点亮「办公创作台」的 Markdown 卡片）。

---

## 1. 架构目标：补全通用内核的「纯文本路线」

目前 `packages/editor-core` 已通过 `packages/word-editor` 验证了**树形块级文档**路线。本次新增的 **Markdown 编辑器**将同步在 `packages/editor-core` 沉淀通用的 **纯文本缓冲适配层（`TextBufferAdapter`）**，未来如果要长出 VS Code 风格代码编辑器，可直接复用这一层：

```mermaid
flowchart TB
    subgraph Core["packages/editor-core（@quick-editor/core）"]
        Store["EditorStore / HistoryStack / CommandRegistry / Decorations / Search"]
        TextBuf["新增 text-buffer.ts（零 Markdown 耦合）\nTextDoc / TextReplaceOp / 行列索引 / mapSelection / findMatches"]
    end

    Word["packages/word-editor（已有，保持 100% 兼容）\n块树 AST + A4 画布 + rust-docx"]
    Md["新增 packages/markdown-editor（@quick-editor/markdown）\n双栏写作台 + GFM/KaTeX/Mermaid + 双向任务列表"]
    Code["未来扩展：packages/code-editor\n直接复用 TextBufferAdapter + 语法高亮"]

    Store --> Word
    Store --> TextBuf
    TextBuf --> Md
    TextBuf -.-> Code
```

---

## 2. 目录与包规划

```text
/home/goodtime/project/docx-editor-engine/
├── package.json                          # 根脚本补充 dev:md / build:md / preview:md，build 全量构建 word + markdown
├── docs/PLAN_MARKDOWN.md                 # 本实施计划
├── packages/
│   ├── editor-core/
│   │   ├── src/
│   │   │   ├── index.ts                  # 导出 text-buffer
│   │   │   └── text-buffer.ts            # 新增：通用纯文本 DocumentAdapter<TextDoc, TextReplaceOp, TextSelection>
│   │   └── tests/
│   │       └── text-buffer.test.ts       # 新增：插入/删除/替换、撤销重做、选区映射、行列互转、查找单测
│   │
│   └── markdown-editor/                  # 新增包：@quick-editor/markdown
│       ├── package.json                  # 依赖 @quick-editor/core；前端渲染库全部本地打包，禁止外链 CDN
│       ├── tsconfig.json
│       ├── vite.config.ts                # base: "./"，独立抽离 CSS，禁止 FOUC
│       ├── index.html
│       ├── public/markdown.svg
│       ├── src/
│       │   ├── main.ts                   # 装配 EditorStore + CommandRegistry + Workbench + 快捷键
│       │   ├── markdown-adapter.ts       # 基于 TextBufferAdapter 扩展 Markdown 大纲（忽略围栏代码块内 #）与字数/阅读时长统计
│       │   ├── formatting.ts             # 格式命令（加粗/斜体/删除线/行内代码/代码块/链接/标题/列表/任务列表/表格/缩进/回车续行）
│       │   ├── renderer.ts               # 安全 HTML 渲染：GFM + 代码高亮 + KaTeX 公式 + Mermaid 图表 + 任务复选框行号映射
│       │   ├── sample-doc.ts             # 内置高质量中文示例文档（含大纲、GFM 表格、可勾选任务、代码块、KaTeX、Mermaid）
│       │   ├── components/               # 顶栏工具条、三态视图切换、左侧大纲、查找替换条、底部状态栏
│       │   └── styles/studio.css         # 克制耐看的浅色纸面 + 深色墨韵双主题样式
│       └── tests/
│           ├── markdown-adapter.test.ts  # 围栏内 # 忽略、大纲提取、字数与阅读时长
│           ├── formatting.test.ts        # 格式包裹/反包裹、列表回车续行、Tab 缩进、复选框反向切换
│           └── renderer.test.ts          # GFM 表格/任务列表/公式/Mermaid 占位与 XSS 防护单测
│
└── scripts/
    ├── browser-smoke-md.mjs              # Playwright 真实浏览器冒烟与视觉截屏脚本
    ├── bundle-markdown.sh                # 一键打包成 QuickAgent bundled_plugins/markdown/
    └── quickagent/
        └── markdown-SKILL.md             # 随包 SKILL.md
```

---

## 3. 核心功能与体验细则

### 3.1 通用纯文本内核（`packages/editor-core/src/text-buffer.ts`）
- **严格零 Markdown 耦合**：仅处理纯文本、UTF-16 偏移与行列映射；
- `TextDoc`: `{ text: string; title: string }`（纯不可变对象）；
- `TextReplaceOp`: `{ type: 'replace'; start: number; end: number; text: string }`（天然可逆，自动生成 `inverseOps`）；
- `TextSelection`: `{ start: number; end: number }`，实现 `mapSelection(sel, ops)`，在编辑与撤销/重做后精准还原光标与选区；
- 提供 `offsetToLineCol(text, offset)`、`lineColToOffset(text, line, col)`、`findMatches(doc, query, options)`、`replaceAllOp(doc, query, replacement, options)`。

### 3.2 Markdown 编辑器体验（`packages/markdown-editor`）
1. **三种视图模式**：
   - `编辑`（纯写作专注模式）
   - `分屏`（默认：左侧源码编辑 + 右侧实时渲染，支持比例同步滚动）
   - `预览`（居中纸张阅读模式）
2. **左侧实时大纲（可折叠）**：
   - 自动解析 H1–H6（严格跳过 ` ``` ` / ` ~~~ ` 围栏代码块里的 `#` 注释）；
   - 点击大纲条目同时平滑定位源码光标与右侧预览对应标题。
3. **富渲染能力（全离线打包，零外部 CDN）**：
   - **GFM**：表格、删除线、引用、分割线、GitHub 风格提示块（`> [!NOTE]` / `> [!TIP]` / `> [!WARNING]`）；
   - **双向可交互任务列表**：在预览区直接勾选复选框，会通过 `EditorStore.dispatch` 精确修改源码对应行的 `- [ ]` ↔ `- [x]`，并支持 `Ctrl+Z` 撤销！
   - **代码块**：语言标签 + 语法高亮 + 一键复制按钮；
   - **KaTeX 数学公式**：行内 `$...$` 与块级 `$$...$$`（本地打包字体与 CSS）；
   - **Mermaid 图表**：` ```mermaid ` 渲染为内联 SVG；语法不完整/出错时渲染友好错误提示卡片而不阻塞编辑；
   - **安全防护**：严禁渲染未净化的 `<script>` / `onerror=` 等危险 HTML（使用严格白名单或 `DOMPurify` / 安全渲染配置）。
4. **顺手的写作交互**：
   - 顶栏按钮 + 快捷键：`Ctrl+B`（加粗）、`Ctrl+I`（斜体）、`Ctrl+Shift+X`（删除线）、`` Ctrl+` ``（行内代码）、`Ctrl+K`（链接）、`Ctrl+1/2/3`（标题）、`Ctrl+Z` / `Ctrl+Shift+Z`（撤销/重做，连续输入自动合并）、`Ctrl+F` / `Ctrl+H`（查找与替换）、`Ctrl+S`（导出 `.md`）；
   - `Tab` / `Shift+Tab` 缩进与反缩进；`Enter` 自动续写无序/有序/任务列表（空列表项回车自动退出列表）；
   - 文件操作：**新建空白**、**载入示例**、**打开/拖入 `.md` / `.markdown` / `.txt`**、**导出 `.md`**、**导出独立 `.html`**；
   - **浅色 / 深色双主题切换**，界面清爽克制（类似 Typora + Apple Notes 质感，独立 CSS 无 FOUC）。

### 3.3 QuickAgent 随包协议（`scripts/bundle-markdown.sh`）
- 目标目录默认：`/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/markdown`；
- `plugin.json`：
  ```json
  {
    "version": 1,
    "id": "markdown",
    "library": "markdown",
    "title": "Markdown 编辑器",
    "enabled_by_default": true,
    "skill": "SKILL.md",
    "pages": [
      {
        "id": "studio",
        "title": "Markdown 编辑器",
        "entry": "page/index.html",
        "renderer": "html"
      }
    ]
  }
  ```
- 无需 `local_service`，0 后台进程内存开销；
- 校验 `SKILL.md` YAML frontmatter `name: markdown` 与 `description` 非空，且 `page/index.html` 所有引用均为相对路径 `./assets/...`。

---

## 4. 分阶段实施路线与验收闸门

### Phase M1：通用纯文本内核 `packages/editor-core/src/text-buffer.ts`
- 实现 `TextBufferAdapter` 与偏移/行列工具函数，导出自 `@quick-editor/core`；
- **闸门**：`packages/editor-core/src/` 依然保持零 Word / 零 Markdown 耦合；`vitest` 新增单测全绿，原有 `word-editor` 测试 100% 不受影响。

### Phase M2：Markdown 编辑器前端 `packages/markdown-editor`
- 实现 `markdown-adapter.ts`、`formatting.ts`、`renderer.ts`（GFM + 代码高亮 + KaTeX + Mermaid + XSS 净化 + 双向复选框）、`sample-doc.ts` 与完整浅/深色 UI；
- **闸门**：
  - `npm run typecheck`（覆盖 `core`、`word`、`markdown` 三包）0 错误；
  - `npm test` 全部单测通过；
  - `npm run build` 同时构建 `@quick-editor/word` 与 `@quick-editor/markdown` 成功且无外链 CDN。

### Phase M3：真实浏览器交互与视觉验收
- 运行本地预览服务，使用浏览器工具 / Playwright 脚本真实打开页面并截屏视觉审稿（浅色分屏 + 深色模式）：
  1. 载入示例文档，确认标题、GFM 表格、语法高亮代码块、KaTeX 公式、Mermaid 图表全部正确渲染，Console 0 Error；
  2. 测试大纲点击跳转、三态视图切换（编辑/分屏/预览）；
  3. 测试在预览区点击复选框反向同步源码，再按撤销/重做确认状态准确还原；
  4. 测试工具栏加粗、查找替换、导出 `.md` 与重新载入往返一致。

### Phase M4：QuickAgent 随包打包与收尾
- 编写并执行 `scripts/bundle-markdown.sh`，生成 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/markdown/`；
- 核对产物结构（`plugin.json`、`SKILL.md`、`page/index.html`、`page/assets/*`）与总体积；
- 在 `/home/goodtime/project/docx-editor-engine` 提交清晰中文 commit（暂不自动 push 远端，留给用户验收）。
