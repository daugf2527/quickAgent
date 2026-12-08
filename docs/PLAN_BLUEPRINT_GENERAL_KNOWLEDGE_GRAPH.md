# Blueprint → 通用知识图谱（General Knowledge Graph）演进改造计划

> **核心定位**：Blueprint 的本质是**通用知识图谱（Knowledge Graph）**，代码架构（`code.*`）只是其中的一类领域，而不是全部。
> 无论是软件研发、Office 文档分析（Word/Excel/PDF/PPT/Markdown）、数据库建模、SSH 运维排障、产品/业务规则沉淀，还是纯聊天模式下的调研与决策，都应能无缝沉淀、检索、关联与溯源。

---

## 0. 设计原则与向后兼容红线

1. **存储格式与协议 100% 向后兼容**：
   - 继续沿用 `.quickagent/blueprint/modules/**/*.js` + `relations.json` + `playbooks/` + SQLite `blueprint_turn_evidence`；
   - 既有项目的代码类（`export class ...`）、`/api/blueprint/*` 与 `/agent/blueprint/*` 路由、`blueprint__*` 工具名全部保持兼容，不做破坏性迁移。
2. **双层知识空间（天然复用现有工作区机制）**：
   - **项目知识图谱（Project KG）**：代码/项目会话（`kind = 'code'`）自动沉淀到 `<project_workspace>/.quickagent/blueprint/`；
   - **个人/全局知识图谱（Chat KG）**：纯聊天会话（`kind = 'chat'`）通过已有的 `session_browser::task_workspace` 自动落到 `chat_assets_dir(state_root)/.quickagent/blueprint/`，不再要求先绑定代码仓库。
3. **编译与验收纪律（避免反复链接耗时）**：
   - 批量改完后端 Phase 1–3 后跑 **1 次** `cargo check --tests`；
   - 批量改完前端 Phase 4 后跑 **1 次** `cargo check --manifest-path desktop-iced/Cargo.toml --tests`；
   - 最后集中运行 **1 次** 后端定向 `cargo test` + **1 次** `desktop-iced` 定向 `cargo test`（含 `< 2000` 行守卫）+ **1 次** `headless_ui` 验收。
   - 严格遵守 `AGENTS.md`（Windows/Linux/macOS 路径规范、`desktop-iced/src/*.rs < 2000` 行、不改 `frontend/`、不弹真实 GUI 窗口）。

---

## Phase 1：通用知识图谱数据模型与解析器扩展（后端核心）

### 1.1 扩充通用实体类型与语义关系词表（`src/server/builtin_plugins/blueprint/model.rs`）
- **现状**：`EntityKind` 与 `Relation` 仅含软件工程术语（`Service`、`TriggerApi`、`Calls`、`Http` 等）。
- **改造**：
  1. 向后兼容扩充 `EntityKind`（保留原有全部枚举值）：
     - 通用知识节点：`Concept`（概念/术语）、`Document`（文档/合同/报告）、`Dataset`（数据表/指标/数据集）、`Person`（人物/角色）、`Organization`（组织/团队/客户）、`Process`（业务流程/工作流）、`Policy`（规则/规范/约束）、`Decision`（决策/结论）、`Asset`（系统/设备/资源）、`Host`（服务器/环境）、`Incident`（故障/事件/排障记录）。
  2. 向后兼容扩充 `Relation`（保留原有全部枚举值）：
     - 通用知识边：`RelatesTo`、`DependsOn`、`BelongsTo`、`PartOf`、`Defines`、`References`、`Owns`、`Produces`、`Consumes`、`Causes`、`Mitigates`、`Supersedes`、`DerivedFrom`。
  3. 扩展锚点模型（`clean_anchor_path` → 增加 `clean_anchor_ref`）：
     - 本地工作区相对路径继续规范化为 POSIX `/`（含 `#symbol` / `:line`）；
     - 同时原生放行结构化非文件资源锚点：`https://...`、`http://...`、`db://...`、`ssh://...`、`doc://...`、`session://...`（仍拒绝非法路径穿越 `..`、绝对盘符路径与临时 `.tmp/.log` 文件）。

### 1.2 JS 知识实体元数据扩展（`js_modules.rs` / `ast_patch.rs` / `knowledge_graph.rs` / `package.rs`）
- **改造**：
  1. 在 `ParsedJsClass`（`js_modules.rs:85`）和 `KgNode`（`knowledge_graph.rs`）上新增可选字段（`#[serde(default)]`）：
     - `entity_kind: Option<String>`（对应 JS 类内可选 `static kind = "concept" | "document" | "policy" | "decision" | "dataset" | "host" | "process" | "service" | ...`，缺省时按现有逻辑推断为代码模块/服务）；
     - `tags: Vec<String>`（对应 JS 类内可选 `static tags = ["pricing", "q4"]`）；
     - `domain: String`（从 `namespace` 首段提取或显式 `static domain = "..."`，如 `code`、`domain`、`docs`、`data`、`ops`、`decision`）。
  2. 在 `ast_patch.rs` 与 `blueprint__patch_class_metadata` 中支持增量 patch `kind`、`tags`、`summary`、`rules`、`anchors`、`provenance`，保持其余源码字节原样不动。
  3. 在 `knowledge_graph::search_knowledge_graph` 中支持按 `entity_kind` / `tags` / `domain` 检索匹配，不再局限于类名和代码路径。

### 1.3 修正 `verify.rs` 对非代码实体的漂移校验（`src/server/builtin_plugins/blueprint/verify.rs`）
- **现状**：所有 `anchors` 默认当作本地代码文件检查存在性，纯概念/文档/外部 URL/DB/SSH 实体会被误报“缺失源码文件”。
- **改造**：
  - 仅对**本地工作区文件锚点**做文件存在性与 Git 变更检查；
  - 对 `https://`、`db://`、`ssh://`、`session://` 等非文件资源锚点跳过本地文件缺失检查；
  - 无本地文件锚点的纯知识节点（如 `Decision`、`Policy`、`Concept`，仅靠 `provenance` 溯源到会话轮次）视为健康节点，不报 drift 告警。

---

## Phase 2：通用轮次证据提取与归档门控（`turn_evidence.rs`）

### 2.1 文件与非文件资源证据双轨采集
- **现状**：`turn_evidence.rs:9, 265, 303` 用 `SOURCE_EXTENSIONS` 把非源码文件全部丢弃，且不记录 DB / Office / SSH / 搜索 / 附件等工具活动。
- **改造**：
  1. 将 `SOURCE_EXTENSIONS` 保留专供 `code_map::search` 提取代码符号；
  2. 新增 `KNOWLEDGE_FILE_EXTENSIONS`（涵盖源码 + `.md` `.txt` `.rst` `.docx` `.xlsx` `.xls` `.pptx` `.pdf` `.csv` `.tsv` `.sql` `.json` `.yaml` `.yml` `.toml` `.xml` `.html` `.ini` `.conf`），所有读写上述文件的操作均进入 `read_files` / `edited_files`；
  3. 在 `TurnEvidenceCard` 新增 `#[serde(default)] touched_resources: Vec<String>`（及 SQLite 兼容列 `touched_resources_json TEXT NOT NULL DEFAULT '[]'`，通过幂等 `ALTER TABLE` 兼容旧库），记录非源码工具与附件证据（每项裁剪为简洁结构化标签，受 6 KB 卡片上限约束）：
     - 用户消息附带的文档/图片附件（如 `attachment:Q4预算.xlsx`）；
     - Office 工具调用（`word__*` / `excel__*` / `pdf__*` / `ppt__*` -> `doc:<path>`）；
     - Database Studio 工具（`db__*` -> `db:<connection>/<table_or_op>`）；
     - SSH 运维工具（`ssh__*` -> `ssh:<host>`）；
     - 网络检索/抓取（`web_search` / `fetch` / `browser*` -> `web:<query_or_domain>`）。
  4. 仅当存在源码文件且 `workspace` 已存在索引库时才调用 `extract_symbols`（保持不污染项目目录的既有约束）。

### 2.2 重写领域无关的 `is_worth_archiving` 门控
- **改造**（`turn_evidence.rs:326`）：
  - **直接放行（高价值事实）**：
    1. 编辑了任意受跟踪文件（代码、文档、配置、数据表脚本等）；
    2. 读取了 ≥ 2 个受跟踪文件；
    3. 调用了实质性知识/工作台工具（`touched_resources` 非空：Office 文档操作、DB 查询/改表、SSH 运维、网页调研、带附件分析）且 `assistant_summary` 非空（≥ 80 字）；
  - **纯对话知识放行（无文件/工具，但有高密度结论）**：
    4. `assistant_summary` 达到一定信息密度（如 `>= 220` 字符）且包含稳定知识信号词（不限于架构，扩展为：`结论`、`决定`、`确定`、`方案`、`规则`、`规范`、`流程`、`定义`、`边界`、`约束`、`口径`、`指标`、`根因`、`原因是`、`排障`、`对比`、`架构`、`数据流`、`协议`、`decision`、`policy`、`rule`、`workflow`、`spec`、`conclusion`、`root cause`、`definition`、`architecture`）；
  - **继续跳过（零成本过滤噪音）**：
    - 短寒暄（“你好”、“谢谢”、“收到”）、简短翻译/润色/单句问答、无工具且摘要很短的对话。

---

## Phase 3：后台归档器与 Skill 全面升级为“通用知识图谱视角”

### 3.1 升级 `archivist.rs` 提示词与能力边界（`src/server/builtin_plugins/blueprint/archivist.rs`）
- **改造**：
  1. 重写 `build_prompt`：
     - 角色升级为 **KnowledgeGraphArchivist（通用知识图谱归档器）**；
     - 明确指示：根据本轮证据所属领域选择合适的命名空间（如 `code.*`、`domain.*`、`docs.*`、`data.*`、`ops.*`、`decision.*`），用 `static kind` 标注节点类型（`concept`/`document`/`dataset`/`policy`/`decision`/`process`/`host`/`incident`/`service` 等），用 `static tags` 标注主题标签；
     - 纯知识/规则/决策/文档实体不需要强行写空方法，只需沉淀准确的 `summary`、`rules`、`anchors`（可为文件、URL、`db://`、`ssh://` 或留空）和 `relations`；代码模块则继续沉淀类/方法/源码锚点；
     - 严格保持只读查证 + 增量写图谱，绝不碰业务文件、Shell、网络或 Git；无稳定可复用知识时返回“本轮无需更新知识图谱”且不做任何写入。
  2. 确认 `on_main_turn_finished` 对 **`kind = 'chat'`** 会话同样生效：
     - 经 `task_workspace` 解析到 `chat_assets_dir(state_root)`；
     - 归档子任务将该目录作为 `project_workspace` 写入 `agent_session_meta`（`archived = 1, kind = 'archivist'`），实现纯聊天知识自动沉淀到个人通用知识图谱，且与项目知识图谱互不干扰。

### 3.2 更新 Skill 与工具说明（`SKILL.md`、`tool.json`、`plugin.json`）
- 将 `SKILL.md` 和工具描述从“仅代码架构蓝图”更新为“**通用知识图谱（支持代码、文档、业务概念、数据、运维与决策，代码模块可执行验证）**”，给出清晰的多领域命名空间与实体示例，引导主 Agent 在非代码场景也主动用 `blueprint.search` / `blueprint.recall_turn` 复用历史沉淀。

---

## Phase 4：桌面端 `desktop-iced` 通用知识图谱体验适配

### 4.1 知识空间切换：项目图谱 + 个人/聊天图谱
- **现状**：工作台里的蓝图视图只取当前代码项目 `active_workspace()`，在纯聊天模式（`SidebarMode::Chat`）下切到蓝图看不到聊天沉淀的知识图谱。
- **改造**：
  - 后端 `/api/blueprint/projects`（或新增只读字段）与桌面端蓝图工作台支持查看「**通用 / 聊天知识图谱**（对应 `chat_assets_dir`）」以及所有已注册项目图谱，在 `SidebarMode::Chat` 下默认定位到通用知识图谱。

### 4.2 节点类型区分、标签展示与文案泛化
- **涉及文件**：`desktop-iced/src/kernel/types_and_parsers.rs`、`desktop-iced/src/views/workbenches/blueprint.rs`、`blueprint_graph.rs`、`blueprint_drawer.rs`、`desktop-iced/src/views/right_panel/flow_graph.rs`（所有文件严格 `< 2000` 行）。
- **改造**：
  1. 前端 `KgNode` 解析新增 `entity_kind`、`tags`、`domain`；
  2. 图谱画布与侧边详情抽屉：
     - 按 `entity_kind` 显示清晰的中文类型胶囊与差异化柔和配色（如 `概念`、`文档`、`数据`、`规则/决策`、`运维`、`代码/服务`）；
     - 支持按领域/类型筛选节点，并展示 `tags`、非文件资源锚点（URL / DB / SSH / 文档路径）以及点击直达来源轮次的 `provenance`；
     - 语义关系边显示友好中文标签（如 `属于`、`依赖`、`引用`、`定义`、`导致`、`缓解`、`产出`、`调用`、`读写`）；
  3. Flow 视图与入口文案自然兼容通用场景（例如“知识图谱：已归档 · 2 节点 · 1 关系” / “查看图谱”），不显得违和。

---

## 集中验证清单（按编译纪律一次性执行）

### 1. 后端单测（`cargo test --lib server::builtin_plugins::blueprint::`）
补充覆盖以下场景的单测：
1. **非代码文档/Office/DB/SSH/网页证据提取**：读取 `.docx` / `.xlsx` / `.md`、调用 `db__*` / `ssh__*` / `web_search`、附带用户附件时，`read_files` / `touched_resources` 正确采集且 `worth_archiving == true`；
2. **纯对话高密度决策轮次**：无文件操作但包含清晰业务规则/决策结论（≥ 220 字）时 `worth_archiving == true`，而短寒暄仍为 `false`；
3. **通用实体解析与 `patch_class_metadata`**：解析并增量 patch `static kind = "policy"`、`static tags = ["pricing"]`、非文件资源锚点（`https://...`、`db://...`）；
4. **`verify_sync` 零误报**：纯概念/决策节点及 `https://`/`db://` 锚点不产生缺失源码文件告警；
5. **Chat 模式双目录隔离**：`kind = 'chat'` 会话归档落盘到 `chat_assets_dir/.quickagent/blueprint/`，不污染任意代码仓库也不污染 `%APPDATA%` 根目录。

### 2. 前端单测与 `headless_ui` 视觉验收
```powershell
cargo test --manifest-path desktop-iced/Cargo.toml -- blueprint flow no_desktop_iced_source_exceeds_2000_lines
```
- 补充前端解析单测：验证 `KgNode` 正确解析 `entity_kind`、`tags` 与通用语义关系边；
- 通过 `headless_ui`（禁止弹真实窗口）检查知识图谱画布在混合包含「代码服务 + 业务概念 + 文档 + 决策规则」节点时的节点胶囊、标签、边文案及抽屉详情排版清晰无截断。
