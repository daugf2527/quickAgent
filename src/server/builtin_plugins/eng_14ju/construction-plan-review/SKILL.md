---
name: construction-plan-review
description: 编制施工方案、审阅前三章、处理批注、拟局部修改和交付 Word。
---

# 方案编审

按用户意图区分只读查错、拟改、起草和确认后续编。已有稿先定位原段、锁定项与未结意见，列出依据和缺口。对话批量拟改时仅按收到的意见编号返回 reviewSuggestions 数组，每项给 id、replacement，保留未解决问题，禁止调用写入工具。单条拟改给原句、建议、理由及受影响段落。
新稿先核对图纸版次、工点和工况、现场条件、适用规范、计算书与公司模板。已确认数据注明出处，历史范本只借用章节与写法，缺项显式留待核实。按项目要求起草工程概况、依据、部署、工艺、质量与安全控制、验收、监测和应急等适用章节，关联附图和计算书。只读时只在对话中交稿。

检索纪律：调用 `检索知识库` 前先调用一次 `action="libraries"` 获取授权库清单与 `controlled_libraries`，禁止不传 `selected_libraries` 盲搜；审查施工方案查规范原文时**必须把 `controlled_libraries` 全部传入 `selected_libraries`**（通常含 `现行规范库`、`红线安全库`、`富民水电与机电规范原件`、`富民公路规范原件`，防止漏查分库原件或误报“缺料”），若返回 `available_in_other_libraries` 须按提示补查对应库；涉及专项工法时按需加查 `企业工法库`。涉及规范结论的引用优先原样复制工具返回的 `【证据:8位短号】`（严禁手抄猜测 32 位 `chunk-...`），同一条引用只输出一次。

适用十四局十章模板且获准写入时，沿用 生成十章方案 的 project_scope 和 phase1、review、apply_confirm、approve、phase2、deliver 流程。先交前三章和待确认项。正文变动与计算参数变动分开核验，改参后复查人工改字。用户明确同意当前版本后才续编。独立审稿用 方案合规审稿，导出新副本，核对目录、表格、引用和附件，不代签。

**上传 Word 审查与直接交付修订版（按 1→5 顺序执行，默认动作）**：只要用户在对话中上传了 `.docx` 施工方案并要求审查、查错并改稿或给出修改建议（除非用户明确说“只读/不要生成文件”）：
1. **先调 `十四局工程.读取Word文档` 一键看全貌（严禁自写 `/tmp` 脚本、禁试 `word.*` 工具、禁十几页盲翻）**：先调 `十四局工程.读取Word文档({input_docx: "<路径>", mode: "overview", check_standards: true})`（传 `as_of_date` 时必锁报审日），1 次拿齐章节目录 `outline`、核心章节定位 `key_sections`、表格索引 `table_index`、修订/图片统计与完整 `standard_ledger`（含直引 `abolished_alerts`、`related_abolished_alerts`、`prefix_mismatch_alerts`、`regulation_alerts`、`duplicate_regulation_alerts`、`redline_override_notices`、`upcoming_notices`、`unmatched_codes`）；再按 `key_sections` 或 `search` 精准调 `mode: "detail"` 精读重点章节与表格；
   - **专家必查清单**：执行审稿时必须同时对照同目录 `chief-engineer-checklist.md`（基于 `建办质〔2024〕63号` 17条否决线 + 地下洞室/岩壁梁/支撑架“老总工手感”7 问 + 置顶「不过会必改 5 条」输出模板），严禁遗漏任何 `abolished_alerts`、`prefix_mismatch_alerts`、`regulation_alerts`、`duplicate_regulation_alerts` 与 `SIGNED_CLAUSE_REPEAL`（严禁把段号 `P1812` 写成 `1812 处`；`related_abolished_alerts` 仅作背景参考勿当直引报错）。
2. **重点核验原文与红线（全量标准 100% 上最终核查表，漏查数 = 0）**：先调 `action:"libraries"`，`standard_ledger` 已完成全量版本初筛；**仅对正文引用了具体条号/限值的规范、`abolished_alerts`/`upcoming_notices`/`redline_override_notices`、真正的 `unmatched_codes`（最多查 1 次即标「待核」）及核心危大红线规范**用精确标准号同步查 `libraries` 返回的全部 `controlled_libraries`（通常为 `["现行规范库", "红线安全库", "富民水电与机电规范原件", "富民公路规范原件"]`，涉及工法加 `"企业工法库"`），仅在编制依据表挂名且台账已确认 `active` 无冲突的配套通用标准免重复拉全文；**禁止用 `read_file` 读 `.docx` 二进制，禁止给 `catalog` 传 `terms` 参数**；
3. **调用 `十四局工程.修订Word文档` 生成唯一修订版（禁 `rm`、禁覆盖原稿、禁出 `_v2` 副本）**：把全部修订攒齐写入唯一一份 `<原文件名>_修订审稿版.docx`（**绝不覆盖原稿、严禁 `rm`，不要另存 `_v2`/`_v3`**；若 `skipped_count > 0` 或复核发现新问题，合并后仍以原稿为 `input_docx` 重写同一份 `_修订审稿版.docx`）：确定性替换传 `old`+`new`（**全篇换旧标准号与旧书名必设 `replace_all: true`**，`old` 须带完整词组上下文，**严禁传单字/纯数字如 `"4"`**），争议/同稿参数矛盾/缺项/即将换版（未到实施日禁写入现行正文）/`unmatched_codes`（禁妄断现行有效）/条文说明/**设计或验收等级冲突（如防腐除锈等级 `Sa2.5 → St3`、混凝土/钢材/焊缝等级——严禁擅自改字降级，只挂批注请总工/设计定夺）**一律只传 `old`+`comment`，批注与回复优先传工具返回的 `【证据:8位短号】`（系统自动校验并展开为完整 32 位 `chunk-...`，严禁手抄猜测），同类重复问题合并挂 1 条批注且全程使用平实全中文说明具体问题与依据（禁止写 `"订正衍字“X”"` 这类无上下文碎批注，禁止夹杂未翻译或截断的英文单词）；
4. **回查 `skipped`**：核对工具返回的 `applied_count`/`skipped_count`/`skipped`，有跳过项则在回复中单列或换唯一短锚点补挂批注；
5. **结论先行汇报**：给出总体结论（“修改条数”以修订项数为准，勿与 `<w:del>` 节点数混淆；不吐出 `used_libraries`、`standard_check` 等内部字段） → **原稿全量标准核查表** → 重点修改与待决策项 → `output_docx` 路径与统计，供用户在 Word / WPS / ONLYOFFICE 逐条点 ✅ 接受 / ❌ 拒绝。
