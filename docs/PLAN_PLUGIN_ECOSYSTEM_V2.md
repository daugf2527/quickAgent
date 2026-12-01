# QuickAgent 插件体系架构与演进路线（V2 · 去 Cordis 独立化）

> **定位**：QuickAgent 已从早期参考 DeepSeek Harness（DSH）/ Cordis 的实验架构，演进为以 **Rust Agent 内核（`codex-workspace-mcp`）+ 原生跨平台桌面端（`desktop-iced`）+ 声明式外挂插件生态** 为核心的独立 **本地 Agent 操作系统底座**。  
> 本文档记录当前插件体系的能力基线、与 DSH/Cordis 的架构对比、彻底去 DSH/Cordis 清理清单，以及后续演进路线，供后续开发与 Agent 自主迭代直接参考。

---

## 1. 核心定位：App-first 双向控制的外挂体系

市面上常见的插件方案大多只停留在 **MCP 单向工具调用**（Agent 调接口拿结果，没有专业交互界面）或 **前端内嵌模块**（强绑定单一前端框架如 React/Cordis，难以承载重型本地计算引擎）。

QuickAgent 走出的是第三条路线 —— **App-first 双向闭环外挂**：

- **任意独立业务项目均可外挂**：无论是 AI PPT、Excel、Word、PDF、SQLite 数据库，还是 RAG 知识库 + 知识图谱（`rag-kg`），都可以保留自己的专业前端界面、独立存储与重型本地引擎（Rust / Go / Python / Node 均可）。
- **反向驱动共享 Agent 内核**：插件前端/后端通过统一会话与任务协议调用宿主 Agent 内核完成推理、规划、编排与执行；所有插件自动复用宿主的多模型路由、上下文压缩与缓存、审批权限、工作区隔离、文件回滚与跨平台桌面端外壳。
- **能力与上下文可按插件精准裁剪**：通过 `prompt_profile`（`full` / `slim`）与 `host_libraries` 白名单，编程插件拿全量开发能力，知识库/检索类插件走极简协议（只带 `host`/`session` + 插件自身库 + `SKILL.md`），避免提示词臃肿与工具误触发。
- **JS 编排程序即“通用 → 专用”编译器（Program-as-Specialization）**：这是整套体系最稀缺的架构突破。以 `ai-ppt-server`（`resource/ai_skills/ppt-master/programs/produce-page.js`、`visual-check.js`）为标杆：
  - **确定性逻辑写死在 JS 编排层**：动态并发队列（`runPageQueue` 3 路并发 + 单页错误隔离）、HTML 精确源码补丁校验（`editHtmlSource`）、模板槽位绑定（`textRoles`）、失败定向重试与 `stored_revision` 回读验收全部由宿主 JS 虚拟机确定性执行，零幻觉、零 Token 浪费；
  - **创意与判断边界收敛到 `/** @virtual */` 虚函数**：如 `generateSVGContent`、`generatePageContent`、视觉质检只接收结构化 `request`，在隔离的短生命周期上下文里完成创作/审查后立即 GC 释放，不污染主会话窗口；
  - **无缝打通通用与专用壁垒**：面对标准复杂流水线时，通用 Agent 直接挂载插件自带的 `programs/*.js` 瞬间化身为工业级稳定专项 Agent；面对计划外的开放式需求或异常排障时，依然保有通用 Agent 的临场推理与工具编排能力。

---

## 2. 当前能力基线（已落地）

| 能力层 | 核心源码 | 已实现能力 |
| --- | --- | --- |
| 固定贡献协议 | `src/server/plugin_protocol.rs` | 统一 `Manifest`（`id`/`title`/`library`/`skill`/`tools`/`command_tools`/`pages`/`attachment_extensions`/`local_service`/`prompt_profile`/`host_libraries`），内置与外置走同一套注册与权限检查 |
| 纯 Rust 作用域内核 | `src/server/plugin_runtime.rs` | 417 行零外部依赖的树形 Scope、服务依赖声明与卸载 `disposer` 自动清理，托管 `ToolCatalog`/MCP/Skill 包/Desktop/ModelCatalog |
| 插件会话与宿主桥 | `src/server/plugin_sessions.rs`、`src/server/plugin_io.rs` | 插件专属会话创建与流式事件、统一模型列表与权限语义、安全边界校验 |
| 异步任务投递 | `src/server/plugin_jobs.rs` | 长耗时插件任务状态跟踪与结果回传 |
| 独立本地引擎托管 | `bundled_plugins/{ppt,excel,word,pdf,db,markdown}` | 6 大办公与数据引擎以 `local_service` 进程级隔离运行，与主内核解耦 |
| 原生桌面端集成 | `desktop-iced/src/` | 零 React / 零 Cordis，原生按文件类型自动路由（代码→编辑器、图片→灯箱、Office/PDF/DB→插件 Studio），内置插件与 MCP 状态总览面板 |

---

## 3. 与 DSH / Cordis 架构的客观对比

| 维度 | DSH / Cordis 模式 | QuickAgent 现有插件体系 | 优势说明 |
| --- | --- | --- | --- |
| **宿主运行时** | 依赖 Node.js + `@deepseek-ai/cordis` / `cosmokit` | 纯 Rust 原生单二进制内核 + `desktop-iced` 原生桌面端 | 启动更快、内存极低、无 Node 运行时打包负担，Linux/Windows/macOS 一致 |
| **前端耦合度** | 深度绑定 React 与 Cordis 插槽/Fiber 生命周期 | 前端技术栈无关（独立 Web Studio / HTML / 原生页面均可） | 任意现有项目（如 AI PPT、RAG-KG）无需重写 UI 即可接入 |
| **重型引擎隔离** | 偏进程内 JS 模块 | `local_service` 独立子进程 + HTTP/JSON/CommandTool | 单插件崩溃不拖垮主内核，支持 Go/Rust/Python/C++ 任意后端引擎 |
| **上下文与提示词控制** | 偏向通用全量工具注入 | 支持 `prompt_profile: slim / full` + `host_libraries` 精细裁剪 | 检索问答/垂直业务插件更省 Token、延迟更低、幻觉与误调工具显著减少 |
| **多模态与文件工作流** | 需业务自行拼装 | 宿主统一提供文件类型图标路由、附件卡片、灯箱预览、工作区回滚 | 新插件零成本继承完整桌面交互体验 |
| **热插拔依赖图** | Cordis 原生动态依赖图（JS 侧非常成熟） | `plugin_runtime.rs` 已覆盖核心依赖注入与卸载回收 | 若未来需要复杂插件间动态互依赖，可按需在 Rust 层增量扩展 |

> **小结**：在 **Agent + 本地重型垂直应用外挂 + 跨平台桌面端** 这个核心赛道上，QuickAgent 的插件体系已经明显强于 DSH/Cordis；Cordis 仅在“纯 JS 生态内复杂前端插槽动态互依赖”这一窄场景有框架优势，而新桌面端已不再需要这一层。

---

## 4. 彻底去 DSH / 去 Cordis 清理清单（按优先级）

当前 `desktop-iced/`、`bundled_plugins/` 与 `frontend/` 均已实现 **0 外部 DSH/Cordis 依赖**，剩余历史残留集中在以下 3 项，可分阶段平滑清理：

- [x] **P0 · 文案与文档去品牌化**（已完成）
  - `desktop-iced/src/views/extra_views.rs` 两处 `"Cordis 运行时插件"` 文案已改为 `"内置运行时插件"`（对应分隔条变量同步改名 `plugin_col`），`desktop-iced/src/state.rs` 注释同步更新。
  - `src/server/plugin_runtime.rs`、`src/server/plugin_sessions.rs` 的历史注释已改为 QuickAgent 自身术语。
  - 前端命名已清零：`frontend/src/`、`frontend/tests/` 及前端构建配置对 cordis / cosmokit / ui-slots / ui-renderer 零命中（详见 `docs/PLAN_REMOVE_CORDIS.md`）。
- [ ] **P1 · 移除老配置导入兼容**（确认不再迁移 `~/.dsh` 旧配置后执行）
  - 清理 `src/main.rs` 与 `src/server/ai_proxy.rs` 中的 `import_dsh_config` / `DSH_HOME` / `cordis.patch.yml` 读取逻辑，统一以 QuickAgent 自有 `providers.yml` 为唯一配置源。
- [ ] **P2 · 退役旧版 React 前端 `frontend/`**（待 `desktop-iced` 完整替代所有日常场景后执行）
  - [x] 已移除 `frontend/package.json` 中的 `@deepseek-ai/cordis`、`@deepseek-ai/cosmokit`，删除 `frontend/src/cordis/` 与 `frontend/src/dsh/{cordis,ui-slots,ui-renderer}/`；页面承载改为 `frontend/src/host/runtime.tsx` + `frontend/src/plugins/`（纯 React Context + `PluginPagesStore`/`PluginPageManager`）。
  - [ ] 其余 `frontend/src/dsh/` 目录随整个 React 前端退役时一并删除。

---

## 5. 后续插件生态演进路线（日后需要做）

### 阶段 A · 插件接入 SDK、JS 编排模板与极简脚手架（把接入成本压到 30 分钟以内）
- **目标**：让任意一个外部业务项目（无论 Python / Go / Rust / Node）都能照模板半小时挂入 QuickAgent，并把 `ai-ppt-server` 验证成熟的「JS 确定性编排 + `@virtual` 虚函数」固化为标准范式。
- **交付物**：
  - `docs/examples/plugin-starter/` 标准脚手架模板：包含最小 `plugin.json`、`SKILL.md`、`programs/` 编排程序样例（含 `runQueue` 并发队列 + `@virtual` 契约 + 验收回读模板）、`/health` 健康检查、`local_service` 跨平台启动约定，以及 30 行调用宿主会话/流式事件的示例代码。
  - 轻量前端/HTTP 桥接 SDK（纯零依赖 TypeScript/JS 单文件），封装：发起插件会话、订阅 SSE 流、读取当前工作区/附件、回调宿主打开文件预览或灯箱。
  - `quickagent plugin validate <dir>`（或 CLI/UI 校验入口）：一键校验 `plugin.json` schema、路径越界、端口/命令可用性与 `SKILL.md` 格式。

### 阶段 B · 插件间产物接力协议（Artifacts / Handoff）
- **目标**：打破单插件孤岛，实现**多插件流水线协作**。
- **典型场景**：
  - `rag-kg`（知识库检索 + 知识图谱推理）→ 产出结构化大纲/证据包 → 一键交给 `ppt` 插件生成演示文稿；
  - `db` / `excel` 插件分析完报表数据 → 产出图表与结论 JSON → 一键交给 `word` 或 `daily-report` 生成正式报告；
  - 主对话 Agent 生成代码/架构图 → 一键交给 `blueprint` 或 `pdf` 导出交付物。
- **设计要点**：
  - 定义统一轻量 `ArtifactEnvelope`（`kind`、`mime`、`path`、`summary`、`source_plugin`、`metadata`）。
  - 在 `Manifest` 中新增可选 `accepts_artifacts: Vec<String>`（声明可接收的产物类型），宿主 UI 自动在产物卡片上呈现「发送到 <目标插件>」动作按钮。

### 阶段 C · `local_service` 生命周期治理与可观测性
- **目标**：当同时挂载 10+ 外部重型插件时，依然稳定、不漏进程、好排障。
- **设计要点**：
  - **按需拉起 + 空闲回收**：支持 `startup: "eager" | "on_demand"` 与可选空闲超时自动休眠，减少常驻内存占用。
  - **标准健康探针与自动自愈**：`local_service` 声明 `health_url` / 端口探测，异常退出时自动限次拉起并在桌面端插件页标红提示。
  - **跨平台进程树清理**：严格遵守 `AGENTS.md` 规范，Windows 下所有 `local_service` 均配置 `CREATE_NO_WINDOW`（`0x08000000`）并纳入 Job Object，退出宿主时零孤儿进程残留。
  - **插件日志抽屉与一键重启**：在 `desktop-iced` 插件页直接查看每个 `local_service` 的最近 stdout/stderr 尾部日志，支持单插件热重启与启用/停用切换。

### 阶段 D · 插件权限声明与最小权限边界
- **目标**：接入第三方或团队内更多业务插件时，宿主始终守住安全底线。
- **设计要点**：
  - 在 `Manifest` 中补充声明式 `permissions`（如 `workspace_read`、`workspace_write`、`network_hosts`、`shell_command`、`host_session`），安装或首次启用时在桌面端清晰展示权限摘要。
  - 所有插件发起的工作区写操作与外部命令统一经过宿主现有的三档审批（执行前询问 / 自动审批 / 完全权限）与 `managed-files` 撤销回滚基线。

### 阶段 E · 桌面端统一展示与交互体验深化
- **目标**：让所有外挂插件在 `desktop-iced` 中拥有一致的一等公民体验。
- **设计要点**：
  - 统一 `Manifest.icon`（支持内置 128px PNG / SVG 图标），让每个新装插件在插件页与快捷入口都有专属高清图标。
  - 增强插件页卡片：直接展示运行状态绿/黄/红灯、`prompt_profile` 标签（`Full` / `Slim`）、提供的工具数量、支持的附件扩展名，以及「打开界面」「重启服务」「查看日志」快捷操作。

---

## 6. 推荐推进顺序

1. **近期（随当前业务推进）**：完成 **P0 文案去 Cordis** + 沉淀 **阶段 A 插件脚手架模板**（拿 `rag-kg` 和 `ppt` 作为两个标杆样例固化规范）。
2. **中期（多插件联动爆发期）**：落地 **阶段 B 产物接力协议（Artifacts Handoff）** 与 **阶段 C `local_service` 健康检查/日志/一键重启**。
3. **长期（生态规模化）**：补齐 **阶段 D 声明式权限审计**，并在 `desktop-iced` 完全覆盖所有日常场景后执行 **P1/P2 彻底清理旧配置与旧 React 前端**。
