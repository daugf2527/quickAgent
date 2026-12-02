# PLAN: Multi-Language Post-Edit Syntax Guard (`tree-sitter` + Config Parsers)

## 1. 背景与目标

QuickAgent 在 `edit_file` / `write_file` / `replace_range` / `apply_edits` 落盘后会自动调用 `refresh_written_index`（[src/tools/workspace.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/tools/workspace.rs#L1191)），但目前仅对 4 门已有符号索引的语言（Rust、TS/JS、Python、Go）做解析检查；对于 Java、C/C++、C#、Shell、HTML/CSS、JSON/YAML/TOML 等高频文件直接返回 `{"status": "not_applicable"}`。

结果是在多文件连续修改场景下，如果中间某个文件漏了 `}`、`;`、引号或逗号，必须等到最后跑 `mvn`/`gradle`/`cmake`/`g++` 才会炸出大量级联报错，白白多走 1–2 轮重编译 + LLM 推理（每次多耗 30–120 秒）。

本计划在不引入重型外部 LSP 进程的前提下，复用宿主已内置的 `tree-sitter = "0.25.8"` 与原生结构化解析器，新增一层 **毫秒级落盘即检语法保险丝（Post-Edit Syntax Guard）**：
- **纯内置、跨平台零外部依赖**（Linux / Windows / macOS 均无需安装 JDK / clangd / Node）。
- **只做保险丝，不阻断落盘**：文件正常写入，存在语法错误时当场在 `index_refresh` 中返回编译器级诊断（`L<line>:<col>: <具体原因> | <出错源码行>`），把 2–3 轮编译压成 1 轮。
- **降低误报的护栏**：专门处理 `.h` C/C++ 判别、JSONC（如 `tsconfig.json`）注释、以及 C/C++ 老文件宏误报的增量对比过滤。

---

## 2. 目标语言清单（按真实项目频率与收益分级）

### 已覆盖（走现有专属索引 + 编译器级诊断）
- **Rust** (`.rs`) — `syn` + 词法分隔符扫描
- **TypeScript / JavaScript** (`.ts`, `.tsx`, `.js`, `.jsx`, `.mjs`, `.cjs`) — `swc_ecma_parser`
- **Python** (`.py`) — `rustpython-parser`
- **Go** (`.go`) — `tree-sitter-go`

> **顺带增强**：目前这 4 门语言若所在工作区尚未初始化符号索引，`refresh_written_index` 会返回 `not_initialized` 而不做语法检查；接入 Syntax Guard 后，即使未建符号索引，落盘时也会直接跑单文件语法快检。

### Phase 1（首批内置，覆盖 ~95% 主流开发与配置场景）

| 类别 | 语言 / 格式 | 扩展名（大小写不敏感） | 解析后端 | 典型痛点 |
|---|---|---|---|---|
| **后端 / 系统** | **Java** | `.java` | `tree-sitter-java` | Maven/Gradle 编译慢，少 `}` / `;` 级联报错多 |
| **系统 / 客户端** | **C** | `.c`（及 C 风格 `.h`） | `tree-sitter-c` | CMake/GCC 报错级联严重 |
| **系统 / 游戏 / AI** | **C++** | `.cc`, `.cpp`, `.cxx`, `.hh`, `.hpp`, `.hxx`（及 C++ 风格 `.h`） | `tree-sitter-cpp` | 模板/头文件错位导致编译耗时极长 |
| **桌面 / 游戏 / 企业** | **C#** | `.cs` | `tree-sitter-c-sharp` | .NET / Unity 高频语言 |
| **前端 / 样式** | **HTML** | `.html`, `.htm` | `tree-sitter-html` | 标签未闭合、属性引号错位 |
| **前端 / 样式** | **CSS** | `.css` | `tree-sitter-css` | 规则块未闭合导致整段样式失效 |
| **脚本 / CI / 构建** | **Shell (Bash)** | `.sh`, `.bash` | `tree-sitter-bash` | 少 `fi`/`done`/`"` 直接执行风险大 |
| **配置文件（零新 C 依赖）** | **JSON** | `.json`（排除 JSONC 特例） | 已有 `serde_json` | `package.json` / `plugin.json` / `tauri.conf.json` 少逗号或尾逗号直接炸构建 |
| **配置文件（零新 C 依赖）** | **YAML** | `.yaml`, `.yml` | 已有 `yaml_serde` | CI / Docker Compose / K8s 缩进错位极高频 |
| **配置文件** | **TOML** | `.toml` | `toml`（或轻量校验） | `Cargo.toml` / `pyproject.toml` 高频修改 |

### Phase 2（按需扩展，不阻塞首批落地）
- **Kotlin** (`.kt`, `.kts`) — Android / JVM
- **Swift** (`.swift`) — iOS / macOS
- **SQL** (`.sql`) — 数据库迁移脚本
- **PHP / Ruby** (`.php`, `.rb`) — 传统 Web 后端

---

## 3. 架构设计与关键细节

### 3.1 提炼公共 Tree-Sitter 诊断引擎
在 [src/index/parse_diagnostic.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/index/parse_diagnostic.rs) 抽取统一诊断工具（复用 `go_index/parser.rs` 刚落地的实现并升级）：

公共诊断器遍历有错误的分支，收集带行列、类型、原因及源码行的诊断。回执在去重和旧诊断过滤之后才格式化：最多展示三条，并附上剩余条数。

关键改进：
1. **UTF-8 字符列号换算**：tree-sitter 的 `Point.column` 是 UTF-8 字节偏移；遇到中文注释或字符串时，通过 `line[..byte_col.min(line.len())].chars().count() + 1` 转为真实字符列号（防在非 UTF-8 边界 panic，使用 `floor_char_boundary` 或安全切片）。
2. **去重与上限**：最多返回前 `3` 条诊断，若总数超过 3 条，尾部追加 `(+N more syntax errors)`。
3. **`go_index/parser.rs` 同步复用该函数**，消除重复遍历逻辑。

### 3.2 新增模块 `src/index/syntax_guard.rs`
职责：针对给定 `(path, before_content: Option<&str>, after_content: &str)` 返回结构化语法快检结果，**不写 SQLite、不建符号表**，小文件以低延迟为目标（不是固定时限）。

有提交时的文本快照时直接使用它，否则限量读取落盘文件。检查结果直接映射到下面的 `index_refresh` 回执。

#### 核心护栏（防误报设计）
1. **文件大小上限**：超过 `2 MiB` 返回 `syntax_skipped`，原因为 `size_limit`，不阻塞大文件写入。
2. **跨平台扩展名归一化**：统一 `ext.to_ascii_lowercase()`，兼容 Windows 大写扩展名（`.JAVA`、`.CPP`、`.JSON`）与 `\\?\` 路径前缀。
3. **`.h` 头文件 C vs C++ 自动判定**：
   - 先用轻量特征探测（是否包含 `namespace `、`class `、`template<`、`template `、`std::`、`public:`、`private:`、`protected:`、`extern "C"` 或 `constexpr`），或同目录存在 `.cpp`/`.cc`/`.cxx` 文件；
   - 命中则用 `tree-sitter-cpp`，否则用 `tree-sitter-c`，避免纯 C 头文件里把 `class`/`new`/`delete` 变量名误判为语法错。
4. **JSONC 白名单放行**：
   - 对已知允许注释/尾逗号的 JSON 文件（如 `tsconfig.json`、`tsconfig.*.json`、`jsconfig.json`、`.vscode/*.json`、`.devcontainer/devcontainer.json`、`*.jsonc`），不直接套严格 `serde_json` 报错（当前实现直接跳过并标明 `jsonc`），杜绝把合法 `tsconfig.json` 报红。
5. **C/C++ 老文件宏误报的增量对比（最关键的防误报机制）**：
   - C/C++ 的某些重度宏（如自定义 X-macro、编译器扩展属性）在 tree-sitter 下可能原本就存在非零 `ERROR` 节点。
   - 对 **编辑类操作（`edit_file` / `replace_range` / `apply_edits`）**，当 `language` 为 `c` / `cpp` 时：
     - 若编辑后解析出现错误，顺手对编辑前内容 `before_content` 解析一次；
     - 仅报告**新引入的错误**（按 `(kind, message, trimmed_source_line)` 和出现次数抵消旧诊断，再截取前三条）；
     - 若编辑前后错误完全一致，返回 `Ok`（不在结果里制造噪声）。
   - 对新建文件（`write_file` 创建）直接报告全部错误。

### 3.3 统一接入落盘返回协议
接入点全部集中在 [src/tools/workspace.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/tools/workspace.rs#L1191) `refresh_written_index`（以及 `edit_file` / `replace_range` / `write_file` / `apply_edits` 调用处传入可选 `before_text`）：

- **已有 4 门索引语言（Rust/TS/Py/Go）**：
  - 索引已初始化：保持现有 `updated` / `incomplete` 逻辑不变。
  - 索引未初始化（`Ok(false)`）：直接跑单文件语法快检，返回：
    - 正常：`{"status": "syntax_ok", "language": "<lang>", "index_initialized": false}`
    - 有错：`{"status": "syntax_error", "language": "<lang>", "file_status": "parse_error_or_partial", "error": "L...", "index_initialized": false}`
- **Syntax Guard 覆盖的新语言（Java/C/C++/C#/HTML/CSS/Bash/JSON/YAML/TOML）**：
  - 正常：`{"status": "syntax_ok", "language": "<lang>"}`（紧凑字段，几乎零 token 占用）
  - 有错：`{"status": "syntax_error", "language": "<lang>", "file_status": "parse_error_or_partial", "error": "L42:18: MISSING ; | ..."}`
- **未执行语法检查**：返回 `{"status": "syntax_skipped", "language": "<lang>", "reason": "<reason>"}`。原因包括 `size_limit`（超过 2 MiB）、`jsonc`（已知宽松 JSON 格式）和 `non_utf8`（从磁盘读取的非 UTF-8 内容）。这不表示语法通过。
- **其他非代码文件（`.md`, `.txt`, `.png` 等）**：保持 `{"status": "not_applicable"}`。

---

## 4. 依赖版本与跨平台构建确认

`Cargo.toml` 当前已锁定 `tree-sitter = "0.25.8"` 与 `tree-sitter-go = "0.25.0"`。新增依赖需严格对齐 `tree-sitter 0.25` ABI（均使用 `tree-sitter-language 0.1`），并确认在 Linux GCC/Clang、Windows MSVC、macOS Clang 三端编译零警告：

- `tree-sitter-java = "0.23"`（需核实兼容 `tree-sitter 0.25` / `tree-sitter-language` 的最新 0.23.x 版本）
- `tree-sitter-c = "0.23"` / `"0.24"`
- `tree-sitter-cpp = "0.23"`
- `tree-sitter-c-sharp = "0.23"`
- `tree-sitter-html = "0.23"`
- `tree-sitter-css = "0.23"`
- `tree-sitter-bash = "0.23"`
- `toml = "0.8"`（或使用 `Cargo.lock` 中已存在的 `toml` 版本，避免重复拉大依赖树）

> 注意：执行 Phase 1 前先查一次 crates.io / 本地 cargo cache 中各 grammar crate 与 `tree-sitter 0.25.8` 的精确兼容版本，确保 `Cargo.lock` 不引入第二套冲突的 `tree-sitter` 主版本。

---

## 5. 分阶段实施步骤

### Stage 1：公共 Tree-Sitter 诊断器与 `syntax_guard` 核心框架
1. 在 `src/index/parse_diagnostic.rs` 新增 `tree_sitter_diagnostics`（支持 UTF-8 字符列号、去重、前 3 条截断 + 剩余计数），并让 `src/index/go_index/parser.rs` 复用。
2. 新建 `src/index/syntax_guard.rs`，先接入零新依赖的 **JSON（含 JSONC 白名单）/ YAML / TOML** + **Rust/TS/Py/Go 未初始化索引兜底**。
3. 在 `src/tools/workspace.rs`（`refresh_written_index`）及 `edit_file` / `replace_range` / `write_file` / `apply_edits` 接入 `before_content` 透传与 `syntax_ok` / `syntax_error` 返回。

### Stage 2：接入 7 门 Tree-Sitter 语言 Grammar
1. 在 `Cargo.toml` 添加兼容 `tree-sitter 0.25` 的 `java` / `c` / `cpp` / `c-sharp` / `html` / `css` / `bash` grammar crate。
2. 在 `src/index/syntax_guard.rs` 接入上述 7 门语言、`.h` C/C++ 自动判别、以及 C/C++ 编辑前后增量错误过滤。
3. 确保所有路径与扩展名处理遵循跨平台规范（`AGENTS.md`：大小写不敏感扩展名、`/` 与 `\` 兼容、`\\?\` 剥离）。

### Stage 3：全量单元测试与回归验证
1. 为每种新增语言编写正反两类单元测试：
   - 合法源码返回 `syntax_ok`（含中文注释/UTF-8 字符串、CRLF 换行、大写扩展名如 `Main.JAVA`）。
   - 典型语法错误（缺 `}`、缺 `;`、未闭合字符串、多余 `)`、YAML 缩进错、JSON 尾逗号）返回精确 `L<line>:<col>` + 错误原因 + 源码行片段。
   - 护栏专测：
     - 纯 C `.h` 含 `int class = 1;` 不误报；C++ `.h` 含 `namespace foo { class A {}; }` 正常识别；
     - `tsconfig.json` 带 `//` 注释不误报；
     - C++ 老文件已有不可解析宏，编辑无关行时不报旧错、编辑引入新 `}` 缺失时精确报新错；
     - 未初始化符号索引的工作区修改 `.rs`/`.ts`/`.py`/`.go` 时仍能即刻触发语法诊断。
2. 端到端测试：`edit_file` 与 `apply_edits` 编辑 `.java` / `.cpp` / `.json` 文件，验证返回 JSON 中的 `index_refresh` 字段契约。
3. 执行回归：
   ```bash
   cargo test --offline --bin codex-workspace-mcp index::
   cargo test --offline --bin codex-workspace-mcp file_edit::
   cargo test --offline --bin codex-workspace-mcp batch_edits::
   cargo test --offline --bin codex-workspace-mcp tool_wiring_invariants::
   ```
   确保零编译警告、既有测试全绿。
