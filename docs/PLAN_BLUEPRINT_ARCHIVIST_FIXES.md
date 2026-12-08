# Blueprint 轮次证据、后台归档器与 Flow 联动 — Review 问题修复计划

> 本计划针对 `docs/PLAN_BLUEPRINT_TURN_ARCHIVIST_AND_FLOW.md` Phase 1–4 落地代码 Review 中发现的 **P0 / P1 / P2** 缺陷进行定向修复与闭环验证。

---

## 执行纪律与编译加速约束（重要）

1. **禁止逐项频繁跑全量 `cargo test`**：Windows MSVC 下每次链接测试二进制耗时显著。请按以下节奏执行：
   - 批量完成所有后端修复（P0 + P1 + P2.1–P2.3）后，运行 **1 次** `cargo check --tests` 确认编译通过；
   - 再批量完成前端修复（P1 前端调用 + P2.4），运行 **1 次** `cargo check --manifest-path desktop-iced/Cargo.toml --tests`；
   - 最后**集中运行 1 次后端定向单测 + 1 次前端定向单测**，以及 1 次 `headless_ui` 验收。
2. **严格遵守 `AGENTS.md`**：
   - `desktop-iced/src/` 下任意 `.rs` 文件严格 `< 2000` 行；
   - 跨平台路径统一使用 `strip_verbatim_prefix` / POSIX `/` 归一化，新增单测覆盖 Windows 路径与双目录隔离；
   - 禁止修改 `frontend/`，禁止弹出真实桌面 GUI 窗口。

---

## 核心背景：为什么必须严格区分 `state_root` 与 `project_workspace`

在真实桌面端运行环境中，这两个目录**永远不同**：
- **`state_root`**（即 `state.workspace.root()`）：通常是 `%APPDATA%\com.grow.agent\workspace\`，只存放宿主全局状态数据库 `.codex-workspace-mcp/codex_state.db`（`agent_tasks`、`agent_task_events`、`agent_session_meta`、`blueprint_turn_evidence`、`blueprint_archivist_tasks`）。
- **`project_workspace`**：用户的真实代码仓库（如 `D:\enterpriseProject\codex-workspace-mcp\`），存放业务源码和 `.quickagent/blueprint/modules/*.js`。

此前单测把 `state_root` 与 `project_workspace` 放在同一个 `TempDir` 中，掩盖了以下 4 处 P0 路径混用问题。

---

## P0（阻断级）：双目录（`state_root` vs `project_workspace`）隔离修复

### P0.1 将 `/agent/blueprint/turn-evidence` 与 `/agent/blueprint/task-turns` 迁移到带 `AgentServiceState` 的路由
- **现状问题**：`src/server/builtin_plugins/blueprint/routes.rs:29-30, 494-517` 将两条路由挂在无状态 `router()` 下，并用 `query.workspace_root`（用户项目目录）调用 `open_db(&query.workspace_root)`，导致在用户项目仓库下创建空 `.codex-workspace-mcp/codex_state.db`，查不到真实会话。
- **修复方案**：
  1. 将 `/agent/blueprint/turn-evidence` 与 `/agent/blueprint/task-turns` 从 `router()` 移入 `observer_router(state: AgentServiceState)`（`routes.rs:638-652`，已携带 `State(state)` 与 `local_browser` 中间件）。
  2. 两个 handler 改为接收 `State(state): State<AgentServiceState>`：
     - `open_db(state.workspace.root())` 始终打开宿主 `state_root` 的数据库；
     - `turn_evidence` 中解析项目目录优先用 `crate::context::session_browser::task_workspace(state.workspace.root(), &query.task_id)`，仅在查不到时才回退 `query.workspace_root`（并将 `TurnEvidenceQuery.workspace_root` / `TaskTurnsQuery.workspace_root` 改为 `#[serde(default)] Option<PathBuf>`，保持调用方兼容且不强依赖前端传错路径）。
  3. 确认不会在用户项目目录下创建 `.codex-workspace-mcp/`。

### P0.2 修复后台归档器 `archivist.rs` 的双目录与项目级串行队列键
- **现状问题**：`src/server/builtin_plugins/blueprint/archivist.rs:32, 67-98` 将 `state_root`（`job.state.workspace.root()`）传给 `extract_turn_evidence`、`build_prompt`、`Store::open`，并用 `state_root` 作为 `PENDING`/`RUNNING` 的 key（导致所有不同项目被迫共用同一把全局串行锁，且读写的是 `%APPDATA%` 下的空蓝图库）。
- **修复方案**：
  1. 在 `on_main_turn_finished` 中：
     - 用 `state_root = state.workspace.root()` 打开 `codex_state.db`；
     - 除跳过 `parent_task_id IS NOT NULL` 和 `is_observer_session` 外，也检查 `agent_session_meta.kind`（跳过 `observer` / `blueprint` / `archivist` 会话，防止误触发）；
     - 通过 `crate::context::session_browser::task_workspace(&state_root, &task_id)` 解析 `project_workspace`（若解析失败则跳过归档并记录 warn，不要落回 `%APPDATA%`）；
     - 对 `project_workspace` 做规范化（`strip_verbatim_prefix` + `canonicalize` fallback）后作为 `PENDING`/`RUNNING` 的队列键，存入 `Job { state, task_id, turn, project_workspace }`，实现**同项目串行、跨项目并行**。
  2. 在 `archive_turn(&job)` 中严格分离目录：
     - **只用 `state_root`**：`open_db(&state_root)`、`set_status(&state_root, ...)`、`child_touches(&state_root, ...)`；
     - **只用 `job.project_workspace`**：`turn_evidence::extract_turn_evidence(&conn, &job.project_workspace, &task, turn)`、`build_prompt(&job.project_workspace, &card)`、`Store::open(&job.project_workspace)`，以及传给 `run_blueprint_archivist_child(..., job.project_workspace.clone())`。

### P0.3 修复 `run_blueprint_archivist_child` 缺失 `agent_session_meta`（工作区绑定与侧边栏隐藏）
- **现状问题**：`src/server/agent_service/routes.rs:1281-1313` 插入 `agent_tasks` 时未写 `agent_session_meta`，导致：
  1. 归档子 Agent 运行时 `workspace` 落回 `state_root`（蓝图写进了 `%APPDATA%` 而不是用户项目）；
  2. `archived` 缺失可能污染用户侧边栏会话列表。
- **修复方案**：
  1. 为 `run_blueprint_archivist_child` 增加 `project_workspace: PathBuf` 参数，并在创建子任务事务中同步写入 `agent_session_meta`（参照 `observer_daemon.rs:851-853`）：
     ```sql
     INSERT INTO agent_session_meta(task_id, title, archived, workspace, kind, watched_task_id)
     VALUES (?1, ?2, 1, ?3, 'archivist', ?4)
     ```
     其中 `workspace` 为经 `display_path(&project_workspace)` / `strip_verbatim_prefix` 规范化后的路径，`kind = 'archivist'`，`archived = 1`，`watched_task_id = parent_task`。
  2. 核对 `list_tasks` / `session_browser` 对 `archived = 1` 与 `kind = 'archivist'` 的过滤逻辑，确保归档子任务绝不出现在主会话侧边栏。
  3. 同时将 `run_blueprint_archivist_child` 返回值升级为 `anyhow::Result<(String, String)>`（即 `(child_task_id, assistant_summary)`），把第 1321 行已查询出来的 `answer` 返回给 `archivist.rs`，避免丢弃真实摘要。

### P0.4 修复 `blueprint__recall_turn` 在主代理/子代理工具调用中的 `state_root` 路由
- **现状问题**：`src/runtime/single_agent/tool_proxy.rs:120-144` 专门拦截了 `blueprint__inspect_session` 并传入 `s.state.workspace.root()`，但**没有拦截 `blueprint__recall_turn`**；因此 `blueprint__recall_turn` 会落到 `package.rs:166-171`，使用插件收到的 `project_workspace` 打开 `codex_state.db`（必然查不到历史轮次且在项目目录建空库）。
- **修复方案**：
  1. 在 `src/runtime/single_agent/tool_proxy.rs` 紧邻 `"blueprint__inspect_session"` 增加 `"blueprint__recall_turn"` 分支：
     - 若 `args["task_id"]` 缺省或为空，自动默认填入当前 `s.task`（与 `blueprint__inspect_session` 保持一致）；
     - 显式传入 `state_root = s.state.workspace.root().to_path_buf()` 打开 `codex_state.db`，再通过 `task_workspace(&state_root, &task_id)` 解析 `project_workspace` 交给 `turn_evidence::read_or_extract(&conn, &project_workspace, &task_id, turn)`。
  2. 在 `src/server/builtin_plugins/blueprint/package.rs:166-171` 中参照 `blueprint__inspect_session`（172-177 行）增加 `ensure!(workspace.join(".codex-workspace-mcp/codex_state.db").is_file(), "blueprint__recall_turn requires host state database context")`，防止误在项目目录直接建空库。

---

## P1（安全）：移除 `/agent/blueprint/` 同源校验豁免

- **现状问题**：
  - `src/server/builtin_plugins/blueprint/routes.rs:78-80` 在 `local_browser` 中间件中直接放行了 `path.starts_with("/agent/blueprint/")`；
  - `desktop-iced/src/kernel/client_workbenches.rs:321` 调用 `self.get_json(..., false)` 未附带同源请求头。
- **修复方案**：
  1. 删除 `src/server/builtin_plugins/blueprint/routes.rs:78-80` 的 `/agent/blueprint/` 豁免分支，让所有蓝图 HTTP API 统一受 `local_browser`（loopback + `Host` + `Origin` + `Sec-Fetch-Site: same-origin`）保护。
  2. 将 `desktop-iced/src/kernel/client_workbenches.rs:319-322` 的 `get_blueprint_task_turns` 改为 `self.get_json(..., true)`（参照紧邻的 `get_blueprint_state` 第 336 行）。
  3. 更新对应路由单测，验证缺少 `Sec-Fetch-Site: same-origin` 时返回 `403 FORBIDDEN`，携带合法同源头时返回 `200 OK`。

---

## P2（数据契约与 Flow UI 体验闭环）

### P2.1 统一 `touched_blueprint_json` 存储与读取结构，并保留真实归档摘要
- **现状问题**：
  - `archivist.rs:87-90, 142` 写入 `touched_blueprint_json` 的是对象 `{"summary": ..., "touched_nodes": [...], "touched_edges": [...], ...}`；
  - `turn_evidence.rs:143` 用 `serde_json::from_str::<Vec<String>>` 读取该列，永远解析失败退回空 `Vec`；
  - `archivist.rs:88` 硬编码 `"summary": "背景委派已完成"`。
- **修复方案**：
  1. 在 `turn_evidence.rs:143` 兼容解析 `touched_blueprint_json`：
     - 如果是 JSON 数组，按 `Vec<String>` 读取；
     - 如果是 JSON 对象，合并提取 `touched_nodes` 和 `touched_edges`（去重排序，或为 `TurnEvidenceCard` 拆出清晰的 `touched_nodes` / `touched_edges` 字段并保持 `touched_blueprint` 兼容填充），确保 `recall_turn` 和 `/agent/blueprint/turn-evidence` 能看到完整触达节点与关系。
  2. 在 `archivist.rs:87-90` 使用 `run_blueprint_archivist_child` 返回的真实 `assistant_summary`（裁剪至 ≤ 280 字符；为空时回退 `"已完成蓝图归档"` / `"本轮无需更新蓝图"`）。

### P2.2 修复 `enforce_write_provenance` 覆盖模型手写 `note` 的问题
- **现状问题**：`src/server/builtin_plugins/blueprint/archivist.rs:157` 硬编码 `"note": "archivist update"`，覆盖了归档模型按提示词要求写的简短事实说明。
- **修复方案**：
  - 在 `enforce_write_provenance` 中：
    - 对 `blueprint__patch_class_metadata`：保留 `args["add_provenance"]["note"]` 中模型传入的非空裁剪文本（≤ 160 字符），仅在缺失/空白时回退 `"archivist update"`；强制覆写 `task_id`、`turn`、`seq`、`updated_at`。
    - 对 `blueprint__upsert_relations`：遍历每条 `relation`，保留该条 `relation["provenance"][0]["note"]`（或 `relation["note"]`）的非空裁剪文本，缺失时回退 `"archivist update"`；强制覆写 `task_id`、`turn`、`seq`、`updated_at`。

### P2.3 清理 `turn_evidence.rs` 的重复分支与工具参数覆盖
- **现状问题**：`src/server/builtin_plugins/blueprint/turn_evidence.rs:191-193, 226-241` 中 `if name == "process.exec_command"` 调用了两次 `record_paths`，且未解析 `args["paths"]` 数组（`io.search` / `io.stat` 等多路径工具常用字段）。
- **修复方案**：
  - 删除重复的 `if name == "process.exec_command"` 分支；
  - 在 `record_paths` 中补充解析 `args["paths"]` 数组（支持字符串元素与对象元素的 `path` 字段），并核对项目里实际记录在 `agent_task_events` 的 `tool/call` 名称（含 `io.read` / `io.read_lines` / `io.search` / `io.stat` / `io.write` / `io.edit` / `edit_file` / `write_file` / `apply_patch`），确保读/写文件集合准确无遗漏。

### P2.4 Flow 视图实时响应 `blueprint/archivist_status` 并补齐单轮蓝图状态徽章
- **现状问题**：
  - `desktop-iced/src/app/update_chat_stream.rs` 收到包含 `blueprint/archivist_status` 的事件增量时，没有同步更新 `self.state.flow.turn_statuses`，用户必须切换面板再切回来才能看到归档完成；
  - `desktop-iced/src/views/right_panel/flow_graph.rs` 只在顶部栏展示当前选中轮次的纯文字状态，轮次切换按钮和流程区缺少一目了然的蓝图归档状态反馈。
- **修复方案**：
  1. **事件实时联动**：在 `desktop-iced/src/app/update_chat_stream.rs`（`Message::TaskEventsDelta` 以及加载完整事件的地方）检查新到达的事件中是否包含 `event_type == "blueprint/archivist_status"`：
     - 解析 `turn`、`status`、`details.touched_nodes`、`details.touched_edges`、`details.undo_id`、`details.summary`；
     - 实时 upsert 到 `self.state.flow.turn_statuses`（如果当前 `flow.task_id` 匹配或正在查看该任务）；
     - 当 `status` 变为 `applied` / `completed` 且右侧蓝图面板已打开时，顺带触发一次轻量蓝图刷新（或标记脏状态）。
  2. **确认后端广播可达**：检查 `archivist.rs:set_status` 写入 `agent_task_events` 后，若主会话已结束不再走 SSE 推送，在 `desktop-iced` 切换到 Flow 面板或收到 `TaskStreamEnded` 后短延迟补拉一次 `get_blueprint_task_turns`（或在 `archivist::set_status` 同时通知事件广播通道，避免空等）。
  3. **Flow UI 视觉增强**（保持 `flow_graph.rs` 简洁且 `< 2000` 行）：
     - 在每个轮次切换胶囊（`第 N 轮`）上附加紧凑状态点/小徽标（如处理中琥珀色圆点、已归档品牌色圆点 + 数量、失败珊瑚色圆点）；
     - 在当前轮次流程卡片末尾增加一个轻量「蓝图归档」结果条/节点（展示状态、触达节点/关系计数、归档摘要预览，已归档时提供直接点击跳转到 `Message::OpenBlueprintTurn` 的按钮）。

---

## 必须补充的验证测试（一次性集中跑）

### 1. 后端双目录集成单测（核心防回归）
在 `src/server/builtin_plugins/blueprint/` 中补充明确分离 `state_dir: TempDir` 与 `project_dir: TempDir` 的测试，验证：
1. `agent_session_meta.workspace = project_dir` 时：
   - `/agent/blueprint/turn-evidence` 与 `/agent/blueprint/task-turns` 从 `state_dir` 读 DB、从 `project_dir` 读源码，且 **`!project_dir.path().join(".codex-workspace-mcp").exists()`**；
   - 无 `Sec-Fetch-Site: same-origin` 请求返回 `403`，带合法同源头返回 `200`；
2. `archivist` 的 `build_prompt` / `run_blueprint_archivist_child` 元数据写入：
   - 子任务在 `agent_session_meta` 中具有 `archived = 1`、`kind = 'archivist'`、`workspace = project_dir`；
   - `enforce_write_provenance` 保留模型手写 `note` 同时强制写入 `task_id` / `turn` / `seq`，并在空白时回退 `"archivist update"`；
   - `set_status` 写入的 `touched_blueprint_json` 能被 `read_or_extract` 与 `task_turns` 一致读出非空触达项与真实摘要；
   - 不同 `project_workspace` 使用不同队列键，且含 Windows 风格路径/反斜杠时能正常归一化。

### 2. 前端单测与无头视觉检查
- 在 `desktop-iced/src/app/tests.rs` 补充单测：派发包含 `blueprint/archivist_status` 的 `Message::TaskEventsDelta`，断言 `app.state.flow.turn_statuses` 实时更新，无需重新加载 Flow；
- 最终一次性运行命令：
  1. 后端检查与单测：
     ```powershell
     cargo test --lib server::builtin_plugins::blueprint::
     ```
  2. 前端检查与单测：
     ```powershell
     cargo test --manifest-path desktop-iced/Cargo.toml no_desktop_iced_source_exceeds_2000_lines
     cargo test --manifest-path desktop-iced/Cargo.toml flow
     cargo test --manifest-path desktop-iced/Cargo.toml blueprint
     ```
  3. 使用内置 `headless_ui` 工具（禁止弹真实窗口）打开 Flow 视图验证单轮蓝图状态徽章与跳转按钮渲染无截断、无重叠。
