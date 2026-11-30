# QuickAgent 原生桌面端 (`desktop-iced`) 对齐 React UI 重绘方法论与剩余任务清单

> 创建日期：2026-11-30  
> 适用范围：`desktop-iced/`（基于 Rust + `iced 0.14`）  
> 唯一功能基准：`frontend/src/`（React 前端）；**完全忽略 `desktop-gpui/`，不参考其布局、组件或遗留概念**。

---

## 一、核心原则与视觉设计总纲

### 1. 纯纸扁平美学（Pure Paper Flat）
- **零边框 / 零投影 / 零渐变**：严禁使用描边线框、Drop Shadow 和渐变色块；一切层级仅通过纯平面色差（`bg_paper` / `bg_tint_solid` / `bg_tint_panel` / `bg_tint_hover` / `brand_soft` / `brand_mist`）与留白建立。
- **三态纸色主题**：
  - `PureWhite`（纯白纸 `#FFFFFF`）
  - `WarmCotton`（暖棉纸 `#FAF8F3`）
  - `FlatInk`（墨松夜 `#121716`）
  - **入口约定**：主界面仅保留 Dock 左下角「浅色 / 深色」一键切换；三态纸色卡片选择统一放在 **设置 → 通用**，不往主界面顶栏塞主题按钮。
- **品牌形态与水印**：
  - 采用源自 QuickAgent 四叶品牌标识的非矩形平切圆角（`leaf_stamp_radius` / `leaf_dual_radius` / `arch_radius` / `capsule_cut_radius`）。
  - 仅在主窗口对角出血位渲染发丝羽脉四叶矢量水印（`icons.rs::brand_watermark`），保持干净克制。
- **Mac 2× 超采样字体渲染（`font_engine.rs` / `text_cache.rs`）**：
  - 2× CPU 超采样 + CoreText 风格笔画增浓（`alpha_gamma`）+ CJK/Latin 分脚本混排。
  - **侧边栏字重规则**：左侧所有会话标题、工作区组标题及次行元数据统一走 `MacTextCache`（选中行 `Semibold 600`、未选中行 `Medium 500`、元数据 `Normal 400`），避免原生渲染过细发虚。
- **悬停隐显滚动条**：统一使用 `paper_scroll` / `paper_scroll_x`，静止隐身、悬停显露细圆胶囊条。

### 2. 严禁捏造功能与精简红线
- **以 React UI 为唯一功能真相**：禁止发明 React 中不存在的界面或粗糙占位面板。
- **彻底移除已废弃入口**：原「项目备注（ProjectNotes）」与「AI 记忆（Memory）」功能已被「架构蓝图（Blueprint）」完整替代，**严禁在侧边栏或弹窗中重新加入**。

### 3. 关键工程与跨平台铁律（已踩坑沉淀）
1. **Iced `Scrollable` 恒定树槽铁律（防滚动跳顶）**：
   - 严禁按滚动状态条件包裹/卸载 `stack!`（例如 `if scrolled_away { stack![scroll, btn] } else { scroll }`），否则组件树类型在 `Scrollable ↔ Stack` 之间切换会导致 Iced 销毁并重建 `scrollable::State`，`offset_y` 瞬间归零跳回顶部。
   - **正确写法**：始终保持 `stack![scroll_pane, jump_slot, observer_slot]` 恒定树结构，隐藏浮层时仅将对应槽位替换为 `container(space()).width(0).height(0)`。
2. **`iced_wgpu 0.14` SVG 烘焙色抗锯齿铁律**：
   - 所有图标与水印必须将 Hex 颜色直接烘焙进 SVG 字符串的 `fill`/`stroke`，严禁使用 `svg::Style::color`（否则破坏 premultiplied AA 导致边缘锯齿发灰）。
3. **跨平台硬性规范（Linux / Windows / macOS，详见 `AGENTS.md`）**：
   - `canonicalize` 路径比较/展示/传参前统一剥离 Windows `\\?\` 前缀；相对路径统一 POSIX `/`；
   - Windows 后台子进程一律设置 `CREATE_NO_WINDOW`（`0x08000000`）；
   - 窗口图标：内嵌解码 `desktop/icons/icon.png` 下采样为 128×128 RGBA `window::Icon`（Windows/macOS/X11/Wayland 通用），Linux Wayland 额外设置 `platform_specific.application_id = "com.grow.agent"` 并确保 `.desktop` 图标映射，替代默认黄色 W 图标。

---

## 二、今日执行方法论：单页面单任务 + 实机 GPU 截图闭环

今天推进重构与补漏的实战方式证明非常高效，后续剩余任务必须严格延续同一工作流：

### 标准六步闭环（每个任务必须完整走完）
1. **单页面 / 单模块拆解**：一次只攻克一个独立页面、弹窗或交互模块（如「日报页」「伴随式 AI 停靠栏」「历史编排工作台」「设置表单编辑」「月历网格 + 大图灯箱」），不做大而散的粗糙改造。
2. **先读 React 源码再写代码**：动手前必须先打开对应的 `frontend/src/**/*.tsx` 核对真实结构、文案、按钮排布、排序逻辑、空态提示与后端接口，确保 100% 功能对齐。
3. **纯纸风格实现 + 真实内核接线**：直接接入 `desktop-iced/src/kernel.rs` 的真实 `KernelClient` 接口，杜绝静态假 UI。
4. **编译零告警 + 全量单测**：执行 `cd desktop-iced && cargo test && cargo build`，必须达到 **0 warning** 且全部单元测试通过（新增跨平台路径/解析/图标等逻辑须同步补单测）。
5. **实机 GPU 截图逐像素审美观**：
   - 利用内置实机截图桩触发真实 WGPU 渲染：
     ```bash
     cd desktop-iced
     QUICKAGENT_SHOT_STATE=<状态标识> \
     QUICKAGENT_SHOT_OUT=/tmp/verify_<状态标识>.png \
     ./target/debug/quickagent-iced
     ```
   - 每次做完至少截 1–3 张覆盖关键态（空态 / 展开下拉 / 窄屏并行 / Diff / 弹窗）的实机 PNG，并用视觉能力**逐像素当专业 UI 审图**：
     - 字体浓度、字重层级是否一致（有没有发虚单薄）？
     - 标题/路径/按钮有没有异常折行、裁切或撞到右侧时间/按钮？
     - 卡片圆角、间距、居中对齐、留白比例是否舒展？
     - 下拉列表/网格高度是否贴合内容，没有大片死白？
6. **微瑕即改即复截**：审图只要发现任何微小瑕疵（例如今天实机截图揪出的：侧边栏单行长英文路径折行、窄屏 Git 顶栏「刷新」折行与提交列重叠、日报月历数字微偏左、项目下拉框高度留白过多），立刻修复并重新截屏确认，直到视觉达标再标记完成并推进下一项。

---

## 三、已完成进度总览（截至 2026-11-30）

### 基础重绘（Phase 1–8 主体架构）
- **4 栏全高纯纸骨架**：48px `CodexDock`（精确 6 顶 + 2 底图标）| 可拖拽/可折叠 `Sidebar`（代码/聊天切换、搜索、归档、项目分组、悬停 `···` 菜单、重命名弹窗）| 居中主舞台 | 可拖拽右侧面板。
- **Hero 空态与会话主界面**：44px 居中 BrandMark + 3 态动态欢迎语、52px `1fr auto 1fr` `CodexHeader`（上一轮/当前轮、对话/流程图切换、搜索、真实耗时、右侧面板开关）、底部停靠式 `PlanProgress` 任务计划面板、14 类四叶角章工具图标与格式化结果（仅箭头折叠、无输出不展开）、`ChangesCard`、`ApprovalCards`、`NoteProposal`、完整 `Composer`（本地文件选择、`PermissionPicker` + `RiskConfirmation`、`ContextRing`、模型与思考强度选择、排队/插话、`@`/`/` 补全）。
- **流程图与检查器**：直接基于 `transcript_blocks` 构建的垂直轮次流程图 `FlowView`（含节点检查抽屉）；纯纸 2 Tab 右侧检查器（`预览 | 变更`）。
- **核心工作台与弹窗骨架**：架构蓝图空态与画布/检查器、Git 持久化文件树/多色空心环提交图谱/彩色 Diff/分支与储藏、SSH 服务器与审计/AI 流/SFTP 只读浏览、Office Studio 6 卡片与最近文档、插件与技能管理页、设置弹窗 4 Tab 框架、创建项目弹窗（含跨平台目录选择器）、确认弹窗与 Toast。

### 专项补漏已完成（`G00`–`G12` 全部完成，`23/23` 单测通过，0 warning）

| 编号 | 状态 | 完成项 | 关键实现与验收要点 |
|---|---|---|---|
| **G00** | ✅ 已完成 | 滚动跳顶修复 + 窗口 Logo + 侧边栏字重增强 | 1) `views/chat.rs` 恒定 `stack!` 树结构根治滚离底部 72px 跳顶；2) `icons.rs` + `main.rs` 嵌入 128×128 四叶 `window::Icon` 并绑定 Linux Wayland `application_id = "com.grow.agent"` 替代黄色 W；3) `views/sidebar.rs` 全量接入 `MacTextCache`（未选中 `Medium 500`）解决左栏发虚单薄。 |
| **G01** | ✅ 已完成 | 会话页右侧「观察者」浮动触发胶囊 | 对照 `BlueprintObserverHost.tsx` 在会话右上角恒定第 3 槽位渲染纯纸状态胶囊（`关 / 开 / 巡检中… / 有建议`），切会话静默拉取状态。 |
| **G02** | ✅ 已完成 | 日报页面（Daily Report）完整纯纸重绘 | 对照 `daily-report/page.tsx`：统一 52px 顶栏（`← 插件` + 头像 + `日报填报 \| 写作规范` + `刷新 / 问 AI / 退出`）、居中登录卡、两栏表单 + 318px 月历/历史 rail、**前缀优先可搜索 `ProjectPicker`**、多行 `text_editor`、加班/请假/报销快捷条、月历已填/漏填居中格、`guide.md` 双栏实时预览。 |
| **G03** | ✅ 已完成 | 跨页伴随式 AI 助手停靠栏（`CodeChatDock`） | 对照 `CodeChatDock.tsx` 覆盖 Git / SSH / Office / 插件与日报 / 编排工作台：折叠右下角四叶触发章、可拖拽宽度右侧面板、代码/聊天双切、内嵌会话搜索与范围筛选器、实时 `StudioViewContext` 上下文胶囊、一键跳转主界面、独立发消息/停止/轮询；同步修复窄屏 Git 顶栏与提交列表裁切。 |
| **G04** | ✅ 已完成 | 历史编排与技能工作台（`SkillWorkbench`） | 对照 `App.tsx` + `SkillWorkbench.tsx` 为 Dock #2 补齐 `历史编排与技能 \| 架构蓝图与最短路径` 顶栏双切：左侧会话搜索/草稿徽章/日报入口、右侧真实编排代码按轮次切换、`原始流程 \| 当前草稿 \| 查看差异` 彩色 Diff、一键提炼蓝图、创建草稿并打开伴随 AI 改草稿。 |
| **G05** | ✅ 已完成 | 设置全量表单编辑 + 独立 `ShellSetupDialog` | `SettingsDraftState` + 脏状态「放弃修改 / 保存设置」底栏：Provider 增删改（名称/ID/协议/Base URL/掩码 API Key/模型列表）、专用模型与联网搜索交互选择器、`bash_path`/`pwsh_path` 编辑无损合入写回；独立 `ModalKind::ShellSetup` 环境检测/安装/手动路径弹窗。 |
| **G06** | ✅ 已完成 | 历史搜索「月历网格」+ 全局 `ImageLightbox` | `ChatHistoryModal`「日期」Tab 升级为真实后端驱动的双栏月历网格（按日消息条数 + 翻月 + 点击按日筛选）、「图片」Tab 升级为三列缩略图墙；实现全屏共享 `ImageLightbox`（缩放 / 上一张 / 下一张 / 跳转会话 / Esc 关闭）。 |
| **G07** | ✅ 已完成 | 右侧预览区多标签页 + 行号高亮与 `#L` 跳转 | `AppRuntime` 升级为 `open_preview_tabs: Vec<OpenPreviewTab>` + `active_preview_idx`；右侧预览顶栏横向可滚动标签（文件名截断不挤 `×` + `L15-22` 徽标）、源码等宽行号列与 `#L` 柔和翡翠高亮自动滚动定位、内联图片预览直连 `ImageLightbox`、`parse_local_file_link` 跨平台兼容 Windows `file:///C:/...` 与反斜杠并补齐单测（23/23 通过，0 warning）。 |
| **G08** | ✅ 已完成 | Composer 多行自适应编辑 + Hero 工作区切换 + 剪贴板粘贴 | `views/chat.rs::view_composer` 升级为多行自适应 `text_editor`（`44px..180px` 随行数平滑伸缩、`Enter` 发送 / `Shift+Enter` 换行、`set_draft` 保持多会话草稿同步）；Hero 态补齐纯纸工作区快速切换胶囊与下拉列表（含添加工作区入口）；拦截 `Ctrl/Cmd+V` 接入跨平台剪贴板图片/文件自动附加（Windows `CREATE_NO_WINDOW` 无黑框、macOS `osascript`、Linux `wl-paste`/`xclip`，纯文本回退正常粘贴）并实机截图验收通过。 |
| **G09** | ✅ 已完成 | `VisualEvidenceStrip` + 可折叠 `JsonTree` + Markdown GFM 表格 | 接入 `extract_visual_evidence` 与 `/visual-artifacts/{id}/image` 缓存，在工具行下方渲染纯纸视觉证据缩略条并直连 `ImageLightbox`；`tool_format.rs` 实现语法着色可折叠 `JsonTree`（key 墨深、string 翡翠、number 琥珀、bool/null 灰调 + 一键复制 JSON）；`markdown_view.rs` 升级为无边框斑马纹对齐 GFM 表格（中英文列宽自适应 + 超宽横向滚动），实机截图验收通过（23/23 通过，0 warning）。 |
| **G10** | ✅ 已完成 | 架构蓝图交互深化：画布点选拖拽 + 9 模式检查抽屉 + 蓝图专属助手 | `BlueprintCanvas` 升级支持鼠标点选命中、节点拖拽落盘保存布局、空白/中键平移、滚轮缩放与语义着色贝塞尔连线；右侧实现完整 9 模式 `InspectorDrawer`（实体/编辑/连线/影响面/红线/范围/提炼/路径/模块）全量接通内核 CRUD 与影响面 API；新增独立归档会话的 `BlueprintAgentDock`（快捷分析/校验、对话流、完成后自动刷新蓝图），`blueprint_inspector` 与 `blueprint_agent` 双实机截图验收通过。 |
| **G11** | ✅ 已完成 | SSH 工作台交互深化：人工终端 + `ServerModal` + SFTP 全操作 | 新增「终端」Tab（命令执行、ANSI 清洗、`↑/↓` 历史切换、清屏、Web PTY 快捷打开，右侧预留 `CodeChatDock` 避让间距）；以纯纸居中 `ServerModal` 替代侧栏固定表单（新建/编辑/认证方式/掩码密码私钥/环境级别）；SFTP 补齐上传本地文件、下载、新建目录与二次确认删除，实机双截图验收通过。 |
| **G12** | ✅ 已完成 | Office Studio 与外部 HTML 插件页跨平台收口 + 三主题终验 | 落地轻量原生优先策略（方案 A，零额外 WebView 二进制依赖）：Office Studio 补齐「系统应用打开」「内置 Web 编辑器（直连 Kernel `build_studio_url`）」「定位目录」与「打开本地文档」；技能插件页动态列出全部外部 HTML 插件页并支持一键浏览器直开；完成 `PureWhite` / `WarmCotton` / `FlatInk` 三主题全量实机 GPU 截图终验（23/23 通过，0 warning）。 |

---

## 四、剩余待办任务详细执行手册（`G07`–`G12`）

> 后续请严格按顺序 **一次只做一个任务**，每项完成后必须执行 `cargo test && cargo build`（0 warning）并新增对应 `QUICKAGENT_SHOT_STATE` 实机截图验收美感，确认无瑕后再更新本表状态。

---

### G07 · 右侧预览区多标签页（`FilePreviewPane`）+ 行号高亮与 `#L` 跳转
- **对应原计划**：T14 + T12 补全
- **必读 React 源码**：
  - `frontend/src/components/CodexRightPanel.tsx`
  - `frontend/src/components/FilePreviewPane.tsx`（或 `frontend/src/filePreview.ts`）
  - `frontend/src/components/ChatView.tsx`（本地文件 `#L` 链接点击回调 `onFilePreview`）
- **具体缺口与实现要求**：
  1. **多标签页状态**：将 `AppRuntime` 的单文件 `preview_doc` 升级为 `open_preview_tabs: Vec<OpenPreviewTab>` + `active_preview_idx: usize`（保留路径、内容、行号高亮范围 `highlight_lines: Option<(usize, usize)>`、是否图片标记）。
  2. **标签栏 UI**：在右侧「预览」面板顶部增加横向可滚动纯纸文件标签栏（文件名胶囊 + 关闭 `×` 按钮，选中态 `bg_paper` / `brand_deep`）。
  3. **源码行号与 `#L` 目标行高亮**：代码预览每行左侧渲染等宽行号列；命中 `#L12` 或 `#L12-L30` 的行使用 `brand_soft` 底色高亮，并自动滚动定位到目标行附近。
  4. **内联图片预览**：当打开 `.png/.jpg/.jpeg/.webp/.gif` 等图片文件时（使用 `kernel::is_image_path`），直接内联显示图片，并提供「放大查看」按钮接入 `G06` 全局 `ImageLightbox`。
  5. **Markdown 本地文件 `#L` 链接跳转**：升级 `main.rs::Message::OpenLink`，识别 `file://`、工作区相对路径以及带 `#L10` / `#L10-L25` 的本地代码链接（兼容 Windows `file:///C:/...` 与反斜杠，遵守 `AGENTS.md` 跨平台规范），点击后自动展开右侧面板、切到「预览」Tab、打开标签并高亮目标行。
- **建议实机截图用例**：
  - `QUICKAGENT_SHOT_STATE=right_preview_tabs`：打开 3 个文件标签（含 1 个带 `#L15-L22` 高亮的代码文件），验证标签不挤爆、行号列对齐、高亮柔和清晰。
- **验收要点**：标签关闭/切换流畅；长文件名截断不挤压 `×`；行号与正文垂直对齐无错位；补齐跨平台 `#L` 解析单测。

---

### G08 · 输入框（Composer）多行自适应编辑 + Hero 工作区切换 + 剪贴板粘贴
- **对应原计划**：T06 升级
- **必读 React 源码**：
  - `frontend/src/components/Composer.tsx`（或 `AgentPage.tsx` composer slot）
  - `frontend/src/clipboardPaste.ts`
- **具体缺口与实现要求**：
  1. **多行自适应 `text_editor`**：将 `views/chat.rs::view_composer` 中的单行 `text_input` 升级为多行 `text_editor`（维护 `draft_editor: text_editor::Content`，随行数在 `44px..180px` 平滑增高，超出后内部滚屏）；处理按键规则：`Enter` 发送、`Shift+Enter` 插入换行（注意兼容中文输入法组合态，不误发）。
  2. **Hero 态工作区选择器**：在 Hero 空态（及新建未发首轮会话）的输入框工具栏中补齐工作区快速切换胶囊（列出已注册 `projects` +「添加工作区…」），点击直接切换 `selected_workspace`。
  3. **跨平台剪贴板粘贴图片 / 文件**：拦截 `Ctrl+V` / `Cmd+V`，当剪贴板包含图片或文件 URI 列表时自动落盘临时附件/解析路径并追加到 `composer_attachments`（Linux/macOS/Windows 均使用原生或无黑框跨平台实现，纯文本则保持正常粘贴）。
- **建议实机截图用例**：
  - `QUICKAGENT_SHOT_STATE=composer_multiline`：展示 4 行草稿 + 附件胶囊 + Hero 工作区选择器下拉打开态。
- **验收要点**：多行输入与工具栏呼吸感均衡；`Shift+Enter` 换行和 `Enter` 发送可靠；切换会话时 `session_drafts` 与 `draft_editor` 同步不丢草稿。

---

### G09 · 工具行视觉证据缩略条（`VisualEvidenceStrip`）+ 可折叠 `JsonTree` + Markdown GFM 表格
- **对应原计划**：T10 + T12 补全
- **必读 React 源码**：
  - `frontend/src/components/VisualEvidenceStrip.tsx`（及 `frontend/src/visual.ts`）
  - `frontend/src/components/ToolCallRow.tsx` / `JsonTree`
  - `frontend/src/dsh/ui-primitives/markdown/`（GFM 表格样式）
- **具体缺口与实现要求**：
  1. **`VisualEvidenceStrip`**：利用 `kernel.rs` 已有的 `extract_visual_evidence`，在工具行或助手轮次下方渲染横向纯纸缩略图条（带文件名与工具角标），点击任意缩略图直接打开 `G06` 全局 `ImageLightbox`。
  2. **可折叠 `JsonTree`**：当工具输出为结构化 JSON 对象/数组时（`tool_format.rs` 检测 JSON），提供可逐层展开/折叠的键值树视图（key 墨深、string 翡翠绿、number 琥珀、null/bool 灰调，支持一键复制完整 JSON）。
  3. **Markdown GFM 表格渲染**：`markdown_view.rs` 的 `parse_markdown_blocks` 已解析 `MdBlock::Table { headers, rows }`，在 `render_markdown` 中将其渲染为纯纸无边框斑马纹对齐表格（表头 `bg_tint_solid` 加粗、偶数行 `bg_paper`、奇数行 `bg_tint_panel` 极轻区分、超宽可横向滚动 `paper_scroll_x`）。
- **建议实机截图用例**：
  - `QUICKAGENT_SHOT_STATE=tool_json_and_table`：同屏展示 1 个展开的 JSON Tree 工具行 + 1 张含中英文混排的 Markdown 表格 + 1 条视觉证据缩略条。
- **验收要点**：表格列宽均衡不挤扁；JSON 缩进层级清晰；缩略条点击无报错直入灯箱。

---

### G10 · 架构蓝图（Blueprint）交互深化：9 模式检查抽屉 + 画布点选拖拽 + 蓝图专属助手
- **对应原计划**：T26–T29 深化
- **必读 React 源码**：
  - `frontend/src/builtin_plugins/blueprint/page.tsx`
  - `frontend/src/builtin_plugins/blueprint/InspectorDrawer.tsx`
  - `frontend/src/builtin_plugins/blueprint/BlueprintAgentDock.tsx`
- **具体缺口与实现要求**：
  1. **画布真实交互**：升级 `views/workbenches.rs::BlueprintCanvas`，支持画布节点鼠标点击命中选中、节点拖拽移动位置、滚轮缩放与中键/空白处平移。
  2. **9 模式右侧 `InspectorDrawer`**：按 React 补全实体编辑、关系边编辑、图谱不变量（Invariants）、影响面分析（`get_blueprint_impact`）、Scope 过滤、从历史会话提炼（Distill）与 Playbook 编辑器表单，并接入对应后端增删改接口。
  3. **蓝图专属右侧 `BlueprintAgentDock`**：在 `WorkbenchMode::Blueprint` 右侧挂载专属蓝图 AI 助手停靠栏（支持发送蓝图分析/提炼指令，任务完成后自动刷新蓝图图谱）。
- **建议实机截图用例**：
  - `QUICKAGENT_SHOT_STATE=blueprint_inspector`：有节点的蓝图画布 + 右侧展开实体/影响面检查抽屉；
  - `QUICKAGENT_SHOT_STATE=blueprint_agent`：蓝图画布 + 右侧展开 `BlueprintAgentDock`。
- **验收要点**：节点文字清晰不重叠；检查抽屉与画布缩放比例协调；空态 Hero 在 0 节点时仍保持清爽。

---

### G11 · SSH 工作台交互深化：交互式人工终端 + 服务器编辑弹窗 + SFTP 增删传下载
- **对应原计划**：T33–T35 深化
- **必读 React 源码**：
  - `frontend/src/builtin_plugins/ssh/page.tsx`
  - `frontend/src/builtin_plugins/ssh/TerminalPane.tsx`
  - `frontend/src/builtin_plugins/ssh/ServerModal.tsx`
- **具体缺口与实现要求**：
  1. **交互式人工终端（`TerminalPane`）**：在 SSH 工作台增加「终端」Tab（或主视图分栏），支持命令输入、历史命令上下切换、等宽 ANSI/文本输出滚动区与清屏。
  2. **服务器编辑弹窗（`ServerModal`）**：支持新建与编辑已有服务器配置（名称、主机、端口、用户名、密码/私钥路径、备注）及删除确认，替代原先固定占位表单。
  3. **SFTP 完整文件操作**：在现有只读浏览与预览基础上，补齐上传本地文件（跨平台原生文件选择器）、下载到本地、新建远端目录、删除远端文件（走 `ConfirmDialog` 二次确认）。
- **建议实机截图用例**：
  - `QUICKAGENT_SHOT_STATE=ssh_terminal`：SSH 交互式终端与输出流；
  - `QUICKAGENT_SHOT_STATE=ssh_server_modal`：纯纸服务器编辑弹窗。
- **验收要点**：密码与私钥输入掩码保护；远端危险删除走二次确认；跨平台路径拼接不混用反斜杠。

---

### G12 · Office Studio 与外部 HTML 插件页跨平台打开 / 内嵌方案收口
- **对应原计划**：T36–T37 评估确认
- **必读 React 源码**：
  - `frontend/src/components/OfficeStudioView.tsx`
  - `frontend/src/components/PluginPageHost.tsx`
- **具体任务内容**：
  1. 核对 Office Studio（DOCX / XLSX / PDF / PPTX / Markdown / Database）及第三方外部 HTML 插件页在原生 `iced` 下的跨平台体验。
  2. 明确并实现统一策略：
     - 方案 A（轻量原生优先）：在 Office Studio 提供「系统默认应用打开」「在浏览器中打开内置 Web 编辑器（直连本地 Kernel URL）」与「定位到文件夹」三端一致能力，确保零额外 WebView 二进制依赖；
     - 方案 B（按需内嵌 WebView）：若用户明确需要窗口内嵌编辑，再评估基于 `wry` 的独立子窗口/原生 WebView 适配（Linux WebKitGTK / Windows WebView2 / macOS WKWebView）。
  3. 补充跨平台单测与收口截图验证，确认全部 Dock 页面在浅色/暖纸/深色三主题下无瑕疵。

---

## 五、续做快速启动命令（新会话交接指南）

```bash
# 1. 检查磁盘空间（遵循 AGENTS.md，需 >= 20 GB）
df -h .

# 2. 运行全部单元测试并确保 0 warning 编译
cd desktop-iced && cargo test && cargo build

# 3. 实机 GPU 截屏验收示例
QUICKAGENT_SHOT_STATE=scroll_away \
QUICKAGENT_SHOT_OUT=/tmp/shot.png \
./target/debug/quickagent-iced

# 4. 启动实机交互窗口
./target/debug/quickagent-iced
```
