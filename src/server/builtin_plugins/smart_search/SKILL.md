---
name: smart-search
description: Fast pure-CPU Chinese/English smart codebase search (`smart_search__locate`) with continual dynamic post-training (`smart_search__feedback` / `smart_search__learn`) that gets smarter as you fix bugs and add features.
---

# 智能搜索·持续学习蓝图 (`smart_search`)

使用 `require("smart_search")` 或直接调用 `smart_search__*` 工具，利用本地纯 CPU `0.32 KB` `3×6` 代码定位注意力头与持续动态后训练闭环，实现**边干活、边进化**的智能搜索。

## 核心工作流（干活即训练）

1. **找功能 / 查 Bug 入口（先查蓝图，少盲搜）**：
   - 收到任何中文或英文功能/Bug 定位任务时，先调用 `smart_search__locate({ query })`。
   - 它会自动按 `mtime` 增量刷新改动过的文件（毫秒级），返回精确 `file:Lstart-Lend`、入口/核心符号、调用链，以及之前干活沉淀下来的 `learned_lesson` 实战经验。
2. **定位确认 / 修完 Bug / 加完新功能后（闭环持续后训练！）**：
   - 一旦确认真正命中的文件与符号（或刚修完一个 Bug、新增了一个功能），**顺手调用一次 `smart_search__feedback({ query, hit_file, hit_symbol, lesson })`**。
   - 这会在 `~2 ms` 内完成三件事：
     1. 对 `0.32 KB` `3×6` 定位头做 **EWC 在线微调**（零灾难性遗忘）；
     2. 把业务术语/Bug 现象 → 目标文件/符号及经验教训持久化进 `code_learned_hints`；
     3. 增量重切刚修改过的文件，让新代码下一轮立刻可查。
3. **沉淀架构约定或避坑经验**：
   - 调用 `smart_search__learn({ topic, lesson, hit_file, hit_symbol })`，自动经过 `0.65 KB` `3×6` 矛盾免疫安检（防止新旧约定打架），并关联到代码索引。
4. **用 `.quickagent/blueprint/` 蓝图资料反训练大脑（核心闭环！）**：
   - 调用 `smart_search__train_from_blueprint({})`（`require("smart_search").train_from_blueprint({})`），把工作区已验证的蓝图模块类、锚点文件、方法正则与中文规则直接提炼为对比训练对，对 `0.32 KB` `3×6` 定位头做 EWC 反训练并自动扩充项目专属动态中英词桥（同时每次 `blueprint` 写入模块时也会在后台自动触发）。
5. **查看学习进度**：
   - 调用 `smart_search__status({})` 查看累计 EWC 在线微调次数、动态中英词桥边数、已学实战提示与索引规模。
