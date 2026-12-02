# PLAN: 外置 Iced 原生插件 UI 协议与首批三大 Studio（Markdown / DB / PDF）

## 1. 架构理念：主 Agent 保持极简，每个插件独立拥有「Web + 原生 Iced」双 UI

对标 WPS 等专业生产力套件同时提供**原生桌面渲染视图**与**Web 渲染视图**的架构思路，本方案坚持严格解耦：

- **主 Agent（`codex-workspace-mcp` + `desktop-iced`）零业务逻辑耦合**：
  主程序不引入任何数据库驱动、PDF 渲染库、Word/PPT/Excel 排版引擎，也不把插件 UI 静态写死在 `desktop-iced` 中；主程序只定义**统一的插件发现、启动、主题同步、AI 上下文联动协议**。
- **每个插件项目独立自治（1 套后端 + 2 套前端）**：
  每个插件包（`bundled_plugins/<id>/` 或外部安装的插件目录）同时交付 Web UI 与原生 Iced UI：
  ```text
  bundled_plugins/<id>/
    plugin.json           # 同时声明 html 与 iced 两种 renderer
    SKILL.md              # Agent 技能说明
    page/index.html       # Web UI（浏览器 / 远程访问）
    bin/<id>-server       # 可选：插件本地后端服务（db-server / pdf-server / word-server ...）
    bin/<id>-iced         # 原生 Iced UI 独立可执行文件（Windows 为 .exe）
  ```
- **进程级隔离 + 动态安装演进**：
  - 任意插件升级或新增原生 UI（包括未来的 `word-iced`、`excel-iced`、`ppt-iced`），只需更新对应插件包，**主 Agent 一行代码无需改动**；
  - 插件 UI 崩溃绝不拖垮主 Agent 进程；
  - Rust/Iced 无需碰不稳定的动态 `.so`/`.dll` ABI，彻底跨平台兼容 Linux / Windows / macOS。

---

## 2. Phase 0：宿主通用外置 Iced UI 协议与共享 SDK

### 2.1 扩展插件清单协议（`plugin.json`）
在 [src/server/plugin_protocol.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/server/plugin_protocol.rs#L88-L96) 与 [src/server/skill_packages.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/server/skill_packages.rs#L162) 扩展 `Page.renderer` 支持 `"iced"`：

```json
{
  "pages": [
    {
      "id": "studio",
      "title": "数据库",
      "entry": "page/index.html",
      "renderer": "html"
    },
    {
      "id": "studio-iced",
      "title": "数据库（原生）",
      "entry": "bin/db-iced",
      "renderer": "iced"
    }
  ]
}
```

- 校验规则：当 `page.renderer == "iced"` 时，`entry` 必须位于插件包目录边界内（禁止 `..` 逃逸），Windows 下自动兼容补齐 `.exe` 后缀；
- 若用户未编译或未打包 `bin/<id>-iced`，目录校验可做“软降级”（仅标记原生 UI 不可用，继续提供 `html` 页面，不阻断插件加载）。

### 2.2 统一宿主↔外置 Iced UI 启动与通信契约
内核新增通用端点 `POST /agent/skill-packages/{id}/open-native-ui`（与前端点击行为解耦），启动外置 `bin/<id>-iced` 时传入标准参数：

1. **标准启动参数 / 环境变量**：
   - `--kernel-url http://127.0.0.1:<port>`：当前运行的 QuickAgent 内核地址
   - `--plugin-id <id>`：自身插件 ID（通过 `/agent/skill-packages/<id>/local-api/{*path}` 访问自身 `local_service`）
   - `--workspace <abs_path>`：当前工作区绝对路径（经 `strip_verbatim_prefix` 规范化）
   - `--file <rel_or_abs_path>`：可选，直接打开的目标文件
   - `--theme <pure_white|warm_paper|dark>`：初始主题，与主窗口保持一致
   - 环境变量 `QUICKAGENT_TOKEN`：内核会话令牌（避免出现在 `ps` 命令行参数中）
2. **单实例复用协议**：
   - 若同一 `(plugin_id, workspace)` 的原生 Iced 窗口已在运行，内核通过统一 SSE 事件总线向其下发 `native_ui/open_target`（如切换文件、置顶聚焦窗口），避免重复弹出多个空窗口。
3. **Web 与 Iced 共用同一套双向联动总线**：
   - **UI → 主 Agent**：`POST /agent/skill-packages/{id}/studio-context` 上报当前打开文件、选中的表/列/页码/章节，让主窗口右侧 `CodeChatDock` 实时感知用户焦点；
   - **Agent 工具 → UI（SSE）**：`db.focus_view`、`pdf.jump_page`、`markdown.reveal_line`、`word.focus_block`、`theme/changed` 等事件通过内核 SSE 广播，**无论用户开的是 Web 还是 Iced 窗口，AI 指令都能实时驱动视图高亮/跳转**。
4. **跨平台规范（遵循 `AGENTS.md`）**：
   - 所有外置 `*-iced` 二进制在 Windows 入口声明 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`，内核拉起子进程时 Windows 设置 `CREATE_NO_WINDOW`（`0x08000000`）；
   - 所有路径返回与传输统一经过 `strip_verbatim_prefix` 并归一化 POSIX `/` 相对路径。

### 2.3 桌面端 `desktop-iced` 通用入口升级
- [desktop-iced/src/kernel.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/kernel.rs) 读取 `studio_catalog` 时同时识别 `has_native_iced` 与 `has_web_page`；
- [desktop-iced/src/views/extra_views.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/views/extra_views.rs#L902) 的 Office 创作台卡片：
  - 若插件带有 `renderer: "iced"`：主按钮为 **「原生打开」**（直接唤起外置 `bin/<id>-iced`），次按钮保留 **「Web ↗」**（系统浏览器打开）；
  - 若插件暂未提供 `iced` 端（如过渡期的 Word / PPT / Excel）：保持 **「Web 编辑器 ↗」** 与系统应用打开。
- 双击工作区或聊天中的 `.md` / `.pdf` / `.sqlite` 链接时，可在设置中配置“原生 Studio 优先”或“右侧轻预览”。

### 2.4 抽出共享轻量 SDK：`crates/quickagent-iced-sdk`
为了让所有外置插件项目都能快速写出视觉统一、零重复造轮子的 Iced 界面，从 `desktop-iced` 中抽出一份精简 SDK crate（可作为独立仓库或 Cargo path/git 依赖供各插件仓引用）：
- **Pure-Paper 设计系统**：`Palette`（PureWhite / WarmPaper / Dark）、标准按钮/卡片/滚动条样式、中英文字体配置与图标集；
- **通用核心控件**：`NumberedEditor`（带行号吸附原生编辑器）、`markdown_view`（原生 Markdown 渲染器）、`vertical_pair` / `horizontal_viewport` 布局原语；
- **内核桥接客户端 `KernelStudioClient`**：封装 `/agent/skill-packages/{id}/local-api/...`、工作区文件读写、SSE 主题与 `focus_view` 订阅、`studio-context` 上报；
- **内置 `--headless-repl` 离屏协议基座**：让每一个外置 `*-iced` 二进制天生兼容 QuickAgent 的 `headless_ui.*` 工具（`headless_ui.open({ binary: "bundled_plugins/<id>/bin/<id>-iced" })`），AI 改完任意插件 Iced UI 都能零窗口自动截屏自检！

---

## 3. Phase 1：外置 Markdown 原生 Iced Studio（黄金样板）

- **所在项目**：`markdown` 插件项目 → 产出 `bundled_plugins/markdown/bin/markdown-iced`（无独立后端，直接复用内核工作区文档 API）。
- **核心界面与功能**：
  1. **三段式布局**：左栏自动提取 H1–H6 目录大纲（点击平滑跳行）；中栏 `NumberedEditor`（Markdown 语法着色、`Ctrl/Cmd+S` 保存、脏点标记、行号高亮）；右栏原生 `markdown_view` 实时预览。
  2. **视图切换**：支持「纯编辑 / 左右分屏 / 纯预览」三态一键切换，支持亮/暗主题与主 Agent 实时同步。
  3. **AI 联动**：上报当前文件与光标所在章节给 `studio-context`；接收 `markdown.reveal_line` 跳转高亮；文件被 Agent 修改后自动热刷新（若本地有未保存修改则提示冲突合并）。
- **验收标准**：通过 `headless_ui` 验证三态布局、中文排版、亮暗主题切换、保存后热更新与目录跳转。

---

## 4. Phase 2：外置数据库 DB 原生 Iced Studio

- **所在项目**：`db` 插件项目 → 产出 `bundled_plugins/db/bin/db-iced`（直接调用现有 `db-server` 经内核代理的 `/agent/skill-packages/db/local-api/...` 接口）。
- **核心界面与功能**：
  1. **左侧连接与 Schema 树**：展示已保存的 SQLite / MySQL / PostgreSQL 连接与工作区自动发现的 `.db`/`.sqlite` 文件，展开库 → 表/视图 → 列类型/主键/索引；支持新建与测试连接弹窗。
  2. **右上 SQL 编辑器**：多标签页 `NumberedEditor`（SQL 语法高亮、`Ctrl/Cmd+Enter` 执行全文或选中片段、只读/写保护确认提示、历史查询记录）。
  3. **右下虚拟滚动结果网格 + Explain 面板**：
     - 虚拟滚动表格支持大结果集流畅浏览、列排序、单元格/整行复制、NULL 清晰标记、分页加载、`EXPLAIN` 查询计划视图；
     - 一键调用 `db-server` 导入/导出 `.xlsx`。
  4. **AI 双向联动**：
     - 点击选中整列 / 整行 / 区域时自动上报 `studio-context` 给主 Agent 伴随聊天；
     - 监听内核 SSE 的 `db.focus_view` 事件，实时高亮 AI 指定的列/行/单元格。
- **验收标准**：对接真实 SQLite 测试库跑通连库 → 查表结构 → 执行 SQL → 虚拟滚动 → `db.focus_view` 高亮，并用 `headless_ui` 验亮暗主题与网格对齐。

---

## 5. Phase 3：外置 PDF 原生 Iced Studio

- **所在项目**：`pdf` 插件项目 → 产出 `bundled_plugins/pdf/bin/pdf-iced`（直接调用现有 `pdf-server` 经内核代理的 `/agent/skill-packages/pdf/local-api/...` 接口）。
- **核心界面与功能**：
  1. **左侧导航栏**：「页面缩略图 / 文档目录大纲 / 搜索结果」三标签切换，按需懒加载缩略图。
  2. **中央高清分页画布**：
     - 按当前缩放倍率 + 屏幕 DPI 向 `pdf-server` 请求清晰页图（LRU 缓存临近页，翻页零闪烁）；
     - 支持缩放（50%–300%、适合宽度、适合整页）、旋转、输入页码跳转、双页/连续滚动切换；
     - 在画布上层叠加搜索命中高亮框与批注标记层（支持框选添加注释并调用 `pdf__add_annotations` 写回）。
  3. **常用文档工具条**：调用 `pdf-server` 完成快速拆分页面、合并多个 PDF、旋转/删除页、提取当前页文本。
  4. **AI 双向联动**：上报当前打开文件与可见页码范围到 `studio-context`；响应 AI 的跳页/高亮定位事件。
- **验收标准**：测试多页中英文 PDF 渲染清晰度（1.25x/2.0x HiDPI）、翻页内存占用稳定、搜索高亮叠加准确，并用 `headless_ui` 完成视觉验收。

---

## 6. Phase 4：未来重型办公原生演进路线（Word / Excel / PPT）

得益于 Phase 0 建立的外置协议与 `quickagent-iced-sdk`，后续三大重型插件无需改动主 Agent 架构，各自在独立仓库按需演进原生桌面端（类 WPS 双渲染视图模式）：

- **`bundled_plugins/excel/bin/excel-iced`**：基于 Iced `Canvas` 实现高性能虚拟电子表格网格（Sheet 切换、选区/公式栏、`excel.focus_view` 联动、百万行流畅滚动），后端复用 `excel-server`。
- **`bundled_plugins/word/bin/word-iced`**：基于 `word-server` 的结构化块模型，分两步演进——先做原生块级大纲/审阅/高保真页面预览，再逐步引入自研分页流式富文本编辑引擎（独立解决段内混排、表格、浮动图、IME 光标），同时保留 Web 版并行运行。
- **`bundled_plugins/ppt/bin/ppt-iced`**：复用 `ppt-font-server` 与矢量渲染管线，先做原生幻灯片缩略图 + 高清矢量预览 + 备注/AI 联动，再逐步演进交互式画布编辑。

---

## 7. 推荐推进顺序与里程碑

| 里程碑 | 交付物 | 范围 |
|---|---|---|
| **M0（基建）** | `plugin.json` `renderer: "iced"` 协议 + 内核 `open-native-ui` & SSE 联动总线 + `desktop-iced` 原生优先入口 + `quickagent-iced-sdk` | 主仓（`codex-workspace-mcp` + `desktop-iced`） |
| **M1（样板）** | `markdown-iced` 外置原生编辑器，完整跑通打包、单实例唤醒、主题同步、`studio-context` 与 `headless_ui` 自检 | `markdown` 插件仓 |
| **M2（高价值）** | `db-iced` 外置原生数据库工作台（复用 `db-server`） | `db` 插件仓 |
| **M3（高价值）** | `pdf-iced` 外置原生 PDF 阅读与批注器（复用 `pdf-server`） | `pdf` 插件仓 |
| **M4（长线）** | `excel-iced` → `word-iced` → `ppt-iced` 各自在插件仓独立迭代 | 各办公插件仓 |
