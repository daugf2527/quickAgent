# docx-editor-engine

共用同一套事务与历史内核的 Word 和 Markdown 编辑器，可独立运行，也可作为 QuickAgent 随包插件。

## 本地开发

需要 Node.js 22+、npm、支持 Rust 2024 edition 的 Rust/Cargo。打包脚本使用 Bash 和 GNU Coreutils；release 二进制按构建机平台生成。

```sh
npm ci
npm run backend  # 127.0.0.1:8081
```

另开终端：

```sh
npm run dev  # http://127.0.0.1:5173/
```

Rust 服务接受 `BIND=主机:端口`，也可以用 `BIND=主机` 和 `PORT` 分开设置。Vite 开发与预览默认把 `/api` 代理到 `127.0.0.1:8081`。生产页面从入口 HTML 加载独立 CSS，并使用相对静态资源路径。作为 QuickAgent 页面运行时，自动使用所属插件的同源 `local-api`，不用额外常驻服务。

## QuickAgent 打包

```sh
./scripts/bundle-quickagent.sh
./scripts/bundle-quickagent.sh /path/to/quickagent/bundled_plugins/word
```

默认部署到 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/word`。脚本先构建前端和 Rust release，再校验清单、技能、HTML/CSS/JS 和工具入口，最后替换目标中的 Word 插件；它不会覆盖不相关的非空目录。输出为 `plugin.json`、`SKILL.md`、`bin/word-server` 和 `page/`。重启支持 `bundled_plugins` 的 QuickAgent 后，从左侧「办公创作台」打开「Word 编辑器」。已有用户配置中的停用状态不会被打包脚本改写。

QuickAgent 为本地服务分配端口。工具由宿主以 `bin/word-server --tool` 按次执行，使用 JSON-RPC 2.0；文件路径限于宿主提供的工作区。读取结果可分页，单次 stdout 不超过 200 KiB。编辑器中的未导出更改不会自动写入工作区文件。

## 外部排版引擎导出 PDF（`word__export_typeset_pdf`）

在原有 OOXML `.docx` 导出之外，可选通过自建 Typst 或 XeLaTeX(LaTeX) 后端把同一套 `Document` AST 直接排版编译为 PDF：

- `engine`: `"typst"` / `"latex"` / `"both"`，`outputPath` / `outputPrefix` 指定输出位置（默认不覆盖，可设置 `overwrite: true`）。
- `profile`: `"compat"` 严格按 AST 元素排版；`"pro"` 开启三线表并支持 `extraBlocks` 中的 `code_block`、`math_block`、`caption` 等扩展块。
- `includeToc: true` 生成带真实页码的原生目录；同时把 `Page.headerText`、`footerText`、`showPageNumbers`、`watermarkText`、`backgroundColor` 直接渲染到 PDF（原版 OOXML 写回目前只写页面尺寸和边距）。
- HTTP 本地服务提供 `POST /api/docx/export_pdf`（请求体传 `document` 或 `blocks`），直接返回 `application/pdf`。
- 运行依赖：Typst 默认调用 `python` 加载 `typst` Python 包（可用 `PYTHON_BIN` 或 `TYPST_BIN` 覆盖）；LaTeX 调用 PATH 中的 `xelatex`（可用 `XELATEX_BIN` 覆盖）。原版 `.docx` 工具不受影响。

## 复用通用内核

`packages/editor-core` 不依赖 Word。纯文本编辑器可直接复用 `TextBufferAdapter`、可逆的 `TextReplaceOp` 和 UTF-16 行列索引；其它模型可实现自己的 `DocumentAdapter`。把适配器和初始文档传给 `EditorStore`，直接获得修订、撤销/重做与脏状态。`CommandRegistry`、`Keymap`、搜索装饰和 Workbench 布局也可复用；PieceTable、语法分析、虚拟行视口仍由代码编辑器自己实现。

`packages/word-editor` 只负责 Word AST、可逆操作和纸面编辑界面；`rust-docx` 负责文件容器、OOXML 增量写回、HTTP 和工具。未改动的文档返回原始文件，编辑后保留未识别的包部件。编辑视图只展示支持的 OOXML 特性，不等同于 Word 的全量排版；不能安全改写的复杂结构会报错。

## 验证

```sh
npm run typecheck
npm test
npm run build
RUSTFLAGS=-Dwarnings cargo test --locked --manifest-path rust-docx/Cargo.toml
```

保留 Rust 服务和 Vite 开发页运行后，执行 `npm run test:browser`。使用 Playwright Chromium（`npx playwright install chromium`），或者设置 `CHROME_PATH` 指向现有 Chrome。测试会下载并重新导入实际 `.docx`，逐项比对内容和样式。

运行 `npm run preview` 后，可设置 `WORD_URL=http://127.0.0.1:4173/ WORD_PRODUCTION=1` 执行同一脚本；测试会故意延迟 CSS 并验证首次内容绘制不会早于样式加载。使用 `WORD_HOST=1` 并把 `WORD_URL` 指向 QuickAgent 的 `/agent/` 页面，可在真实插件 iframe 内运行编辑与往返用例。

## Markdown 编辑器

`npm run dev:md` 启动开发页（127.0.0.1:5174）；`npm run build:md` 后用 `npm run preview:md` 启动生产预览（127.0.0.1:4174）。生产预览运行时可执行 `npm run test:browser:md`，也可以用 `CHROME_PATH` 指定 Chrome、用 `MD_SCREENSHOTS` 输出视觉验收图；`MD_HOST=1` 和 `MD_URL` 用于 QuickAgent 的 /agent/ 页面。

`./scripts/bundle-markdown.sh` 默认部署到 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/markdown`，也接受显式目标路径。重启 QuickAgent 后，可从「办公创作台」打开「Markdown 编辑器」。此包只有静态资源、无需配置本地服务。预览不执行原始 HTML、不自动请求网络图片；导出的 HTML 包含内联 SVG 与数学字体，可离线打开。导入 UTF-8 文档保留 BOM 和首个换行符类型，混用的换行符会统一为该类型。
