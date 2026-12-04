# Blueprint 蓝图架构审计与 SWC AST 中间态演进建议

> 审计对象：`codex-workspace-mcp` 内置插件 `src/server/builtin_plugins/blueprint/`（`js_modules.rs`、`knowledge_graph.rs`、`runtime_graph.rs`、`observer_blueprint.rs`、`mod.rs`、`SKILL.md`、`tool.json`）及工作区实测产物 `.quickagent/blueprint/inbox.json`。  
> 审计日期：2026-12-04

---

## 一、总体结论：大方向对劲，但处于新旧两轨「半收口」状态

Blueprint 的核心定位是**面向代码仓库的 Code-KG（可执行代码类架构记忆）**。与文档型 RAG Code-KG 相比，二者形成了非常对称、各自契合场景的双范式：

| 场景 | 推荐范式 | 事实源与编译方向 | 适用原因 |
| :--- | :--- | :--- | :--- |
| **文档型知识库 RAG Code-KG**（海量文档/规程） | **Graph-First** | Neo4j 存图 AST（`Subject ↔ Entry`）→ 查询 `t=0` JIT 正向编译成轻骨架 ES6 类 | 类数量成百上千、方法体为统一模板，需按问题实时裁剪与重排 |
| **代码仓库 Blueprint 蓝图**（6–50 个粗粒度业务类） | **Code-First** | `.quickagent/blueprint/modules/**/*.js` 为事实源 → SWC 反向解析真实 AST 出图 → 拓扑打包预加载至 VM `BP` | 规模可控、可随 Git 评审，且方法体允许编写 `io.read(...)` 等真实业务探查代码 |

**工程亮点**：
- 基于 `swc_ecma_parser` / `swc_ecma_visit` 做真实 JS AST 抽取（继承 `extends`、组合 `new Foo()`、方法调用链与源码锚点），避开了脆弱正则；
- `strip_module_syntax` 通过字节 `Span` 替换保留原始行号，`bundle_modules_for_vm` 按拓扑顺序打包，配合 `VM_BUNDLE_CACHE` 目录树指纹缓存，底座写得很扎实。

**核心痛点**：当前代码库仍同时保留了旧 JSON 画布轨与新 JS 模块轨，且检索、容错、Observer 去重和增量修改存在 5 个具体隐患，建议优先收口。

---

## 二、源码审计发现的 5 个具体问题

### 【P0】新旧两套数据轨并存打架，`SKILL.md` 严重过时
- **涉及位置**：
  - `src/server/builtin_plugins/blueprint/tool.json`（暴露 18 个工具，旧 JSON 轨与新 JS 轨混排）
  - `src/server/builtin_plugins/blueprint/mod.rs`（`workspace_blueprint_hint`，L182–L192）
  - `src/server/builtin_plugins/blueprint/SKILL.md`（全篇 L1–L51）
- **问题现象**：
  - 旧轨用 `entities.json` + `graphs/*.json` + `blueprint.open({})` 返回小写句柄 **`bp`**；
  - 新轨用 `modules/**/*.js` + `relations.json` + `upsert_module` / `read_module` / `upsert_relations` / `search` / `graph_path`，VM 预加载大写全局 **`BP`**；
  - `mod.rs` 的运行时提示在教模型调 `new BP.<namespace>.<Class>().<method>()`，但 **`SKILL.md` 中完全未出现 `BP`、`upsert_module`、`read_module`、`upsert_relations`、`graph_path`**，仍在教模型走旧的 `upsert_entities` + `upsert_graph` + `blueprint.open({})`。
- **风险**：Agent 读完 Skill 后在 `bp` / `BP` 与 18 个新旧工具之间反复摇摆，新建蓝图时仍可能写回旧 JSON 结构。
- **修复建议**：
  1. 重写 `SKILL.md`，确立纯 JS 模块（`BP` + `upsert_module` + `upsert_relations` + `search` + `graph_path`）为唯一主路径；
  2. 在 `tool.json` 中将旧 `upsert_entities` / `upsert_graph` / `open` 明确标注为 legacy 兼容接口（或默认隐藏，仅在检测到旧 `manifest.json` 时启用）。

---

### 【P1】`blueprint.search` 对中文查询几乎「半盲」
- **涉及位置**：`src/server/builtin_plugins/blueprint/knowledge_graph.rs`（`tokenize`，L82–L107；`search`，L567–L625）
- **问题现象**：
  - `tokenize()` 仅依赖 `ch.is_alphanumeric()` 与驼峰切分；在 Rust 中中文字符均满足 `is_alphanumeric()` 且词间无空格，因此中文查询（如 `"登录鉴权失败"`）会被合并成**单个超长 token**；
  - 当类摘要写的是 `"用户登录与 Token 校验"` 时，整串 `contains` 不命中、token 交集为 0，检索直接漏召回；且目前没有向量语义检索兜底。
- **修复建议**：
  1. **立即可做（零依赖）**：在 `tokenize()` 中识别连续 CJK 字符段，同时输出连续 2-gram（双字切分）和完整片段；
  2. **中期增强**：当项目蓝图类数超过 50 个时，为每个类摘要 + 方法签名挂一层轻量向量索引（复用宿主模型目录的 Embedding 接口或本地轻索引）。

---

### 【P1】`bundle_modules_for_vm` 全量预加载且缺乏模块级异常隔离
- **涉及位置**：
  - `src/server/builtin_plugins/blueprint/js_modules.rs`（`bundle_modules_for_vm`，L1172–L1318）
  - `src/server/builtin_plugins/blueprint/mod.rs`（`workspace_blueprint_vm_bundle`，L99–L131）
- **问题现象**：
  1. **单点故障连累全局**：所有 `.js` 模块被拼进同一个顶层 `const BP = (() => { ... })();` 中执行。只要任意一个模块存在顶层运行时异常（如引用了尚未导出的符号或非法访问），整个预加载就会失败回退为空，**导致所有正常蓝图类在当前轮全部消失**；
  2. **规模扩展瓶颈**：每轮全新空 VM 都需重新 parse & eval 工作区全部模块；项目增长到 30–100 个模块后会持续拖慢每轮启动。
- **修复建议**：
  1. **立即止血**：每个模块 IIFE 外层包裹独立 `try { ... } catch (err) { __errors[ns] = String(err); }`，把失败隔离在单模块内并在 `BP.__errors` 中暴露诊断，绝不拖垮其他模块；
  2. **按需加载**：模块数超过阈值（如 > 20 个）时，改为按 `blueprint.search` 命中的命名空间子集或按 `BP.load("namespace")` 动态按需注入。

---

### 【P2】Observer 写入 `inbox.json` 缺少同任务去重与状态覆写
- **涉及位置**：`src/server/builtin_plugins/blueprint/observer_blueprint.rs`
- **实测复现证据**：在 `rag-go/.quickagent/blueprint/inbox.json` 中，同一任务 `source_task_id = task_4444e5a5...` 在 12 分钟内连续写入了 **3 条 `pending` 建议**：
  - `obs-879ba54d`（09:50）与 `obs-f8d2491f`（09:51）内容几乎完全重复，均写明「`:9005` 必须保持绑定 `127.0.0.1`，不能改为 `0.0.0.0`」；
  - `obs-98b6062d`（10:02）又记录「已调整为 `0.0.0.0:9005`，覆盖此前约束」；
  - 三条互相重复甚至自相矛盾的条目全部以 `pending` 堆积在收件箱里。
- **修复建议**：
  - 写入新 submission 前，检查已有 `status == Pending` 条目：若 `source_task_id` 相同且 `title` 高度重合或 `anchor_files` 交集占比高，直接以更高 `source_seq` 的新版本**原地更新替换旧条目**（并将旧条目归档为 `superseded` 或覆盖），保持 inbox 干净无矛盾。

---

### 【P2】标识符 Unicode 支持与跨命名空间同名类消歧
- **涉及位置**：
  - `src/server/builtin_plugins/blueprint/js_modules.rs`（`normalize_namespace`，L149–L157）
  - `src/server/builtin_plugins/blueprint/runtime_graph.rs`（`js_ident`，L15–L43）
  - `src/server/builtin_plugins/blueprint/knowledge_graph.rs`（`by_bare` 解析，L191–L200）
- **问题现象**：
  - `js_ident` 仅接受 ASCII 字母数字，纯中文实体名会退化成 `Item` / `Item_2`；
  - 多个命名空间存在同名类（如 `auth.Store` 与 `order.Store`）时，`by_bare` 裸名回退容易连错边，且依赖类名后缀猜 `EntityKind`（`infer_js_class_kind`）在非英文或业务命名下容易全落成 `Service`。
- **修复建议**：
  - `js_ident` 放开 Unicode 字母（参照 ES6 合法标识符规则）；
  - 跨模块边解析优先绑定当前模块真实 `imports` 映射表，只在同命名空间内做裸名回退，避免跨命名空间误连；支持类静态属性 `static kind = "..."` 显式覆盖后缀猜测。

---

## 三、演进建议：用 SWC AST 作为蓝图中间态，实现无损增量修改

### 1. 为什么选「Code-First + SWC Surgical AST Patch」，而不是「纯 JSON IR 全量重生成」？

| 方案 | 做法 | 优点 | 缺点 | 结论 |
| :--- | :--- | :--- | :--- | :---: |
| **路线 A：`.js` 为事实源 + SWC AST 外科手术式局部编辑（推荐）** | 磁盘保留可读 `.js`；所有增删改操作通过 SWC 解析定位目标节点 `Span`，只改局部字节区间并回写（类似 `ts-morph` / Babel Codemod） | **100% 保留方法体内的真实 JS 探查代码、注释和原始行号格式**；Git diff 极小；UI 拖拽、Observer 与 Agent 统一走确定性原语 | 需封装 5 个 AST 局部修改函数（基于已有 `swc_ecma_parser` 即可完成） | **强烈推荐** |
| **路线 B：纯 JSON/DB IR 存库 + 全量重生成 `.js`** | 类定义全存在 JSON/SQLite/Neo4j，每次修改改 IR 后全量 codegen 生成 `.js` | 对齐文档型 RAG Code-KG 模式 | Blueprint 方法体包含自由 JS 业务代码与注释，塞进 JSON 字符串后会丢 IDE 高亮、破坏 Git diff | 不建议照搬 |

### 2. 双向 AST 中间态架构图

```mermaid
flowchart LR
    FS[".quickagent/blueprint/modules/**/*.js\n（唯一事实源 · Git 友好 · 可直接执行）"]

    subgraph READ["读路径：AST 反向投影（已有底座）"]
        R1["SWC Parser → Module AST"] --> R2["KnowledgeGraphSnapshot\n（画布 / 中文搜索 / 最短路径 / 影响分析）"]
        R1 --> R3["bundle_modules_for_vm\n（每模块独立 try/catch 隔离 → globalThis.BP）"]
    end

    subgraph WRITE["写路径：SWC Surgical AST Patch（建议新增 ast_patch.rs）"]
        W0["写入入口统一收口：\n① 前端画布拖拽/编辑\n② Observer 自动巡检\n③ Agent 工具调用"] --> W1["SWC 解析现有 .js → 定位目标 Class/Property/Method Span"]
        W1 --> W2["节点级确定性局部修改\n（绝不整文件重写、不丢失方法体与注释）"]
        W2 --> W3["SWC 二次语法校验 + 原子写盘（tmp + rename）"]
    end

    FS --> R1
    W3 -->|"原子更新 .js，自动失效 VM_BUNDLE_CACHE"| FS
```

### 3. 建议新增的 5 个核心 AST 节点原语（`src/server/builtin_plugins/blueprint/ast_patch.rs`）

全部基于已有的 `swc_ecma_parser` + 字节区间 `Span` 替换（零新增重型依赖，天然复用 `strip_module_syntax` 的同一套 Span 编辑技巧）：

1. **`patch_class_metadata({ namespace, class_name, add_anchors?, remove_anchors?, add_rules?, remove_rules?, summary? })`**
   - 定位目标 `ClassDecl` 内的 `static anchors = [...]` / `static rules = [...]` 数组 `Span`；
   - 原地去重追加或删除元素；若静态属性尚不存在，自动插入在类体首部，零影响其他方法。
2. **`upsert_class_method({ namespace, class_name, method_name, method_code })`**
   - 先用 SWC 单独校验 `method_code` 语法合法性；
   - 若类内已存在同名 `ClassMethod`，按其 `Span` 原地无损替换；若不存在，精准插在类体右花括号 `}` 之前。
3. **`set_class_relation({ namespace, class_name, kind: "extends" | "composes", target_namespace, target_class, prop_name? })`**
   - 自动检查模块顶部是否已有对应 `import { Target } from "..."`，缺失则按相对路径插入；
   - 精确修改 `class Foo extends Target` 或在类体插入 `prop = new Target();` 组合字段。
4. **`rename_class({ namespace, old_name, new_name })`**
   - 跨工作区扫描全部 `modules/**/*.js` 的 SWC AST，同步替换类声明、`import`/`export` 绑定、`extends` 父类和 `new OldName()` 调用，一次性完成跨文件重构。
5. **`remove_class_member({ namespace, class_name, member_name })`**
   - 精准删除过期方法或废弃锚点属性，并保留其余成员完好无损。

---

## 四、分阶段实施建议

| 阶段 | 目标 | 涉及文件 | 预期收益 |
| :--- | :--- | :--- | :--- |
| **Phase 1（立刻止血，~0.5 天）** | 重写 `SKILL.md` 统一指向 `BP` / JS 模块轨；`knowledge_graph.rs` 补 CJK 2-gram 中文分词；`bundle_modules_for_vm` 每模块加 `try/catch` 隔离；`observer_blueprint.rs` 加同任务 `pending` 去重覆写 | `SKILL.md`、`knowledge_graph.rs`、`js_modules.rs`、`observer_blueprint.rs` | 彻底消除新旧轨精分、中文搜索可用、单模块异常不连累全局、收件箱零冲突重复 |
| **Phase 2（AST 增量编辑引擎，~1–2 天）** | 新增 `ast_patch.rs` 实现 5 个 SWC `Span` 节点级修改原语，并在 `routes.rs` / `tool.json` 暴露统一增量写接口；前端画布编辑与 Observer 自动应用切到 AST Patch | `ast_patch.rs`（新增）、`routes.rs`、`tool.json`、`observer_blueprint.rs` | UI 拖拽、Observer 和 Agent 随时无损增删改类与关系，旧 `entities.json`/`graphs/*.json` 可彻底收口退场 |
| **Phase 3（大项目扩展，按需）** | 模块数超阈值时改为按命名空间按需加载；为蓝图类增加轻量向量语义索引与跨命名空间精确 `import` 边消歧 | `mod.rs`、`js_modules.rs`、`knowledge_graph.rs` | 支撑百级蓝图类规模的高速检索与低开销 VM 启动 |
