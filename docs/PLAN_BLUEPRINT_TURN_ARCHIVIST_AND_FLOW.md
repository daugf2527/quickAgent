# 实施计划：宿主轮次记账 + 实时蓝图溯源 + 流程图/蓝图双向工作流

> **目标**：把蓝图从“观察者兼职总结”彻底迁移为 **“宿主零成本记账 + 后台异步整理委派 + 实时项目蓝图（带轮次溯源指针）+ 防失忆回溯工具 + 流程图同对话双视图”**。  
> **前置已完成**：观察者总结与自动落盘蓝图已关闭（见 `src/server/builtin_plugins/blueprint/observer.rs` 与 `observer_daemon.rs`），观察者现仅负责只读巡检与纠偏建议。

---

## 一、核心设计原则（不可违背）

1. **蓝图是当前项目唯一的实时关系图，绝不分轮次建副本**：
   - `.quickagent/blueprint/modules/**/*.js` 与 `relations.json` 始终描述当前项目最新实时架构；
   - 轮次信息仅作为**溯源指针（Provenance）**附着在类元信息与语义关系上（例如 `{ task_id, turn, seq, note }`，单条上限保留最近 5 条去重记录）。
2. **主工作者零阻塞、不破坏前缀缓存**：
   - 宿主在 Rust 内核层静默从 `agent_task_events` 提炼轮次证据账本，**不让主工作者自己分神操心记账**；
   - 后台蓝图整理委派独立异步运行（复用 `delegate_agent` 廉价/高速模型配置，按工作区串行排队去重），绝不向主会话上下文注入脏输出。
3. **语义记忆（实时蓝图）↔ 情景记忆（轮次 Flow）双向打通，彻底防失忆**：
   - 主 Agent 在后续轮次（含 Compaction 后或新开会话）读到蓝图某条关系/规则带 `{ task_id, turn }` 时，可调用轻量只读工具 `blueprint.recall_turn` 秒级回读当年那一轮提炼好的 **证据摘要卡**（500–1500 tokens，绝不倒灌十万字原始工具输出）。
4. **流程图页是同一场对话的另一种视图**：
   - 顶部 `对话 | 流程图` 共享底部同一个主输入框（`views/chat/composer.rs`）；
   - 流程图页以轮次为主轴，节点内嵌「委派整理蓝图状态」（`整理中` / `已同步实时蓝图`），点击直接打开/切入 UE 风格拖拽蓝图画布并高亮本轮溯源命中的节点与连线；反之，在蓝图画布点任意关系的「来源轮次」可跳回对应 Flow 轮次现场。
5. **工程红线（遵循 `AGENTS.md`）**：
   - `desktop-iced/src/` 任意单文件必须严格 `< 2000` 行（通过 `no_desktop_iced_source_exceeds_2000_lines` 单测守护）；
   - 所有路径归一化为 POSIX `/`，剥离 Windows `\\?\` 前缀，新增跨平台单测；
   - UI 改动使用 `headless_ui` 工具或 `self-verify-iced` 无头验证，不弹真实窗口。

---

## 二、总体数据流架构

```mermaid
flowchart LR
    W["主工作者执行 Turn N\n（正常读/搜/改代码并回答）"] -->|"写入 agent_task_events"| EV[("SQLite\nagent_task_events")]
    EV -->|"Turn 结束 / 压缩前钩子\n0 Token 抽取"| LEDGER["Phase 1: turn_evidence.rs\nTurnEvidenceCard（读写符号/报错/结论）\n存入 blueprint_turn_evidence"]
    LEDGER -->|"价值门控通过\n异步入队（delegate_agent）"| ARCH["Phase 3: archivist.rs\nBlueprintArchivist\n查现有蓝图 + 调 ast_patch 增量写"]
    ARCH -->|"带 provenance(task_id, turn)\n原子落盘"| BP[("实时项目蓝图\nmodules/**/*.js + relations.json")]
    ARCH -->|"写状态事件\nblueprint/sync_status"| FLOW["Phase 4: 流程图页\n同对话主输入框 + 轮次蓝图节点\n↔ 点击打开 UE 蓝图画布高亮"]
    BP -.->|"后续轮次/新会话发现 provenance\n调 blueprint.recall_turn"| LEDGER
```

---

## 三、分阶段实施步骤与验收标准

### Phase 1：宿主零成本「轮次证据账本」（`turn_evidence.rs`）

- **新增文件**：`src/server/builtin_plugins/blueprint/turn_evidence.rs`
- **关联改动**：`src/server/builtin_plugins/blueprint/mod.rs`
- **实现要点**：
  1. 在 SQLite（`open_db`）中新增幂等表 `blueprint_turn_evidence`：
     - 主键 `(task_id, turn)`
     - 字段：`workspace`, `start_seq`, `end_seq`, `user_intent`, `read_files_json`, `edited_files_json`, `touched_symbols_json`, `key_errors_json`, `assistant_summary`, `worth_archiving`, `archivist_status`（`pending | summarizing | applied | skipped | failed`）, `touched_blueprint_json`, `undo_id`, `updated_at`。
  2. 实现确定性抽取函数 `extract_turn_evidence(conn, workspace, task_id, turn) -> Result<TurnEvidenceCard>`：
     - 扫描本轮 `agent_task_events`：提取用户指令、工具调用（重点统计 `io.read` / `io.read_lines` / `io.search` / `io.edit` / `io.apply_edits` / `io.write` / `process.exec_command` 的关键路径与报错摘要）、以及本轮主 Agent 的思考结论与最终文本；
     - 对命中读/改的源码文件，复用已有 `crate::index::code_map` / 行号区间抽取涉及的符号名（零 LLM Token）；
     - 限制 `TurnEvidenceCard` 序列化体积上限（如 `<= 6 KB` / 约 1500 tokens），超长字段截断并保留文件路径与行号锚点。
  3. **价值门控（`is_worth_archiving`）**：
     - 有实质源码修改（`edited_files >= 1`），或有效源码读取 `>= 3` 个不同工作区文件，或最终答复包含明确架构/排障结论且涉及源码文件时返回 `true`；
     - 纯闲聊、单句问答或无有效文件触达直接标为 `skipped`，避免浪费整理 Token。
- **验收单测**：
  - 模拟一轮含读/搜/改/报错/回复的事件流，验证提取出的 `TurnEvidenceCard` 准确包含文件、行号、报错与结论，且 Windows 反斜杠/`\\?\` 路径归一化为 POSIX `/`；
  - 验证纯闲聊轮次被门控标记为 `skipped`。

---

### Phase 2：实时蓝图溯源指针（`Provenance`）与防失忆回溯工具（`recall_turn`）

- **改动文件**：
  - `src/server/builtin_plugins/blueprint/model.rs`
  - `src/server/builtin_plugins/blueprint/ast_patch.rs`
  - `src/server/builtin_plugins/blueprint/js_modules.rs`
  - `src/server/builtin_plugins/blueprint/knowledge_graph.rs`
  - `src/server/builtin_plugins/blueprint/routes.rs`
  - `src/server/builtin_plugins/blueprint/tool.json`
  - `src/server/builtin_plugins/blueprint/SKILL.md`
- **实现要点**：
  1. **统一溯源结构**（`model.rs`）：
     ```rust
     #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
     pub(super) struct TurnProvenance {
         pub task_id: String,
         pub turn: usize,
         #[serde(default)]
         pub seq: Option<i64>,
         #[serde(default)]
         pub note: String,
         #[serde(default)]
         pub updated_at: String,
     }
     ```
     - 在 `SemanticRelation`（`relations.json`）上新增 `#[serde(default)] pub provenance: Vec<TurnProvenance>`；
     - 去重合并规则：同 `(task_id, turn)` 原地覆盖 `note/seq/updated_at`，按时间保留最近 **5** 条，防止文件膨胀。
  2. **JS 类级溯源**（`ast_patch.rs` + `js_modules.rs` + `knowledge_graph.rs`）：
     - 在 `MetadataPatch` 中新增可选 `add_provenance: Option<TurnProvenance>`，通过 SWC Span 局部维护类静态属性 `static provenance = [...]`（同样去重并截断至最近 5 条，不破坏注释与方法体）；
     - `knowledge_graph.rs` 反向解析 `static provenance` 与 `relations.json` 中的 `provenance`，透出到 `KgNode.provenance` 与 `KgEdge.provenance` 中，供前端画布高亮和反查使用。
  3. **新增防失忆只读工具 `blueprint.recall_turn`**（`routes.rs` + `tool.json` + `SKILL.md`）：
     - 入参：`{ task_id: string, turn: number }`；
     - 优先读取 `blueprint_turn_evidence` 中已缓存的 `TurnEvidenceCard`；若历史旧轮次尚未落表，则现场从 `agent_task_events` 按需抽取并回填缓存；
     - 同时暴露 HTTP 只读接口 `GET /agent/blueprint/turn-evidence?task_id=...&turn=...` 与 `GET /agent/blueprint/task-turns?task_id=...` 供桌面端流程图页读取各轮整理状态与命中的蓝图节点。
  4. 更新 `SKILL.md`：告知主 Agent 当在蓝图中看到带 `provenance` 的规则或关系、且需要了解历史背景/排障踩坑细节时，可直接调用 `blueprint.recall_turn({ task_id, turn })` 秒级回溯。
- **验收单测**：
  - `ast_patch` 写入 `static provenance` 后，原有方法体/注释逐字节保留，重复写入同一 `(task_id, turn)` 幂等去重，超过 5 条自动裁剪；
  - `knowledge_graph` 正确输出节点与边的 `provenance`；
  - `blueprint.recall_turn` 可跨会话回读历史轮次证据卡。

---

### Phase 3：后台异步「蓝图整理委派（`BlueprintArchivist`）」

- **新增文件**：`src/server/builtin_plugins/blueprint/archivist.rs`
- **关联改动**：
  - `src/server/agent_service/routes.rs`（`L1343` `on_task_turn_finished` 旁挂载 `archivist::on_main_turn_finished`）
  - `src/server/builtin_plugins/blueprint/mod.rs`
  - （可选增强）在上下文压缩触发处增加压缩前结算钩子，提前把即将被压缩的读取轨迹结算进账本
- **实现要点**：
  1. **异步队列与防重入**：
     - 维护按 `workspace` 串行执行的异步队列（同一 `task_id` 连续快速触发时合并队列，只消费最新未整理轮次）；
     - 仅对普通主会话（排除 `observer`、内部虚拟/委派会话）触发，杜绝递归套娃。
  2. **低成本整理执行**：
     - 优先选用 `delegate_agent` 配置的廉价/快模型（未配置则回退主模型）；
     - 整理提示词只喂入：当前轮 `TurnEvidenceCard` + `blueprint.search` 命中的少量已有相关蓝图类摘要；
     - 整理委派被严格限制在**只读查证（`io.read` / `blueprint.search` / `blueprint.read_module`）+ 蓝图增量写入（`blueprint.patch_class_metadata` / `patch_class_method` / `patch_class_relation` / `upsert_module` / `upsert_relations`）**，禁止改业务源码、禁止跑 shell；
     - 宿主在整理委派调用蓝图写入工具时，自动校验或补齐本次的 `provenance = { task_id, turn }`。
  3. **实时状态事件（供流程图节点展示）**：
     - 整理开始时向 `agent_task_events` 写入 `blueprint/archivist_status`（`{ turn, status: "summarizing" }`），并更新 `blueprint_turn_evidence.archivist_status`；
     - 整理完成写入 `blueprint/archivist_status`（`{ turn, status: "applied", summary, touched_nodes, touched_edges, undo_id }` 或 `status: "skipped"` / `"failed"`）。
- **验收单测**：
  - 验证同工作区串行防并发写冲突；
  - 验证委派会话本身不会递归触发新一轮整理；
  - 验证状态流转 `summarizing -> applied` 正确记录 `touched_nodes/touched_edges` 与 `provenance`。

---

### Phase 4：桌面端「流程图页」升级与 UE 蓝图双向穿梭（`desktop-iced`）

- **改动文件**（注意保持每文件 `< 2000` 行，必要时拆子模块）：
  - `desktop-iced/src/views/chat/conversation.rs`（`L30-L38`）
  - `desktop-iced/src/views/right_panel/flow_graph.rs`
  - `desktop-iced/src/views/workbenches/blueprint.rs` & `blueprint_graph.rs` & `blueprint_drawer.rs`
  - `desktop-iced/src/state/`（新增选中聚焦的 `FlowBlueprintHighlight { task_id, turn }` 与每轮蓝图状态缓存）
  - `desktop-iced/src/app/update_blueprint.rs` & `kernel/`（对接 `/agent/blueprint/task-turns`）
- **实现要点**：
  1. **同对话底部共享主输入框**（`conversation.rs`）：
     - 当 `app.chat_sub_view == ChatSubView::Flow` 时，不再只渲染画布，而是采用 `top_header + Flow 主区域 + 复用 view_composer(...)` 的三段布局；
     - 切到流程图页也能直接继续发消息、中断、切换模型与权限模式（零重复状态）。
  2. **轮次卡片内嵌「蓝图整理节点」**（`flow_graph.rs`）：
     - 每个 Turn 卡片突出展示：本轮意图、触达文件/符号、可折叠的原始工具步骤（默认收起），以及一个醒目的**蓝图整理子节点**：
       - `summarizing`：脉动状态「委派正在整理实时蓝图…」；
       - `applied`：高亮胶囊「已更新项目蓝图 · `+X 节点 / +Y 关系`（点击查看）」；
       - `skipped`：极淡灰字「本轮无结构沉淀」。
  3. **点击节点 ↔ UE 风格实时蓝图画布双向穿梭**（`blueprint_graph.rs` + `blueprint_drawer.rs`）：
     - **流程图 → 蓝图编辑器**：点击某轮的蓝图整理节点，弹出/切入**当前项目唯一的实时 UE 风格拖拽蓝图编辑器**，自动高亮 `provenance` 命中该 `(task_id, turn)` 的节点与连线，并在顶部提供 `高亮第 N 轮 | 全局正常` 开关；
     - **蓝图编辑器 → 流程图**：在蓝图编辑器右侧属性抽屉查看任意节点/连线时，展示其 `provenance` 来源列表（如 `确定于：当前会话 · 第 11 轮`），点击直接跳回流程图页并滚动定位到该轮现场卡片。
- **验收标准**：
  - `cargo test --manifest-path desktop-iced/Cargo.toml no_desktop_iced_source_exceeds_2000_lines` 通过；
  - 使用 `headless_ui` 对 `流程图`（含底部输入框、轮次蓝图整理中/已完成节点）与 `UE 蓝图画布（本轮高亮态）` 截图验收，确认无遮挡、无溢出、Pure Paper 风格一致。

---

## 四、给 QuickAgent 的推荐执行指令

你可以直接在 QuickAgent 里用下面这句话启动，让它按阶段推进并逐段验证：

> 请阅读 `docs/PLAN_BLUEPRINT_TURN_ARCHIVIST_AND_FLOW.md`，严格按 **Phase 1 → Phase 2 → Phase 3 → Phase 4** 顺序逐步实现。每完成一个 Phase 先跑对应单元测试（Phase 4 额外跑 `no_desktop_iced_source_exceeds_2000_lines` 与 `headless_ui` 截图自检），确认全绿后再进入下一个 Phase；遵循 `AGENTS.md` 中的跨平台路径与单文件 `< 2000` 行规范。
