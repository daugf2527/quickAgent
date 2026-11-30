# 可执行 JS 类蓝图、内核观察者守护进程与增量文档引擎实现评审

- **评审基线提交**：`da167f4`（分支 `feat/context-as-code-v2`）
- **关联文档**：`docs/PLAN_OBSERVER_AUTO_APPLY_BLUEPRINT.md`、`docs/BLUEPRINT_IMPLEMENTATION.md`
- **验证基线（Windows x86_64）**：
  - `cargo test --offline --bin codex-workspace-mcp blueprint`：21 passed / 0 failed（2 ignored 本地/Playwright 夹具）
  - `cargo test --offline --bin codex-workspace-mcp workspace_editor`：2 passed / 0 failed
  - `cargo test --offline --bin codex-workspace-mcp workspace_file_save_tests`：3 passed / 0 failed
  - `cargo test --offline --bin codex-workspace-mcp tool_proxy`：5 passed / 0 failed
  - `npm --prefix frontend run build`（`tsc --noEmit && vite build`）：0 errors，`CodeFileEditor` 独立拆包（gzip ~123 kB）

---

## 一、总体评价

该批次改动整体工程质量很高，核心思路围绕 **Thick-Kernel / Thin-UI（厚内核、薄前端）** 展开：将蓝图 AST 解析、观察者自动巡检与落盘、文档并发控制与安全校验全部下沉到 Rust 内核，前端与桌面端仅作为薄视图/控制面，避免了多端逻辑分叉和浏览器生命周期耦合。

---

## 二、核心亮点

### 1. 可执行 JS 类蓝图 + SWC 静态分析 + VM 预加载
- **真实 AST 解析**：`src/server/builtin_plugins/blueprint/js_modules.rs` 基于 `swc_ecma_parser` 与 `swc_ecma_visit` 校验语法，提取 `class`、`extends` 继承关系、字段与构造函数组合关系（`prop = new Foo()` / `this.prop = new Foo()`）、方法调用链与 `io.read` 源码锚点，避免脆弱正则解析。
- **保留行号的模块剥离与拓扑打包**：`strip_module_syntax` 在剥离 `import/export` 声明时用空格替换内容并保留 `\n`，确保报错行号与原始模块文件对齐；`bundle_modules_for_vm` 按依赖拓扑排序并组装为单段 IIFE，统一暴露 `globalThis.BP`。
- **安全隔离的 VM 预加载**：`src/runtime/single_agent/context_engine.rs` 在每轮 REPL 启动时预加载 `BP.<namespace>.<Class>`，明确禁止顶层触发宿主 Action，预加载失败自动回退到干净 REPL，不影响主任务继续执行。

### 2. 内核常驻观察者守护进程（脱离前端存活）
- **SQLite 持久化状态**：`src/server/builtin_plugins/blueprint/observer_daemon.rs` 将观察者全局配置与 `watched_task_id <-> observer_task_id` 关联状态、巡检/应用序号、已忽略建议全部落盘 SQLite，彻底消除 `localStorage` 依赖。
- **进程内只读派发与防递归**：`src/server/agent_service/routes.rs` 通过 `dispatch_internal_turn` 在进程内直接以 `PermissionMode::ReadOnly` 驱动观察者续跑；主任务收尾触发巡检、观察者收尾仅回收产出，两条分支严格互斥，配合 `seq` 去重与 45s 冷却防止自激循环。
- **容错解析与无损回滚**：`src/server/builtin_plugins/blueprint/observer_blueprint.rs` 对 LLM 输出的 `relation`/`severity` 提供宽松反序列化兜底，并在应用蓝图时保存 `ModuleUndoSnapshot` 与 `previous_playbook`，支持安全撤销。

### 3. Thick-Kernel 增量文档引擎 + CodeMirror 6 + 虚拟化 Diff
- **统一安全边界与并发控制**：`src/server/agent_service/workspace_editor.rs` 实现了先剥离 `\\?\` 与归一化 `/` 再做词法校验、逐段 `reject_symlink_chain` 拒绝符号链接、SHA-256 `version` 乐观锁（过期写入返回 `409 Conflict` + `current_version`）、二进制/非 UTF-8 拦截、内核态自动保留原始 CRLF/LF 行尾以及增量行区间 `PATCH /workspace-doc`。
- **前端性能与体验**：`frontend/src/components/FilePreviewPane.tsx` 对 `CodeFileEditor` 做 `lazy` 懒加载拆包，通过 O(N) 前后缀最小行区间计算减少大文件保存载荷；`frontend/src/components/VirtualizedDiffView.tsx` 采用固定行高 + `requestAnimationFrame` 节流虚拟滚动，大文件 Diff 渲染流畅。

---

## 三、发现的瑕疵与后续待办清单

| 优先级 | 问题 | 涉及位置 | 建议改进方案 |
| :--- | :--- | :--- | :--- |
| **P1** | **双套保存接口并存，安全策略存在分歧** | `src/server/agent_service/routes.rs` (`save_workspace_file_under`) vs `src/server/agent_service/workspace_editor.rs` (`patch_workspace_doc_under`) | 旧 `PUT /workspace-file` 仅检查终点符号链接（未逐段检查父目录）、未预先剥离 `\\?\`、无 SHA-256 乐观锁且无二进制拦截。确认无外部依赖后，让 `PUT /workspace-file` 内部直接委托给 `patch_workspace_doc_under`（兼容全量 `content` + `force: true`）或逐步下线，收敛为单一路径与安全实现。 |
| **P2** | **JS 模块打包器仅支持具名导入与常规类导出** | `src/server/builtin_plugins/blueprint/js_modules.rs:698-717`, `1018-1024` | 目前只处理了 `import { A } from ...`，未处理默认导入（`import A from ...`）、命名空间导入（`import * as ns from ...`）及 `export default <expr>` 表达式导出；建议补齐，防止 AI 生成的标准 ESM 写法静默失效。 |
| **P2** | **每轮 REPL 重复全量解析与打包蓝图模块** | `src/runtime/single_agent/context_engine.rs:165-168`, `js_modules.rs:1047-1172` | 每次新用户轮次都会重新扫描 `.quickagent/blueprint/modules/` 并用 SWC 解析和打包。模块规模增长后，可在 `Store` 层按 `(rel_file, mtime, len)` 指纹做内存缓存，指纹不变时直接复用打包结果。 |
| **P2** | **前端单测受 Node 版本限制** | `frontend/tests/blueprint-observer.test.mjs`, `frontend/tests/file-preview.test.mjs` | 测试文件直接 `import` `.ts` 源码，在 Node `v22.5.1` 上运行 `npm test` 会触发 `ERR_UNKNOWN_FILE_EXTENSION`（需 Node `>= 22.6` 才带 `--experimental-strip-types`，或 Node `>= 23.6` 原生支持）。建议在 `frontend/package.json` 固定测试加载器（如 `tsx --test`）或在 `engines.node` 明确版本要求。 |
| **P3** | **知识图谱节点类型分支恒等（疑似漏改）** | `src/server/builtin_plugins/blueprint/knowledge_graph.rs:189-197` | `if cls.properties.iter().any(\|p\| p.kind == PropertyKind::ClassRef) { EntityKind::Service } else { EntityKind::Service }` 两个分支返回完全相同的值。建议明确组合类与叶子类的 `EntityKind` 区分，或移除冗余判断。 |
| **P3** | **`.quickagent/` 仓库版本管理策略待约定** | `.quickagent/blueprint/inbox.json` vs `.quickagent/blueprint/modules/` | `modules/` 与 `playbooks/` 属于可共享的项目知识资产，但 `inbox.json` 包含本机 SQLite 的临时 `task_id`。建议在 `.gitignore` 中忽略 `.quickagent/blueprint/inbox.json`（或按团队约定决定是否仅入库 `modules/`）。 |
| **P3** | **多端能力复用机会（`desktop-iced`）** | `desktop-iced/src/views/right_panel.rs` | Rust 内核已完成 `GET/PATCH /workspace-doc` 增量文档引擎，后续 `desktop-iced` 若扩展右侧文件内联编辑与乐观锁冲突提示，可直接复用同一套协议。 |
