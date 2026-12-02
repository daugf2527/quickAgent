# PLAN: `file_edit` 行号偏移补偿 + 桌面端排队撤回编辑与附件清空

## 1. 背景与问题清单

本计划一次解决两类高频影响体验的真 Bug：

1. **后端编辑工具 `line_hint` 漂移假歧义 + 单文件短路报错**（[src/tools/file_edit.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/tools/file_edit.rs)）
   - 一次向同一文件传入多条 `edits`（例如 18 条）时，前面的 edit 插入/删除若干行（如 `+71` 行）会把下方文本整体下移；
   - `text_edits_with_ranges_replace_all` 按顺序边应用边匹配后续锚点，但直接拿调用方传的**原始行号 `line_hint`** 去和已偏移的文本做比较，撞上 `select_anchor` 的 `best.0 <= 30` 阈值（第 568 行），导致明明唯一最近、次近相距 3000+ 行的编辑被误判为 `old_text is ambiguous`；
   - 且单文件内遇到第 1 个失败 edit 就立即 `return Err` 短路，未把同文件其余失败 edit 一起报出，造成修完一个又撞下一个的多轮返工。

2. **桌面端「排队」三大交互缺陷**（[desktop-iced/src/state.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/state.rs)、[desktop-iced/src/main.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/main.rs)、[desktop-iced/src/views/chat.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/views/chat.rs)）
   - **排队不清空输入框图片且丢弃附件绑定**：`queued_prompts` 目前只是 `Vec<String>`，`Message::QueuePrompt` 只清空 `draft`，完全没有拿走 `composer_attachments`（导致图片留在输入框里没清空、纯图片无法排队、出队时附件错绑或丢失）；
   - **排队无法撤回重新编辑**：排队条右侧只有 `×`（直接删除丢弃），缺少把排队内容和图片回填到输入框重新编辑的入口；
   - **自动出队覆盖用户正在输入的草稿与新图**：`PopNextQueuedPrompt` 目前直接调用 `self.state.set_draft(next)` 再触发 `SendPrompt`，如果此时用户正在输入框打字或刚贴了新图，会被直接覆盖/混发；
   - **伴随聊天 `CodeChatDock` 排队未独立建队**：`Message::CodeChatQueuePrompt` 目前直接转发 `CodeChatSend`，需与主聊天对齐拥有完整排队/附件/撤回编辑能力。

---

## 2. Phase 1：修复 `file_edit.rs` 的 `line_hint` 行号偏移与单文件全量失败收集

### 2.1 动态跟踪已应用编辑的行号偏移
修改 [src/tools/file_edit.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/tools/file_edit.rs#L1045-L1160) 中的 `text_edits_with_ranges_replace_all`：

1. 在循环中记录每条已成功应用编辑的偏移信息：
   ```rust
   struct AppliedLineShift {
       /// 该次编辑替换起点在“当前应用前（或原始坐标系）”中的 1-based 行号
       applied_start_line: usize,
       /// 本次替换引起的行数净增量 (new_newlines as isize - old_newlines as isize)
       delta: isize,
   }
   ```
   更稳妥的方式是直接维护每条已应用替换的 `(current_start_line, line_delta)`，或按顺序对原始 `orig_hint` 依次叠加偏移：
   - 给定原始 `orig_hint`（1-based）：
     - 依次遍历之前已应用的每条替换 `(applied_start_line, delta)`：若 `applied_start_line <= current_hint`，则 `current_hint = (current_hint as isize + delta).max(1) as usize`。
   - **双模式兼容（既兼容原始行号，也兼容已手工偏移后的行号）**：
     - 优先使用补偿后的 `adjusted_hint` 调用 `select_anchor`；
     - 若 `adjusted_hint` 与 `orig_hint` 不同且前者判定歧义，再以 `orig_hint` 兜底试一次（防止调用方在重试时已经按报错里的最新行号改过 `line_hint`）。
2. 在 `select_anchor` 中放宽“明显唯一”的判定（[src/tools/file_edit.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/tools/file_edit.rs#L566-L571)）：
   - 保留现有 `(best.0 == 0 && second > 0) || (best.0 <= 30 && second >= best.0 + 10)`；
   - 补充明显悬殊分支：当 `best.0 <= 120 && second >= best.0.saturating_mul(4).saturating_add(40)` 时，也允许唯一命中（避免 71 行 vs 3352 行这种极端悬殊情况仍被拦）。
3. 同步确保 Level-2（尾空白归一）、Level-3（统一缩进偏移）、Level-4（trimmed core）分支都统一使用补偿后的 `effective_hint`。

### 2.2 单文件多 edit 全量预检失败收集
- 当某条 `edit[i]` 匹配失败（`not_found` 或 `ambiguous`）时：
  - 记录 `(index, message)` 到 `failures: Vec<(usize, String)>`，跳过对 `output` 的写入，继续校验后续 `edit[i+1..]`；
  - 循环结束后若 `failures.len() == 1`，保持现有 `ToolError::IndexedEdit` 单条错误格式完全兼容；
  - 若 `failures.len() > 1`，汇总全部失败项（每项带 `edit <idx>: <reason>`），并明确注明 `no edits applied`，让调用方一次修完所有问题。
- 严格保持单文件原子性：只要 `failures` 非空，绝不修改磁盘文件。

---

## 3. Phase 2：`desktop-iced` 排队附件打包、撤回重新编辑与草稿隔离

### 3.1 状态模型升级（[desktop-iced/src/state.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/state.rs)）
1. 新增结构：
   ```rust
   #[derive(Clone, Debug, PartialEq, Eq)]
   pub struct QueuedPrompt {
       pub text: String,
       pub attachments: Vec<String>,
   }
   ```
2. 会话隔离队列：
   - 主聊天：`pub queued_prompts_by_task: HashMap<String, Vec<QueuedPrompt>>`（或保留 `active_queued_prompts()` / `active_queued_prompts_mut()` 辅助方法，key 为 `active_task_id.clone().unwrap_or_default()`），防止切换会话后把 A 会话的排队消息误发到 B 会话。
   - 伴随聊天 `CodeChatDockState`：新增 `pub queued_prompts: Vec<QueuedPrompt>`（并在切换 `code_chat.task_id` 时同步隔离或清理）。
3. 新增消息枚举（`Message`）：
   - `EditQueuedPrompt(usize)` — 主聊天撤回第 `i` 条排队到输入框重新编辑
   - `CodeChatEditQueuedPrompt(usize)` — 伴随聊天撤回编辑
   - `CodeChatRemoveQueuedPrompt(usize)` — 伴随聊天删除排队项
   - `CodeChatPopNextQueuedPrompt` — 伴随聊天轮次结束后自动出队发送

### 3.2 主聊天队列行为修复（[desktop-iced/src/main.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/main.rs)）
1. **`Message::QueuePrompt`**：
   - 允许纯文字、纯图片或图文混合入队：`if prompt.is_empty() && self.state.composer_attachments.is_empty() { return Task::none(); }`；
   - `let attachments = std::mem::take(&mut self.state.composer_attachments);` 立刻从输入框拿走并清空图片列表；
   - `self.state.set_draft("");` 清空输入框文字；
   - 推入当前会话的 `QueuedPrompt { text: prompt, attachments }`；
   - Toast 提示中若含附件可提示“已加入待发送队列（含 N 个附件），当前轮次完成后自动发送”。
2. **`Message::EditQueuedPrompt(idx)`**（撤回重新编辑）：
   - 从当前会话队列中 `remove(idx)` 取出 `item: QueuedPrompt`；
   - **文字回填（不丢失当前草稿）**：
     - 若当前 `self.state.draft.trim().is_empty()`，直接 `self.state.set_draft(item.text)`；
     - 否则合并为 `format!("{}\n{}", item.text, self.state.draft)`（仅在 `item.text` 非空时拼接），确保用户正在打的字不会丢失；
   - **附件回填（去重保留顺序）**：
     - 将 `item.attachments` 插回 `self.state.composer_attachments`（若已有同路径附件则不重复添加）；
   - 弹出轻提示“已撤回至输入框，修改后可重新排队或发送”。
3. **`Message::PopNextQueuedPrompt` 与 `Message::SendPrompt` 解耦**（保护用户当前输入框）：
   - 抽出内部方法 `fn send_main_prompt(&mut self, prompt: String, attachments: Vec<String>, from_queue: bool) -> Task<Message>`；
   - `Message::SendPrompt`：从 `draft` + `composer_attachments` 取走内容调用 `send_main_prompt(prompt, attached, false)`；
   - `Message::PopNextQueuedPrompt`：从当前会话队头 `remove(0)` 取出 `QueuedPrompt { text, attachments }`，**直接调用 `send_main_prompt(next.text, next.attachments, true)`，完全不触碰当前输入框里的 `draft` 和 `composer_attachments`**！
   - 若发送请求失败（`PromptSent` 返回 `Err`）：
     - `from_queue == true` 时重新插回队头（`insert(0, QueuedPrompt { text, attachments })`），不丢数据；
     - `from_queue == false` 时按原有逻辑恢复 `draft` 和 `composer_attachments`。
4. **重置/预设清理**：
   - `apply_preset` 清空 `queued_prompts_by_task`（并可在预设中新增一个含图片附件排队条的状态，方便 `headless_ui` 一键验证）。

### 3.3 伴随聊天 `CodeChatDock` 同步对齐
- 当 `code_chat.sending` 或 `code_chat` 任务正在运行时，点击「排队」执行真正的入队（清空 `code_chat.draft` + `code_chat.attachments` 并推入 `code_chat.queued_prompts`）；
- 空闲时点「排队」或任务状态转为终态（`completed` / `failed` / `cancelled`）时自动触发 `CodeChatPopNextQueuedPrompt`，同样抽出 `send_code_chat_prompt(raw, attachments, from_queue)` 避免覆盖当前草稿；
- 在 [desktop-iced/src/views/right_panel.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/views/right_panel.rs) 渲染伴随聊天的排队条（带附件角标 + 撤回编辑 + 删除按钮）。

### 3.4 排队条 UI 升级（[desktop-iced/src/views/chat.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/desktop-iced/src/views/chat.rs#L2228-L2254)）
每条排队项展示：
- 左侧：`leaf_dot(5.5, ochre)` + `排队 #{i+1}`
- 附件角标（当 `!q.attachments.is_empty()`）：小胶囊徽章显示 `N 张图片` / `N 个附件`（如 `[3张图片]`）
- 文本摘要：`truncate_single_line(&q.text, 54)`（纯附件时省略多余 `·`）
- **交互**：
  - 点击排队内容区或右侧显式 **「编辑」** 按钮（带轻悬停底色）→ 触发 `Message::EditQueuedPrompt(i)` 撤回重新编辑；
  - 最右侧 **「×」** 按钮 → 触发 `Message::RemoveQueuedPrompt(i)` 直接移除；
- 保证亮色（PureWhite / WarmPaper）与暗色（Dark）主题下按钮对比度清晰、单行不溢出。

---

## 4. Phase 3：测试与无头验收清单

### 4.1 后端单元测试（[src/tools/file_edit.rs](file:///home/goodtime/Documents/project/codex-workspace-mcp/src/tools/file_edit.rs)）
1. `sequential_edits_shift_line_hint_after_insertions`：前一条 edit 插入 +75 行，后面 2 条带原始 `line_hint` 的同名锚点 edit 一次性成功命中，零歧义。
2. `sequential_edits_shift_line_hint_after_deletions`：前一条 edit 删除 60 行，后续原始 `line_hint` 正确上移命中。
3. `sequential_edits_accepts_already_shifted_line_hint`：调用方手动传已偏移行号时仍兼容命中。
4. `single_file_collects_multiple_edit_failures_atomically`：同文件第 2、4 条 edit 同时失败时一次报出两条错误索引且原文件未修改。

### 4.2 桌面端单元测试（`desktop-iced`）
1. `queue_prompt_moves_text_and_attachments_and_clears_composer`：入队后 `draft` 与 `composer_attachments` 均清空，排队项完整持有文字与 3 张图片路径；纯图片入队也允许。
2. `edit_queued_prompt_restores_text_and_attachments_without_losing_draft`：撤回编辑后文字与附件回到输入框；若输入框已有新草稿则安全合并、附件去重。
3. `pop_next_queued_prompt_preserves_live_composer_draft_and_attachments`：自动出队发送排队消息时，用户正在输入框里编辑的草稿和新粘贴的图片保持原封不动。
4. `queued_prompts_are_scoped_per_session`：切会话后不会把旧会话排队项显示或误发到新会话。
5. `code_chat_queue_and_recall_match_main_chat`：伴随聊天排队清空附件与撤回编辑同步验证。

### 4.3 编译与无头 UI 视觉验收
```bash
cargo test --offline --bin codex-workspace-mcp file_edit::
cargo test --offline --bin codex-workspace-mcp batch_edits::
cargo test --offline --manifest-path desktop-iced/Cargo.toml
cargo build --offline --manifest-path desktop-iced/Cargo.toml
```
然后使用内置 **`headless_ui`** 工具（`headless_ui.open` / `headless_ui.act` / `headless_ui.screenshot` + `vision.analyze_images`，**严禁启动真实 GUI 窗口**）在亮/暗两种主题下验证：
1. 输入框带 3 张图片点击「排队」后，输入框图片与文字立即清空，上方排队条显示 `[3张图片]` 角标 + 「编辑」按钮 + `×` 按钮；
2. 点击排队条的「编辑」后，排队条消失，原文字与 3 张图片缩略图完整回到输入框；
3. 最后调用 `headless_ui.close({})` 收尾。
