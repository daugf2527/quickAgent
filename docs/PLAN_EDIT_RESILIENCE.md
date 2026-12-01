# Agent 批量编辑与文本锚点容错兜底改造计划（`PLAN_EDIT_RESILIENCE`）

> **给执行 Agent 的说明**：
> - **目标**：让 `apply_edits` 与 `file_edit` 在坚守「单文件内部绝对原子、绝不破坏语法」底线的前提下，尽可能避免或兜底 AI 偶发的单字符上下文笔误，杜绝“一个文件漏写一个括号，导致整批 7 个文件全部回滚重来”的雪崩式浪费。
> - **约束**：
>   - 严格遵守仓库根目录 `AGENTS.md` 中的跨平台开发规范（Linux / Windows / macOS 三端路径、行尾 `\r\n`/`\n`、盘符与 `\\?\` 前缀兼容）。
>   - 本计划仅改动以下 4 个核心文件及其对应单元测试，**禁止回退或覆盖无关未提交改动**：
>     - `src/tools/batch_edits.rs`
>     - `src/tools/file_edit.rs`
>     - `src/runtime/single_agent/model_call.rs`
>     - `src/runtime/agent_program/declarations.rs`

---

## 0. 背景与真实案例复盘

在真实大批量重构任务中，模型调用 `io.apply_edits` 一次修改 7 个文件时，第 5 个文件（`frontend/src/plugins/host.ts`）仅想删除第 31 行的 `declare module '@deepseek-ai/cordis' ...`，但模型把未改动的第 29–30 行当作上下文一并写入了 `old_text` 与 `new_text`，其中第 29 行把 `  })` 漏写成了 `  }`：

- **实际文件内容（29–31 行）**：
  ```ts
    })
  }
  declare module '@deepseek-ai/cordis' { interface Context { pluginHost: PluginHost } }
  ```
- **模型提交的 `old_text` / `new_text`**：
  - `old_text`: `"  }\n}\ndeclare module '@deepseek-ai/cordis' { interface Context { pluginHost: PluginHost } }"`
  - `new_text`: `"  }\n}"`

这次单字符笔误暴露了当前编辑链路的 **3 个短板**：
1. **`batch_edits.rs` 默认 `atomic = true`**：1 个文件失败直接作废另外 6 个完全合法的文件，而 `vm_driver.rs:58-60` 中已经写好的 `partial` 增量补修机制（只补发 `failed_files`）几乎从未被触发。
2. **`batch_edits.rs` 在 `atomic = true` 下预检遇到第一个错误就 `?` 提前退出**：如果第 5 个和第 7 个文件同时有小错误，模型修完第 5 个重跑才会暴露第 7 个，多浪费整轮推理。
3. **`file_edit.rs` 缺少「未改动上下文前后缀剥离」安全兜底**：当前已有精确匹配、行尾空白容错（`find_trailing_ws_spans`）、整块缩进偏移/Tab-Space 容错（`find_indent_shifted_spans`），但当错误发生在 `old_text` 与 `new_text` 完全一致的未改动边缘上下文行时，会直接失败。

---

## Phase 1：跨文件默认「单文件原子 + 文件间隔离」与全量预检汇总

**涉及文件**：`src/tools/batch_edits.rs`

### 1.1 默认模式改为 `atomic = false`（单文件原子，跨文件互不连坐）
- 将 `apply()` 中：
  ```rust
  let atomic = args["atomic"].as_bool().unwrap_or(true);
  ```
  调整为：
  ```rust
  let atomic = args["atomic"].as_bool().unwrap_or(false);
  ```
- 同步更新 `definitions()` 中的 schema 默认值与描述：
  - `"atomic": { "type": "boolean", "default": false, "description": "Default false: each file commits atomically on its own so valid files succeed and only failed files need patching via failed_files. Set true only when cross-file all-or-nothing rollback is strictly required." }`
- **行为保证**：
  - 单个文件内部的多条 `edits` 依然 100% 原子（任何一条 `edit` 失败，该文件完全不落盘）。
  - 7 个文件里 6 个成功、1 个失败时：成功的 6 个直接写入并刷新索引，返回值包含 `changed: 6, failed: 1, files: [...]`，触发 `vm_driver.rs` 中既有的 `partial` 路径，将草稿存入 `globalThis.__lastFailedEdit.args` 并提示模型仅补发失败文件。

### 1.2 `atomic = true` 预检改为「全量扫描 + 一次返回所有失败文件」
- 修改 `apply()` 中预检循环（约 `src/tools/batch_edits.rs:209-230`）：
  - 不再在遇到第一个错误时用 `?` 中断整个循环；
  - 对所有 `merged` 文件完整执行 `prepare()`，收集全部失败项 `Vec<PreflightFailureItem>`（含 `file_index`, `path`, `edit_index`, `error`）；
  - 当 `atomic == true` 且失败列表非空时，**不写入任何文件**，返回携带全部失败详情与 `failed_files` 数组的结构化错误（保留向后兼容的 `"batch preflight failed; no files changed"` 关键字与单文件错误格式，同时在多文件失败时列出全部失败文件与各自的 `closest_lines`）。
- 检查 `src/runtime/single_agent/host_tools.rs` 或 `vm_driver.rs` 中提取 `failed_files` 的逻辑，确保多文件预检失败时 `failed_files` 数组能完整透传全部失败项，而不仅仅只有第 1 项。

### 1.3 Phase 1 单元测试
在 `src/tools/batch_edits.rs` 的 `#[cfg(test)] mod tests` 中更新并新增测试：
1. `default_non_atomic_commits_valid_files_and_reports_only_failed_file`：默认不传 `atomic` 时，`a.txt` 成功落盘、`b.txt` 失败回报 `failed: 1` 且 `b.txt` 保持原样。
2. `explicit_atomic_true_writes_nothing_and_collects_all_preflight_failures`：显式 `atomic: true` 且 3 个文件中有 2 个失败时，0 个文件被修改，且错误中同时包含 2 个失败文件的路径与 `file_index` / `edit_index`。
3. `single_file_remains_atomic_when_second_edit_in_same_file_fails`：默认 `atomic: false` 下，单个文件含 2 条编辑且第 2 条失败时，该文件 100% 保持原样不落盘。

---

## Phase 2：单文件「未修改上下文前后缀剥离 + 邻域校验」第 4 级安全兜底

**涉及文件**：`src/tools/file_edit.rs`

### 2.1 触发时机
在 `text_edits_with_ranges_replace_all` 中，单条 `edit`（非 `replace_all` 模式）按优先级依次尝试：
1. 精确匹配（`select_anchor`）
2. 行尾空白容错匹配（`find_trailing_ws_spans`）
3. 整块缩进偏移 / Tab-Space 容错匹配（`find_indent_shifted_spans`）
4. **新增第 4 级**：未修改上下文前后缀剥离匹配（`find_trimmed_context_span`）

### 2.2 严苛安全算法与三道防误改红线
实现辅助函数 `find_trimmed_context_span(source: &str, old_text: &str, new_text: &str, line_hint: Option<usize>) -> Option<(usize, usize, String)>`（返回替换字节区间 `(byte_start, byte_end)` 与对应的 `core_new`）：

1. **按行切分并剥离相同前后缀**：
   - 将 `normalize(old_text)` 与 `normalize(new_text)` 按行切分（保留是否有尾换行信息）。
   - 仅当 `old_lines.len() >= 2` 且与 `new_lines` 存在至少 1 行**完全相同（trim 后或原文完全一致）**的公共前缀行或公共后缀行时才继续：
     - 剥离首部逐行完全一致的 `prefix_lines`（但保证至少保留 1 行 `core_old`）；
     - 剥离尾部逐行完全一致的 `suffix_lines`（同样保证至少保留 1 行 `core_old`）。
2. **红线 1 — `core_old` 必须是非平凡有效代码**：
   - 计算 `core_old` 去除空白字符后的长度，要求 `non_ws_chars >= 12`（拒绝纯 `}`、`return;`、空行等高碰撞短锚点）。
3. **红线 2 — `core_old` 在目标文件中必须唯一命中**：
   - 用既有精确匹配（或行尾空白/缩进容错）在 `source` 中定位 `core_old`：
     - 若命中次数 `== 1`：通过；
     - 若命中次数 `> 1` 且提供了有效的 `line_hint` 能按 `select_anchor` 同等规则唯一消歧：通过；
     - 否则直接返回 `None`（宁可拒绝也不猜测）。
4. **红线 3 — 邻域上下文相似度校验**：
   - 取 `source` 中该命中行正上方（对应 `prefix_lines`）与正下方（对应 `suffix_lines`）的真实行，与被剥离的上下文行逐行计算字符/token 相似度（例如 Dice 系数或编辑距离归一化相似度）：
   - 对非空上下文行要求平均相似度 `>= 0.60`（例如真实行 `"  })"` 与误写行 `"  }"` 相似度高于阈值，且不会把完全无关的位置误当成目标）。
   - 特别保护：只替换 `core_old` 对应的字节区间为 `core_new`，**原文件中与 `prefix_lines` / `suffix_lines` 对应的真实行一个字节都不改动**（彻底避免把真实文件的 `  })` 误改写成 `  }`！）。
5. **换行符保真**：
   - 替换时严格沿用原文件的 `\r\n` / `\n` 行尾格式，并正确处理纯删除场景（如 `core_new` 为空时连带移除该行行尾换行，不留多余空行）。

### 2.3 Phase 2 单元测试
在 `src/tools/file_edit.rs` 的 `#[cfg(test)] mod tests` 中新增以下单测：
1. `trimmed_context_fallback_heals_single_char_typo_in_unchanged_prefix_without_corrupting_syntax`：
   - 完整复现本次真实案例：真实文件含 `  })\n}\ndeclare module '@deepseek-ai/cordis' ...`，模型传入 `old_text: "  }\n}\ndeclare module ..."`, `new_text: "  }\n}"`。
   - 断言编辑成功、第 31 行被干净删除、且**第 29 行的 `  })` 原封不动未被破坏**。
2. `trimmed_context_fallback_heals_typo_in_unchanged_suffix_with_crlf`：
   - 验证 Windows `\r\n` 文件与后缀上下文单字符笔误场景，断言保留 `\r\n` 且未改坏后缀行。
3. `trimmed_context_fallback_rejects_trivial_short_core_old`：
   - 剥离后若 `core_old` 仅为 `"}"` 或 `"break;"`（不足 12 非空字符），必须拒绝，返回 `InvalidEdit`。
4. `trimmed_context_fallback_rejects_ambiguous_core_old_without_line_hint`：
   - `core_old` 在文件里出现 2 次且无 `line_hint` 时，必须拒绝，返回错误。
5. `trimmed_context_fallback_rejects_unrelated_surrounding_context`：
   - `core_old` 虽然唯一，但文件实际邻域行与被剥离的上下文毫无关系（相似度 < 0.60）时，必须拒绝。

---

## Phase 3：同步工具声明与系统提示词

**涉及文件**：
- `src/runtime/agent_program/declarations.rs`
- `src/runtime/single_agent/model_call.rs`

### 3.1 更新 `apply_edits` 类型与说明
- 在 `declarations.rs` 中确认 `apply_edits` 的 `atomic?: boolean` 注释说明与 Phase 1 一致（默认 `false` 单文件原子隔离；强事务才传 `true`）。
- 在 `model_call.rs`（约第 92–108 行）更新编辑提示：
  - 说明 `io.apply_edits` 默认单文件原子、跨文件互不连坐（`atomic: false`），仅强耦合跨文件事务需显式传 `atomic: true`；
  - 引导模型尽量写**最精简的唯一 `old_text` 锚点**（避免顺手抄入大量无关的边缘括号/上下文行），遇到重复代码优先传 1-based `line_hint` 消歧；
  - 失败后直接复用 `globalThis.__lastFailedEdit.args` 仅补发 `failed_files`，不重发已成功文件、不重新生成 `new_text`。
- 检查并同步 `src/runtime/single_agent/model_call.rs` 及 `tests/` 下任何断言 `io.apply_edits` 文案的单元测试。

---

## Phase 4：验收与回归检查

按以下顺序执行验收（编译前先检查磁盘空间 ≥ 20 GB，遵守 `AGENTS.md`）：

```bash
# 1. 批量编辑单元测试（Phase 1）
cargo test --lib tools::batch_edits

# 2. 单文件编辑与第 4 级兜底单元测试（Phase 2）
cargo test --lib tools::file_edit

# 3. Runtime 提示词与 VM 失败草稿透传单测（Phase 3）
cargo test --lib runtime::single_agent

# 4. 确认无新增编译 warning
cargo check --tests
```

### 验收通过标准
- [ ] `tools::batch_edits`、`tools::file_edit`、`runtime::single_agent` 全部测试通过；
- [ ] 真实复现用例（`  })` vs `  }` 上下文单字符笔误）能够自动安全兜底且不破坏原文件第 29 行语法；
- [ ] 默认 `apply_edits` 中 1 个文件失败时，其余合法文件正常落盘，返回 `failed_files` 供增量补修；
- [ ] 显式 `atomic: true` 时 0 文件落盘且一次性汇总全部失败文件；
- [ ] 无新增编译警告，未触碰任何计划外文件。
