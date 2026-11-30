# 计划：可执行 JS 类蓝图 + 知识图谱 + 观察者自动生效 + UE 风格图块连线

> 分支：`feat/context-as-code-v2`  
> 核心理念：**Context as Code** — 蓝图类直接用**纯合法 JavaScript 代码**表达（既是项目架构与知识节点，又是 `run_js` 里可直接执行的项目专属 SDK），由 SWC AST 自动构建**知识图谱（关系拓扑与多跳推理）**，所有观察者共享搜索、先搜再合并/抽基类并自动生效，前端用 **ReactFlow 虚幻引擎（UE）风格图块连线**可视化展示、重连与直编源码。

---

## 1. 架构总览（代码层 × 图谱层 × 观察者闭环 × UE 画布）

```text
┌──────────────────────────────────────────────────────────────────────┐
│ 1. 代码层（单一可执行真相源）：.quickagent/blueprint/modules/**/*.js │
│    - 文件路径即命名空间（base/vehicle.js -> base.vehicle）            │
│    - 原生 JS class / extends（单继承基类）                            │
│    - 原生 JS 类属性组合（ev = new XiaomiSU7(), phone = new Xiaomi15()）│
│    - 跨类串联方法（一调即在 run_js 中跨多类执行并返回实时结果）       │
├──────────────────────────────────────────────────────────────────────┤
│ 2. 知识图谱层（AST 自动抽取 + 显式语义边合并）                        │
│    - 节点：Namespace / Class / Method / Anchor(File/Env/Rule)         │
│    - AST 自动边：BELONGS_TO / EXTENDS / COMPOSES / CALLS / ANCHORS    │
│    - 显式语义边：MUST_SYNC / GUARDS / TRIGGERS / READS / WRITES       │
│    - 图查询：blueprint.search（含相似类提示）/ path / neighbors / impact│
├──────────────────────────────────────────────────────────────────────┤
│ 3. 观察者共享检索 + 自动应用闭环                                      │
│    - 观察前先调用 blueprint.search 共享查看全局命名空间、类与关系图   │
│    - 沉淀时：命中相似类即合并、同类抽 extends 基类、聚合做属性组合    │
│    - 后端 SWC 语法校验后直接落盘（modules/*.js + playbooks/*.json）   │
│    - 下一轮新会话 run_js 自动挂载 bp.<namespace>.<Class> 可直接执行   │
├──────────────────────────────────────────────────────────────────────┤
│ 4. 前端蓝图工作台（UE 蓝图风格 ReactFlow）                            │
│    - 类卡片带命名空间头、紫色 ◆ 继承引脚、蓝色 ● 组合属性引脚、       │
│      白色/翠绿 ▶ 方法调用流引脚、红/琥珀虚线红线约束                  │
│    - 支持 onConnect 拖线、onReconnect 改端点重连、链路高亮            │
│    - 支持直接用 CodeMirror 6 编辑纯 JS 模块源码，保存即刷新图谱       │
└──────────────────────────────────────────────────────────────────────┘
```

---

## 2. 分阶段实施计划

### Phase 1A：纯 JS 模块存储 + SWC AST 解析 + 知识图谱索引引擎

**涉及文件**：
- `src/server/builtin_plugins/blueprint/js_modules.rs`（新增）
- `src/server/builtin_plugins/blueprint/knowledge_graph.rs`（新增）
- `src/server/builtin_plugins/blueprint/model.rs`
- `src/server/builtin_plugins/blueprint/store.rs`

**核心能力**：
1. **纯 JS 模块存储（`.quickagent/blueprint/modules/<ns_path>.js`）**
   - 命名空间校验：支持多级点分或斜杠路径（如 `xiaomi.ev` ↔ `xiaomi/ev.js`），严格拒绝 `..`、绝对路径与非法字符，跨平台统一 POSIX `/`。
   - **SWC 语法校验**：写入前使用项目已引入的 `swc_ecma_parser` 解析，语法错误直接拦截并返回精确行列号。
   - **AST 结构抽取**（`swc_ecma_ast`）：
     - 解析 `import { X } from '...'` 建立跨命名空间符号表；
     - 解析 `class Foo extends Bar` → 类节点 + `EXTENDS` 边；
     - 解析类字段：
       - `static anchors = [...]` → `ANCHORS` 文件锚点边（自动剥离 `:line` / `#Lline` 并做跨平台路径归一）；
       - `static rules = [...]` / `static invariants = [...]` → 红线规则；
       - `ev = new XiaomiSU7()` → 组合属性 + `COMPOSES` 边；
       - 普通配置字面量字段（`host = '201'`, `port = 9005`）→ `CFG/ENV` 属性；
     - 解析类方法（含 `async` 方法）：遍历方法体识别 `this.<prop>.<method>()`、`this.<method>()`、`new <Class>().<method>()` → 自动生成 `CALLS` 方法调用链边；识别 `io.read('...')` 等锚点引用；
     - 提取前导注释 / JSDoc 作为类与方法摘要。
2. **统一知识图谱引擎（`knowledge_graph.rs`）**
   - 合并三路来源为同一张可查询知识图谱：
     1. `.quickagent/blueprint/modules/**/*.js` 的 AST 节点与边；
     2. `.quickagent/blueprint/relations.json`（显式跨类语义边：`MUST_SYNC` / `GUARDS` / `TRIGGERS` / 手动拖拽连线）；
     3. 兼容旧 `.quickagent/blueprint/entities.json` & `graphs/*.json`。
   - 提供核心图算法：
     - `search(query, namespace, file_path)`：跨命名空间、类、方法、属性、锚点与 Playbook 检索，并计算**相似类候选**（共享锚点文件或名称词元重合，供观察者直接合并/抽基类）；
     - `neighbors(node_id, depth)`：多跳上下游邻居；
     - `shortest_path(from, to)`：BFS 跨类最短关联路径；
     - `impact(target)`：沿反向 `EXTENDS` / `COMPOSES` / `CALLS` / `MUST_SYNC` / `GUARDS` 计算影响面。
3. **可执行 `run_js` 打包器（`bundle_for_vm`）**
   - 按 `EXTENDS` 与 `import` 依赖做拓扑排序，把所有 `.quickagent/blueprint/modules/**/*.js` 拼装成无全局命名冲突的纯 JS 引导脚本，挂载到全局 `bp` 命名空间对象上（如 `bp.xiaomi.Xiaomi`、`bp.base.ElectricVehicle`，无冲突类名同时挂便捷顶层引用）。

---

### Phase 1B：`run_js` 实时挂载 + 后端自动应用引擎 + HTTP/工具接口

**涉及文件**：
- `src/runtime/single_agent/context_engine.rs`
- `src/server/builtin_plugins/blueprint/package.rs`
- `src/server/builtin_plugins/blueprint/tool.json`
- `src/server/builtin_plugins/blueprint/routes.rs`
- `src/server/builtin_plugins/blueprint/mod.rs`
- `src/server/builtin_plugins/blueprint/tests.rs`

**核心能力**：
1. **`run_js` 自动挂载可执行 `bp` SDK**
   - 在 `context_engine.rs` 启动每轮 `Runtime::new_repl` 时，若当前工作区存在 `.quickagent/blueprint/modules/**/*.js`，自动将拓扑打包后的纯 JS 类定义装载到 VM 的 `bp` 命名空间（仅纯类/函数定义，零副作用，编译异常降级不影响会话启动）。
   - 主会话可直接 `const app = new bp.app.RagGo(); await app.inspectWebDeployContext();` 一步串联执行；只读观察者受 `observer::filter_libraries` 裁剪保护，只读查询串联方法同样可执行，写操作自然被隔离。
2. **新增工具与 HTTP 路由**
   - Tool（`package.rs` & `tool.json`）：
     - `blueprint__search`（ReadOnly — 主会话与所有观察者共享）
     - `blueprint__graph_path`（ReadOnly — 查两类/方法间最短关系路径）
     - `blueprint__read_module`（ReadOnly — 读取指定命名空间 JS 源码）
     - `blueprint__upsert_module`（WorkspaceWrite — SWC 校验并写入/更新命名空间 JS 模块）
     - `blueprint__upsert_relations`（WorkspaceWrite — 写入跨类语义边）
   - HTTP API（`routes.rs`）：
     - `GET /api/blueprint/kg`：返回完整知识图谱（命名空间树、UE 节点/引脚、全量类型边、相似类提示、模块列表）
     - `GET / PUT / DELETE /api/blueprint/modules`：读写/校验/删除纯 JS 蓝图模块
     - `PUT /api/blueprint/relations`：保存画布拖拽/重连产生的语义关系边
     - `POST /api/blueprint/apply-observer-note`：确定性自动应用观察者呈报（Playbook 智能去重合并 + 纯 JS 模块 SWC 校验落盘 + 语义边增量合入 + 完整 Undo 快照）
     - `POST /api/blueprint/inbox/{id}/undo`：按前快照安全撤销自动应用（区分新建删除与合并回滚）
     - `POST /api/blueprint/inbox/apply-all`：一键批量应用存量 `pending` 线索
3. **`workspace_blueprint_tail` 防稀释排序**
   - 优先保留 `pinned` > `manual/ai_merged` > `observer_auto`（限制自动条目槽位），并简明提示可用的 `bp.<ns>.<Class>` 可执行类入口。

---

### Phase 2：观察者「先搜 → 合并/抽基类 → 自动生效」前端闭环

**涉及文件**：
- `src/server/builtin_plugins/blueprint/observer.rs`
- `frontend/src/experimental/blueprintObserver/observerProtocol.ts`
- `frontend/src/experimental/blueprintObserver/BlueprintObserverHost.tsx`
- `frontend/tests/blueprint-observer.test.mjs`

**核心能力**：
1. **观察者提示词升级**：
   - 将 `blueprint.search`、`blueprint.graph_path`、`blueprint.read_module` 纳入观察者只读白名单；
   - 明确纪律：巡检与收尾前先 `blueprint.search` 查看全局已有命名空间与类；有现成只读串联方法可直接调用验证；产出 `blueprint-note` 时对照已有类合并/抽 `extends` 基类/写组合属性或跨类串联 JS 方法。
2. **解析容错 + 默认自动应用 + 修复 `localStorage` 时序**：
   - `parseObserverBlueprintNote` 支持常见字段别名并解析可选 `modules`（纯 JS 类代码）与 `relations`（图谱边）；
   - `ObserverPrefs.autoApplyBlueprint` 默认 `true`；仅在 HTTP `res.ok` 后才记录 `localStorage` 去重键，失败不锁死并展示错误提示；成功后弹出轻提示支持一键「查看」或「撤销」。

---

### Phase 3：UE 风格 ReactFlow 图块连线 + 拖拽重连 + CodeMirror JS 直编

**涉及文件**：
- `frontend/src/builtin_plugins/blueprint/types.ts`
- `frontend/src/builtin_plugins/blueprint/api.ts`
- `frontend/src/builtin_plugins/blueprint/BlueprintNode.tsx`
- `frontend/src/builtin_plugins/blueprint/BlueprintEdge.tsx`
- `frontend/src/builtin_plugins/blueprint/InspectorDrawer.tsx`
- `frontend/src/builtin_plugins/blueprint/page.tsx`
- `frontend/src/builtin_plugins/blueprint/style.module.css`

**核心能力**：
1. **UE 蓝图视觉语言升级**：
   - 类卡片标题栏展示命名空间徽标 + 类名 + `</>` 源码编辑按钮 + 紫色 `◆ extends` 继承引脚；
   - 属性区支持蓝色 `●` 类引用/组合引脚（如 `ev ● ──▶ XiaomiSU7`）；
   - 方法区升级为 UE 箭头 `▶` 执行流引脚（左进右出）；
   - 边样式按关系清晰区分：`extends`（紫虚线）、`composes`（青蓝实线）、`calls`（翠绿/白流向实线）、`must_sync`/`guards`（红/琥珀警示虚线）。
2. **交互增强**：
   - ReactFlow 开启 `onConnect` 拖线与 `onReconnect` 改端点重连，持久化到知识图谱；
   - 选中节点/引脚高亮完整上下游链路，压暗无关节点；
   - 左侧栏新增「命名空间模块树（JS 类）」+ Playbook「自动沉淀」角标与一键 Pin/Undo + 存量待审线索「一键全部应用」提示条；
   - 内嵌复用 `CodeFileEditor`（CodeMirror 6）直接在工作台编辑/新建 `.quickagent/blueprint/modules/*.js` 源码，保存时实时 SWC 校验并刷新 UE 画布与知识图谱。

---

## 3. 验证与验收标准
1. **Rust 单测**（`cargo test --release --bin codex-workspace-mcp --features internal-daily-report -- blueprint`）：
   - SWC 解析 `ElectricVehicle` / `Smartphone` / `XiaomiSU7 extends ElectricVehicle` / `Xiaomi { ev = new XiaomiSU7(), phone = new Xiaomi15() }`，准确抽出命名空间、`EXTENDS`、`COMPOSES`、`CALLS`、`ANCHORS` 边与方法签名；
   - 拓扑打包并在真实 `agent_program::Runtime` VM 中执行跨类串联方法（`new bp.xiaomi.Xiaomi().inspectAll()`），直接返回跨类组合结果；
   - `blueprint.search` 命中跨类/锚点并返回相似类提示，`shortest_path` 算出多跳关系路径；
   - `apply_observer_note` 幂等合并（同会话 + 锚点重合度）、SWC 语法拦截、跨平台 Windows 路径与行号清洗、`undo` 精确回滚（新建删除 & 合并恢复前快照）。
2. **前端单测与构建**（`npm --prefix frontend run build` + `node --test frontend/tests/blueprint-observer.test.mjs frontend/tests/blueprint-playbook.test.mjs`）：
   - 别名容错解析、`modules`/`relations` 解析、`localStorage` 失败不锁死；
   - TypeScript 0 错误、Vite 构建通过，同步更新本地 Release 可执行文件。
