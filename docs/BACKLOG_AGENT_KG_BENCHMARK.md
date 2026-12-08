# Agent 知识图谱实战验收待办清单（交由 QuickAgent 执行）

> 本清单记录后续专门交给 QuickAgent 执行的真实业务任务，用于实地检验「通用知识图谱（Blueprint KG）+ 轮次归档」在真实代码库改需求与排障中的定位速度、上下文精度与缓存表现。

---

## 任务 1：桌面端计费显示与缓存统计展示（首选实战验题）
- **背景**：后端 [model-presets.json](../config/model-presets.json)、[model_settings.rs](../src/model/model_settings.rs) 与 [ai_proxy.rs](../src/server/ai_proxy.rs) 已补齐主流模型（含 Gemini）的内置单价与长上下文阶梯定价。
- **目标**：
  1. 核对单轮与整会话的 token 用量、缓存读写 token、以及估算费用（含人民币/美元币种）在后端事件与接口中的输出字段；
  2. 在 `desktop-iced`（仅改桌面端，不改 `frontend/`）聊天状态栏 / 轮次信息区清晰展示：
     - 本轮 / 本会话估算费用（支持按配置币种显示）；
     - 缓存命中率（`cache_hit_pct`）及缓存带来的费用节省提示；
  3. 补充对应单测并走 `headless_ui` 核验窄屏/宽屏不溢出、不截断，所有 `desktop-iced/src/*.rs` 严格 `< 2000` 行。

---

## 任务 2：排查并修复 Linux 环境下搜索工具频发报错
- **背景**：在 Linux 系统实际使用时，Agent 的搜索工具经常报错，影响冷启动定位体验。
- **目标**：
  1. 审计 `io.search` / [workspace.rs](../src/tools/workspace.rs) 及相关检索路径在 Linux 下的边界问题（包括权限受限目录、断裂符号链接、`ignore` 遍历报错处理、大文件/非 UTF-8 编码、正则语法与路径归一化等）；
  2. 将可跳过目录/无权限文件改为优雅跳过并回报受限提示，而不是整次搜索直接报错中断；
  3. 补充覆盖 Linux/Windows 路径边界与符号链接/非 UTF-8 的单元测试。

---

## 任务 3（顺手小修）：无历史聊天会话时的「个人知识图谱」默认入口
- **现状**：[update_blueprint.rs](../desktop-iced/src/app/update_blueprint.rs#L254) 目前通过已有聊天任务的 `task.workspace` 推断个人知识空间，若全新环境尚无聊天任务则回退到项目工作区。
- **目标**：在蓝图工作台初始化接口中由后端直接提供规范化的 `personal_workspace`（即 `chat_assets_dir`），保证零聊天记录时也能直接查看/切换个人通用知识图谱。
