---
name: construction-plan-review
description: 编制施工方案、审阅前三章、处理批注、拟局部修改和交付 Word。
---

# 方案编审

按用户意图区分只读查错、拟改、起草和确认后续编。已有稿先定位原段、锁定项与未结意见，列出依据和缺口。对话批量拟改时仅按收到的意见编号返回 reviewSuggestions 数组，每项给 id、replacement，保留未解决问题，禁止调用写入工具。单条拟改给原句、建议、理由及受影响段落。

检索纪律：调用 `检索知识库` 前先调用一次 `action="libraries"` 获取授权库清单与 `controlled_libraries`，禁止不传 `selected_libraries` 盲搜；审查/编制施工方案查规范原文时**必须把 `action="libraries"` 动态返回的 `controlled_libraries` 全量传入 `selected_libraries`**（防止漏查分库原件或误报“缺料”），若返回 `available_in_other_libraries` 须按提示补查对应库；涉及专项工法时按需加查 `企业工法库`。涉及规范结论的引用优先原样复制工具返回的 `【证据:8位短号】`（严禁手抄猜测 32 位 `chunk-...`），同一条引用只输出一次。

## 一、水电十四局专项施工方案总工因果链（`4 → 3 → 1`）三波多 Agent 纯原理编制工作流

> **核心原则**：彻底废除预制套话模板与章节拼装脚本，以 **`F1` 水电岩土爆破第一性原理 + `F4` 证据链与班组实操/ITP/JSA 方法论 + `cn-org-design` 反套话与全书一盘账联动纪律 + 十四局工装物理工法原理 + 23 套十四局参数化 CAD 附图** 为底座，严格遵循总工真实思维顺序：**先定《第四章 工艺工法》→ 再定《第三章 人机料进度》（并行《第五～八章》）→ 最后用第三章锁定参数算风水电并回头写《第一章》《第二章》《第九章及四大附件》**。  
> **引擎路径**：`/home/user10/v2-deploy/quickagent-web/resources/src/server/builtin_plugins/eng_14ju/plan_authoring_14ju`（**严禁在 QuickJS JS 代码中写 `process.env.PLAN_PKG_ROOT`！** 执行 Python 一律用 `/home/user10/v2-deploy/.venv-ooxml/bin/python`，仅该解释器缺失时回退 `python3`）。

### 起手必读（仅读 3 份薄卡，严禁主控席翻阅 `scripts/*.py` 或 `rules/*.json` 源码！）
1. `.../plan_authoring_14ju/references/14ju-10chapter-authoring-guide.md`（总工 `4→3→1` 因果铁律、十四局官方十章制逐节逐段「目的/取数/公文表达」、溯源批注规范与推荐表头结构）；
2. `.../plan_authoring_14ju/references/tool-and-schema-playbook.md`（5 个纯工具、23 套 CAD 母版与 3 波 `agents.spawn` 写稿模板，严禁从兄弟目录拷旧 `ingest/`）；
3. `.../plan_authoring_14ju/references/hydro-geotech-craft-principles.md`（Wave 1 写第 4 章必读：地下精爆/承重梁清水砼/盘扣架/高边坡护面墙/竖井导井/多工况试吊物理工法原理）。

### 三波因果多 Agent 编制流水线（全自动交稿任务直接跑完全流程；`agents.spawn` 必须传原生 `role_id` + `post_check: "standards_ledger"`）
1. **Stage 0 · 主控建档锁标（绝不抢先算风水电、不提前瞎画图！严禁从 `<RUN_DIR>` 以外的历史/兄弟目录拷贝旧 `ingest/`、`upstream_facts.json` 或 `frozen_standards.json`！）**：
   - 必须对 `<MATERIALS_DIR>` 全新运行 `/home/user10/v2-deploy/.venv-ooxml/bin/python`（回退 `python3`）`ingest_upstream.py`（自动桥接 PyMuPDF + `docx_inspect.py` + `openpyxl` + 识别双层扫描 PDF 走内网 `glm-ocr` 0.9B 持久化缓存，产出顶部置顶 4 类施工必读附件清单的 `materials_nav_index.md`、轻量化 `<350 KB` 的 `materials_toc_slim.json`、`materials_catalog.json`、带 `page_titles` 的真实原图清单 `figure_assets.json` 与 `read_manifest.json`）+ `search_ingested.py --title "<方案正式全称>"`（动态提取 CAD 子图框与主次定界 `scope_rule`、调 `rag-go` 提取技术书标准号、生成 `focused_context.md` 与 `ch5_8_tech_specs_digest.md`）；残留 `vlm_fallback_files` 调 `识别扫描蓝图`。
   - 按三步定式调 `十四局工程.检索知识库`（按本工程所属行业动态锁入 `rag-go` 核实现行有效的法规、安全管理导则与工程标准，严格遵守行业归口；即将实施未生效标准仅记入 `upcoming_reference` 供 `2.1` 衔接说明，禁入主表），冻结 `<RUN_DIR>/frozen_standards.json`（`evidence_tag` 单独保存，绝不进正文表格）与严格区分主角本体和借路通道接口的纯客观事实 `<RUN_DIR>/upstream_facts.json`。
2. **Wave 1 · 第四章 V13 双通道全自动（默认主开关，`role_id: "plan_drafter_process"`, `timeout_secs: 900`, `post_check: "standards_ledger"`）**：
   - 先用系统 `python3`（含 `pyyaml`，脚本内自动切 `.venv-ooxml/bin/python` 跑 `openpyxl`/`python-docx`）调用 `.../plan_authoring_14ju/scripts/build_ch4_spec.py --title "<方案正式全称>" --as-of-date "<YYYY-MM-DD>" --ingest-dir "<RUN_DIR>/ingest" --materials-dir "<MATERIALS_DIR>" --run-dir "<RUN_DIR>/ch4_v13"`：自动扫齐全部 Excel 原件调 `render_source_tables.py` 原样切块，并由单次规划调用按本工程专业动态生成 `ch4_v13_spec.json`（零项目硬编码、零手工写 spec、自动过滤未命中目标的异部位源表与幻觉 ID）。
   - 再调用 `.../plan_authoring_14ju/scripts/run_ch4_v13_proto.py --spec "<RUN_DIR>/ch4_v13/ch4_v13_spec.json" --concurrency 3 --assemble --export-docx --title "<方案正式全称>"`：分节单次 JSON 输出 `body_markdown`（干净工程短中句 25～45 字、零内联免责与 AI 黑话）+ `issues`（待核实/源表异常/废止换版全留痕），自动过 `G1～G9` 硬门禁 + `G10 prose_lint` + 单句数字/标准号守恒拆改，输出 `chapters/04-process.md`（正式版）、`chapters_review/04-process.md`（含 Word 气泡标记与节末待核清单表）及双版 `.docx`。
   - 若用户仅需先看第四章，直接核验 `v13_summary.json`、`ch4_v13_gate_report.json` 与 `ch4_v13_lint_report.json` 并交付双版 `.docx`；若续编全书十章，同步 `chapters/04-process.md`、按需调 `render_14ju_figures.py` 补附图并落盘 `ch4_craft_decision.json` 后进入 Wave 2。
3. **Wave 2 · 承接第 4 章三席并行精写（`max_concurrency: 3`, `timeout_secs: 900`, `post_check: "standards_ledger"`；子专席可按需精读 `ingest/extracted/` 原件与调用 `检索知识库`）**：
   - **`plan_drafter_resources`**：由 `04-process.md` 与 `ch4_craft_decision.json` 推演 `03-construction-plan.md`（`3.1` 全周期进度表+小时级循环作业表、`3.2` 零孤儿设备、`3.3` 材料表、`3.4` 人员组织与入场要求并指向第 6 章详表，若列人数须与第 6 章一致，地下单洞面同时作业 `≤9 人`）并导出 `ch3_resource_plan.json`（含水泵装机/工作/备用台数、单台流量、单级扬程与串联级数）；
   - **`plan_author_compliance`**：读 `<RUN_DIR>/ingest/ch5_8_tech_specs_digest.md` 与 `frozen_standards.json`（可按需精读原件与查库），按十四局标准目录（`5.1.1～5.1.6` 依据项目实提组织机构与岗位逐岗写全、`5.2` 7节、`5.3`、`5.4`、`5.5` 8节、`5.6`）无字数上限详实编写 `05-guarantee.md`（标题 `# 第五章 施工安全保证措施`，区分照明安全电压 `36V/24V` 与动力 `380V`，完整覆盖用电30mA/禁碘钨灯/消防A级动火10m/劳动保护/作业票/人机料法环/旁站及环水保8大分项，落实行业合规底线）；
   - **`plan_author_itp_emergency`**：并行写 `06-management.md`（6.1/6.2人数闭合去重、按项目实际机构设置）、`07-acceptance.md`（按分项工程设量化检验表，总包组织危大验收）、`08-emergency.md`（8.1～8.8，8.3 含实名+电话，8.7 禁填政府局办）。
4. **Wave 3 · 跑计算器 → 两席并行回头写《第 1/2 章》||《第 9/10 章》**：
   - 主控席按 `tool-and-schema-playbook.md` 紧凑 schema 组装 `calcs_input.json` 并跑 `verify_plan_calcs.py`（**严禁翻读 `verify_plan_calcs.py` 源码**；核现行国家标准型钢库、线荷载 `1 kN/m ≡ 1 N/mm` 量纲恒等式、排水泵 `装机 = 工作 + 备用` 恒等式与多工况 `K ≥ 1.25`，能力不足则先增配并回写第 3 章！）。
   - 并行调 `agents.spawn`（`max_concurrency: 2`, `timeout_secs: 900`, `post_check: "standards_ledger"`）：
     - **`plan_drafter_org`**：写 `01-overview.md`（严格 `1.1～1.8`：地质→水文→气象、`1.5` 风水电排水源自第 3 章与计算回执且含洞内三管两线/照明/应急逃生、无爆破禁设炸药库、按坡向判定自流/抽排且废水 100% 回用零外排、**`1.8 风险辨识与分级` 含 LEC 分级管控表且 `D < 160`**）与 `02-basis.md`（`2.1～2.4` 四节正式公文，`2.2` 四类依据，收录全册实引现行标准）；
     - **`plan_drafter_mandatory`**：写 **`09-mandatory.md`**（`# 第九章 强制性条文识别及执行` `9.1～9.3`：表9.2-1 零 `【证据:hex】`、表9.3-2 报审阶段禁预填“合格”，可按需调 `检索知识库` 核实黑体字强条原文）与 **`10-drawings-calcs.md`**（`# 第十章 计算书及相关施工图纸` `10.1～10.3`：附件合卷清单 + 纯中文风水电通风排水计算书 + 临时结构与吊装计算书）。
5. **Stage 4 · 红线总审与带图双版 `.docx` 交付**：
   - 跑 `run_redline_audit.py --chapters-dir "<RUN_DIR>/chapters" --industry "<industry>" --as-of-date "<YYYY-MM-DD>" --strict --out "<RUN_DIR>/redline_audit.json"`（**严禁主控席 `io.read` / `grep` / `slice` 翻读 `run_redline_audit.py` / `verify_standards_and_clauses.py` / `rules/*.json` 源码！** 直接读 `redline_audit.json` 的 `findings` 数组逐条修复至 `hard_fail_count == 0` 且 `placeholders_count == 0`）；
   - 跑 `export_annotated_docx.py` 输出带十四局 CAD 图框附图、零机器痕迹的十章制 `溯源批注审稿版.docx`、`正式报审版.docx` 与 `draft.md`（严禁覆盖原资料）。
   - 若用户明确要求旧版 2.1.31 流程（`生成十章方案`），仍按 `project_scope` + `phase1/review/apply_confirm/approve/phase2/deliver` 执行。

---

## 二、上传 Word 审查与直接交付修订版（按 1→5 顺序执行，默认动作）

只要用户在对话中上传了 `.docx` 施工方案并要求审查、查错并改稿或给出修改建议（除非用户明确说“只读/不要生成文件”）：
1. **先调 `十四局工程.读取Word文档` 一键看全貌（严禁自写 `/tmp` 脚本、禁试 `word.*` 工具、禁十几页盲翻）**：先调 `十四局工程.读取Word文档({input_docx: "<路径>", mode: "overview", check_standards: true})`（传 `as_of_date` 时必锁报审日），1 次拿齐章节目录 `outline`、核心章节定位 `key_sections`、表格索引 `table_index`、修订/图片统计与完整 `standard_ledger`（含直引 `abolished_alerts`、`related_abolished_alerts`、`prefix_mismatch_alerts`、`regulation_alerts`、`duplicate_regulation_alerts`、`redline_override_notices`、`upcoming_notices`、`unmatched_codes`）；再按 `key_sections` 或 `search` 精准调 `mode: "detail"` 精读重点章节与表格；
   - **专家必查清单**：执行审稿时必须同时对照同目录 `chief-engineer-checklist.md`（基于 `建办质〔2024〕63号` 17条否决线 + 地下洞室/岩壁梁/支撑架“老总工手感”7 问 + 置顶「不过会必改 5 条」输出模板），严禁遗漏任何 `abolished_alerts`、`prefix_mismatch_alerts`、`regulation_alerts`、`duplicate_regulation_alerts` 与 `SIGNED_CLAUSE_REPEAL`（严禁把段号 `P1812` 写成 `1812 处`；`related_abolished_alerts` 仅作背景参考勿当直引报错）。
2. **重点核验原文与红线（全量标准 100% 上最终核查表，漏查数 = 0）**：先调 `action:"libraries"`，`standard_ledger` 已完成全量版本初筛；**仅对正文引用了具体条号/限值的规范、`abolished_alerts`/`upcoming_notices`/`redline_override_notices`、真正的 `unmatched_codes`（最多查 1 次即标「待核」）及核心危大红线规范**用精确标准号同步查 `libraries` 返回的全部 `controlled_libraries`（严禁在指令或脚本中硬编码项目专属库名），仅在编制依据表挂名且台账已确认 `active` 无冲突的配套通用标准免重复拉全文；**禁止用 `read_file` 读 `.docx` 二进制，禁止给 `catalog` 传 `terms` 参数**；
3. **调用 `十四局工程.修订Word文档` 生成唯一修订版（禁 `rm`、禁覆盖原稿、禁出 `_v2` 副本）**：把全部修订攒齐写入唯一一份 `<原文件名>_修订审稿版.docx`（**绝不覆盖原稿、严禁 `rm`，不要另存 `_v2`/`_v3`**；若 `skipped_count > 0` 或复核发现新问题，合并后仍以原稿为 `input_docx` 重写同一份 `_修订审稿版.docx`）：确定性替换传 `old`+`new`（**全篇换旧标准号与旧书名必设 `replace_all: true`**，`old` 须带完整词组上下文，**严禁传单字/纯数字如 `"4"`**），争议/同稿参数矛盾/缺项/即将换版（未到实施日禁写入现行正文）/`unmatched_codes`（禁妄断现行有效）/条文说明/**设计或验收等级冲突（如防腐除锈等级 `Sa2.5 → St3`、混凝土/钢材/焊缝等级——严禁擅自改字降级，只挂批注请总工/设计定夺）**一律只传 `old`+`comment`，批注与回复优先传工具返回的 `【证据:8位短号】`（系统自动校验并展开为完整 32 位 `chunk-...`，严禁手抄猜测），同类重复问题合并挂 1 条批注且全程使用平实全中文说明具体问题与依据（禁止写 `"订正衍字“X”"` 这类无上下文碎批注，禁止夹杂未翻译或截断的英文单词）；
4. **回查 `skipped`**：核对工具返回的 `applied_count`/`skipped_count`/`skipped`，有跳过项则在回复中单列或换唯一短锚点补挂批注；
5. **结论先行汇报**：给出总体结论（“修改条数”以修订项数为准，勿与 `<w:del>` 节点数混淆；不吐出 `used_libraries`、`standard_check` 等内部字段） → **原稿全量标准核查表** → 重点修改与待决策项 → `output_docx` 路径与统计，供用户在 Word / WPS / ONLYOFFICE 逐条点 ✅ 接受 / ❌ 拒绝。
