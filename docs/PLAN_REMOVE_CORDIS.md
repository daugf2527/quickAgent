# 去除 Cordis 执行计划（`PLAN_REMOVE_CORDIS`）

> **给执行 Agent 的说明**：本文档是一份可直接按阶段落地的去 Cordis 工程计划。执行前请先核对 `git status`，**严禁覆盖或丢弃根目录 `src/` 下已有的未提交业务改动**；严格遵守 `AGENTS.md` 跨平台规范与验证红线。

---

## 1. 目标与边界

### 目标
彻底移除仓库对 `@deepseek-ai/cordis`、`@deepseek-ai/cosmokit`、`dsh/cordis`、`dsh/ui-renderer`、`dsh/ui-slots` 的运行时依赖与历史命名，建立完全自研、零 Cordis 的前后端插件承载体系：
1. **前端（`frontend/`）**：用轻量纯 React Context + 纯 TypeScript `PluginPagesStore` / `PluginPageManager` 替代 Cordis 与 `ui-renderer` / `ui-slots`，**保持旧版 Web 前端、全部内置页面（Blueprint / Daily Report / Git / SSH）与外置 HTML/JS 插件 100% 正常运行**。
2. **新桌面端（`desktop-iced/`）**：清除界面中残留的 `"Cordis 运行时插件"` 文案。
3. **Rust 内核（`src/`）**：保留纯 Rust 417 行 `src/server/plugin_runtime.rs`（零外部依赖，已自成体系），仅更新历史注释；老 DSH `cordis.patch.yml` 配置导入列为**可选 Phase 4b**（执行前需确认是否仍需迁移旧 `~/.dsh` 配置）。

### 非目标（本计划不做）
- 不删除 `frontend/` 本身，不改动 `frontend/src/dsh/ui-primitives`、`store`、`theme`、`workspace-path`（后续退役整个 React 前端时再一次性清理）。
- 不重构 Rust 后端 `src/server/plugin_runtime.rs` 的作用域/依赖注入逻辑（它本身就是纯 Rust，不依赖外部 Cordis）。
- 不破坏 `bundled_plugins/`（6 大引擎已零 Cordis 依赖）。

---

## 2. 现状全量盘点

经全仓扫描，Cordis 仅分布在以下确切位置：

| 层次 | 涉及路径 | 实际承担的职责 | 替代方案 |
| --- | --- | --- | --- |
| 前端 npm 依赖 | `frontend/package.json`（`@deepseek-ai/cordis`、`@deepseek-ai/cosmokit`） | 仅给 `dsh/cordis` 提供 `defineProperty` 等工具和类型 | 直接移除 |
| 前端配置别名 | `frontend/vite.config.ts`、`frontend/tsconfig.json` | 指向 `src/dsh/cordis` 与 `src/dsh/ui-slots` | 删除对应 alias / path |
| 前端 Cordis 源码拷贝 | `frontend/src/dsh/cordis/`、`frontend/src/dsh/ui-renderer/`、`frontend/src/dsh/ui-slots/` | 完整 DSH Cordis 引擎与插槽渲染器 | 整体删除 |
| 前端启动胶水 | `frontend/src/cordis/{runtime.ts,react.tsx,root.tsx,sessionScope.ts,slot-contract.ts}`、`frontend/src/builtin_plugins/shell.ts` | 仅做 2 件事：① 注入 `agentApi`/`codeChat`/`pluginPages`；② 把 `Sidebar`/`ChatView`/`FlowView`/`Composer` 注册成 4 个静态 slot | 50 行纯 React `HostRuntimeProvider` + 直接组件引用 |
| 前端插件页面加载器 | `frontend/src/plugins/{pages.ts,runtime.ts,protocol.ts,react.tsx}`、`frontend/src/builtin_plugins/{blueprint,daily-report,git,ssh}/index.ts` | 轮询 `/agent/skill-packages`，挂载/卸载页面贡献 | 纯 TS `PluginPagesStore` + `PluginPageManager`（disposer 数组管理卸载） |
| 消费 `useCordis` / `useAgentApi` / `renderSlot` 的组件 | `frontend/src/main.tsx`、`App.tsx`、`components/{AgentPage,ChatView,CodeChatDock,SkillPagesView,SkillWorkbench,ChangesCard,Composer,FilePreviewPane,NoteProposal,RequestContextPanel,RewindControl,OfficeStudioView}.tsx`、`plugins/html-page.tsx`、`builtin_plugins/blueprint/BlueprintAgentDock.tsx`、`builtin_plugins/git/page.tsx` | 读取 `agentApi` / `codeChat` / `pluginPages`，或透传 `renderSlot` | 改为从 `src/host/runtime.tsx` 导入 hooks，直接渲染对应组件 |
| 前端测试 | `frontend/tests/plugin-pages.test.mjs`、`frontend/tests/plugin-host.test.mjs` | 验证插件页面所有权、作用域与卸载清理 | 迁移为测试新的 `PluginPagesStore` + `PluginPageManager` |
| 新桌面端文案 | `desktop-iced/src/views/extra_views.rs`（L1352, L2291）、`desktop-iced/src/state.rs`（L1588） | 仅 UI 文案 `"Cordis 运行时插件"` 与注释 | 改为 `"内置运行时插件"` |
| Rust 后端注释与老配置兼容 | `src/server/plugin_runtime.rs`（L1）、`src/server/plugin_sessions.rs`（L267）；可选：`src/main.rs`（L255）、`src/server/ai_proxy.rs`（L394–L435）、`src/model/model_catalog.rs`（L309） | 注释及老 `~/.dsh/profiles/web/cordis.patch.yml` 一次性导入 | 先改注释；Phase 4b 按需清理老导入 |
| 文档 | `docs/skill_packages.md`、`docs/PLAN_PLUGIN_ECOSYSTEM_V2.md` | 描述前端插件协议与验证命令 | 同步更新为纯 QuickAgent 协议 |

---

## 3. 分阶段实施步骤

### Phase 1 · 建立纯 React `HostRuntime` 并消除 4 个伪插槽

1. **新建 `frontend/src/host/runtime.tsx`**（替代 `frontend/src/cordis/react.tsx` 与 `runtime.ts`）：
   - 定义 `HostRuntime` 接口：
     ```ts
     export interface HostRuntime {
       readonly agentApi: typeof api
       readonly codeChat: CodeChat
       readonly pluginPages: PluginPagesStore
       readonly pluginManager: PluginPageManager
       dispose(): Promise<void>
     }
     ```
   - 提供 `createHostRuntime()`：实例化 `CodeChat`、`PluginPagesStore`、`PluginPageManager`，启动轮询并在 `dispose()` 时停止轮询并清理所有已挂载插件。
   - 提供 React Context 与 Hooks：`HostRuntimeProvider`、`useHostRuntime()`、`useAgentApi()`、`useCodeChat()`、`usePluginPages()`。
2. **消除 `renderSlot` 透传链**：
   - `frontend/src/builtin_plugins/shell.ts` 注册的 4 个 slot 全是静态一对一组件：
     - `agent.sidebar` → `Sidebar`
     - `agent.chat` → `ChatView`
     - `agent.flow` → `FlowView`
     - `agent.composer` → `Composer`
   - 在以下组件中直接渲染对应组件，并移除 `renderSlot` prop 与 `AgentSlotProps` 类型导入：
     - `frontend/src/App.tsx`
     - `frontend/src/components/AgentPage.tsx`
     - `frontend/src/components/CodeChatDock.tsx`
     - `frontend/src/components/SkillPagesView.tsx`
     - `frontend/src/components/SkillWorkbench.tsx`
     - `frontend/src/builtin_plugins/blueprint/BlueprintAgentDock.tsx`
3. **更新所有 `useAgentApi` / `useCordis` 调用方**：
   - 将 `../cordis/react.tsx` 统一替换为 `../host/runtime.tsx`。
   - `CodeChatDock.tsx`、`builtin_plugins/git/page.tsx` 中的 `useCordis().codeChat` 改为 `useCodeChat()`；`useCordis().pluginPages` 改为 `usePluginPages()`。
4. **简化入口 `frontend/src/main.tsx`**：
   - 删除 `bootBrowserCordis` 与 `ctx.uiRenderer.mount(root)`。
   - 直接用 `react-dom/client` 的 `createRoot(root)` 挂载 `<HostRuntimeProvider runtime={runtime}><App /></HostRuntimeProvider>`，并在 `import.meta.hot.dispose` 中调用 `root.unmount()` 与 `runtime.dispose()`。

---

### Phase 2 · 前端插件加载器去 Cordis

1. **重构 `frontend/src/plugins/pages.ts`（零 Cordis）**：
   - 改为纯 TypeScript 类 `PluginPagesStore`（不再 `extends Service`，不依赖 `Context`）：
     - 保留 `PagesSnapshot`（`packages` / `pages` / `errors`）、`getSnapshot()`、`subscribe(listener)`、`setPackages(packages)`、`setError(owner, message)`。
     - `register(owner, id, entry, component): () => void`：
       - 保留原有严格校验：① `owner` 必须存在于当前已启用的 `packages` 且 `scope` 匹配；② `(id, entry)` 必须在 `owner.pages` 清单中声明；③ 禁止重复注册同一 `(owner.id, id)`。
       - 返回幂等的反注册清理函数 `() => void`（调用时从 `snapshot.pages` 中移除该贡献并通知订阅者）。
2. **更新 `frontend/src/plugins/protocol.ts`**：
   - 定义无 Cordis 依赖的前端插件接口：
     ```ts
     export interface FrontendPluginContext {
       readonly agentApi: typeof api
       readonly pluginPages: PluginPagesStore
       readonly pluginHost: PluginHost
       readonly pluginUi: { readonly React: typeof React; readonly usePluginTools: typeof usePluginTools }
       registerPage(id: string, entry: string, component: ComponentType<PluginPageProps>): void
       onDispose(cleanup: () => void): void
     }

     export interface FrontendPlugin {
       readonly name: string
       readonly requires?: readonly string[]
       apply(ctx: FrontendPluginContext, options: { owner: SkillPackage }): void | (() => void) | Promise<void | (() => void)>
     }
     ```
   - 保持 `PageContribution` 与 `PluginPageProps` 字段不变，确保业务页面零改动或极小改动。
3. **重构 `frontend/src/plugins/runtime.ts`（`PluginPageManager`）**：
   - 去掉 `Context` / `Fiber` / `ctx.isolate`。
   - 维护 `mounted = new Map<string, { scope: number; disposers: Array<() => void> }>()`。
   - 每次 `sync()` 轮询 `agentApi.skillPackages()`：
     - 若某已挂载插件停用、卸载或 `scope` 变化，逆序执行其全部 `disposers`（自动撤销所有 `registerPage` 和 `onDispose` 回调），并清空错误。
     - 若启用插件含 `pages`，加载内置（`builtinFrontends[owner.id]`）或外置（`renderer === 'react'` 动态 `import()` / `renderer === 'html'` 绑定 `HtmlPluginPage`），传入专属隔离的 `pluginHost = createPluginHost(agentApi, owner)` 与 `registerPage`/`onDispose` 收集器。
     - 校验内置声明的页面是否全部完成注册，缺失则写入 `pages.setError(owner.id, ...)`。
   - 保留 `start()` / `stop()`（`setInterval` 1s 同步 + 清理定时器与所有 `mounted` disposers）。
4. **更新 4 个内置前端插件入口**：
   - `frontend/src/builtin_plugins/blueprint/index.ts`
   - `frontend/src/builtin_plugins/daily-report/index.ts`
   - `frontend/src/builtin_plugins/git/index.ts`
   - `frontend/src/builtin_plugins/ssh/index.ts`
   - 统一改为调用 `ctx.registerPage(pageId, entry, PageComponent)`（不再写 `inject: ['pluginPages']`）。
5. **检查 `frontend/src/plugins/react.tsx` 与 `host.ts`**：
   - 确保无 `@deepseek-ai/cordis` 导入，从 `../host/runtime.tsx` 获取宿主上下文。

---

### Phase 3 · 删除 Cordis 源码、配置别名与 npm 依赖，更新测试

1. **删除废弃目录与文件**：
   - `frontend/src/cordis/`（整目录删除）
   - `frontend/src/dsh/cordis/`（整目录删除）
   - `frontend/src/dsh/ui-renderer/`（整目录删除）
   - `frontend/src/dsh/ui-slots/`（整目录删除）
   - `frontend/src/builtin_plugins/shell.ts`
2. **清理构建与包配置**：
   - `frontend/package.json`：移除 `"@deepseek-ai/cordis"` 和 `"@deepseek-ai/cosmokit"`，运行 `npm --prefix frontend install` 同步 `package-lock.json`（确认无其他包依赖它们）。
   - `frontend/vite.config.ts`：删除 `'@deepseek-ai/cordis'` 与 `'@deepseek-ai/dsh-client-ui-slots'` 两行 `resolve.alias`。
   - `frontend/tsconfig.json`：删除 `"@deepseek-ai/dsh-client-ui-slots"` 路径映射和 `"exclude": ["src/dsh/cordis"]`。
3. **更新前端插件单测**：
   - `frontend/tests/plugin-pages.test.mjs`：改测 `PluginPagesStore` 与 `PluginPageManager` 的核心不变量：
     - 内置/外置页面注册与快照更新；
     - 卸载/停用或 `scope` 变更时自动清理页面；
     - 非法 `scope` / 未声明页面 / 重复注册被拒绝；
     - `onDispose` 清理回调在插件卸载时可靠触发。
   - `frontend/tests/plugin-host.test.mjs`：确认所有用例不依赖 `dsh/cordis` 且全部通过。

---

### Phase 4 · `desktop-iced/` 与 Rust 后端去 Cordis 文案/注释

#### Phase 4a（必做，零行为风险）
1. `desktop-iced/src/views/extra_views.rs`：
   - L1352：`format!("Cordis 运行时插件 ({})", inv.plugins.len())` → `format!("内置运行时插件 ({})", inv.plugins.len())`
   - L2291：`"查看已安装的技能包、MCP 服务连接与 Cordis 运行时插件状态。"` → `"查看已安装的技能包、MCP 服务连接与内置运行时插件状态。"`
2. `desktop-iced/src/state.rs`：
   - L1588 注释：`/// Plugins MCP servers vs builtin runtime plugins split`
3. `src/server/plugin_runtime.rs`（L1）与 `src/server/plugin_sessions.rs`（L267）：
   - 更新模块与函数注释，去掉 `Cordis-style` / `Cordis facade` 字样（**不改动任何 Rust 逻辑代码**）。

#### Phase 4b（可选，需用户明确确认不再兼容老 `~/.dsh` 配置后再执行）
- 移除 `src/main.rs`（L255 `import_dsh_config`）、`src/server/ai_proxy.rs`（L394–L435 `cordis.patch.yml` 导入）、`src/model/model_catalog.rs`（L309）及相关测试 `src/server/parts/ai_proxy_tests.inc.rs` 中的 `cordis.patch.yml` 用例。
- **注意**：当前根目录 `src/` 存在未提交的业务改动，执行 Phase 4b 前应先确保业务改动已收口或单独提交，避免混在一起难以回滚。

---

### Phase 5 · 文档同步与全量验收

1. **更新文档**：
   - `docs/skill_packages.md`：将“前端 Cordis 贡献”改写为“前端插件页面协议（`PluginPagesStore` + `PluginPageManager`）”，更新测试命令与示例。
   - `docs/PLAN_PLUGIN_ECOSYSTEM_V2.md`：勾选已完成的去 Cordis 清单项。
2. **验收红线（全部必须通过）**：
   ```bash
   # 1. 零残留检查（archive/ 历史归档与本计划文档除外）
   grep -rn "cordis\|cosmokit\|ui-slots\|ui-renderer" frontend/src/ frontend/tests/ frontend/package.json frontend/vite.config.ts frontend/tsconfig.json desktop-iced/src/
   # 预期：0 命中

   # 2. 前端类型检查 + 构建 + 全量 Node 测试
   npm --prefix frontend run typecheck
   npm --prefix frontend run build
   node --test frontend/tests/plugin-pages.test.mjs frontend/tests/plugin-host.test.mjs frontend/tests/chat-process.test.mjs

   # 3. 桌面端测试与零告警构建
   cd desktop-iced && cargo test && cargo build

   # 4. （若改动了 src/）验证插件后端单测
   cargo test --bin codex-workspace-mcp skill_ -- --test-threads=2

   # 5. 格式与 diff 检查
   git diff --check
   ```
3. **手工/端到端冒烟验证**：
   - 启动 `quickagent-iced`，检查左侧栏「插件」页文案已更新为 `内置运行时插件`，且列表与调宽分隔条正常。
   - （若仍需 Web 前端）打开 Web 页面，依次切换对话、流程图、Blueprint、日报、Git、SSH、Office Studio 及外置 HTML 插件页，确认控制台零报错、页面切换与卸载干净。
