---
name: multi-agent-authoring
description: 召集水电十四局定型多角色协同编制组（水电/换版/临电席 + 岩土钻爆/计算书体检/证据链席 + 红线防退件/ITP席），合龙过 rag-go 真强条门禁并交付双版 Word。
---

# 施工方案协同编制

本技能直接调度平台内置多 Agent 团队预设 `plan_authoring_team`（水电与部署概况席 + 岩土钻爆与工艺计算席 + 中方红线与论证防退件席），各编制席并行写入独立草稿章节，同步执行图纸换版排雷、48号文计算书体检、临电防反送电校验与 `rag-go` 实时强条核验。

## 执行步骤（总工 `4 → 3 → 1` 三波六专席并行 + 十四局官方十章制 + CAD 附图流水线）

1. **Stage 0 · 主控建档锁标验几何与前置约束（绝不抢先算风水电、不提前瞎画图！严禁主控席翻读 `scripts/*.py` 与 `rules/*.json` 源码！严禁从 `<RUN_DIR>` 以外的历史/兄弟目录拷贝旧 `ingest/`！）**：使用 `/home/user10/v2-deploy/.venv-ooxml/bin/python` 对 `<MATERIALS_DIR>` 全新完成 `ingest_upstream.py`（自动桥接 PyMuPDF + `docx_inspect.py`/`openpyxl` 两遍孤岛切表 + 正交投影蓝图消歧 + 图号主键新旧版本覆盖 `version_conflicts.json` 与 `unprovided_referenced_docs` + 双层扫描 PDF 走 `glm-ocr` 0.9B 持久化缓存，产出置顶必读清单的 `materials_nav_index.md`、轻量化 `materials_toc_slim.json`、带 `page_titles` 的 `figure_assets.json` 与 `read_manifest.json`）、`search_ingested.py --title`、`verify_plan_calcs.py` 生成 `<RUN_DIR>/geometry_receipt.json`（锁死横断面跨度 `B` 与分层高程闭合）、`检索知识库` 冻结 `frozen_standards.json`（**前置写入 `forbidden_series` 行业禁用标准系列与废止红牌，即将实施标准禁入主表**）与区分主角本体和借路通道的 `upstream_facts.json`（**前置透出 `cad_dimension_overrides_and_load_warnings` 与 `required_special_trades`**）。
2. **Wave 1 · 模板装配《第四章 施工工艺方法》+ 附图 + 独立盲审 + 单章红线门禁**：调 `agents.spawn` 显式传 `role_id: "plan_drafter_process"`、`timeout_secs: 900`、`post_check: "standards_ledger"`——先定制写 `4.1/4.2/4.3.3` 并落盘 `ch4_craft_decision.json`（含 `scaffold_type` 互斥架型锁），再从 `ingest/ch4-templates/` 装配 `4.3.2` 与 `4.3.4～4.8`（严禁混拼互斥分支、彻底删去 `分支 A/B` 标签），并经 `检索知识库` 动态拉取 `DL/T 5863`、`JGJ/T 231`、`GB 55023`、`JGJ 130`、`GB 6722`（浅/深孔分条）等规范正文回填附表；台账 `ch4_source_ledger.json` 严禁 OCR 页眉/空表头充数（要点覆盖仅作参考，禁逼迫假打卡）。返回前必过 `run_redline_audit.py --wave 1 --strict`（`0 HARD_FAIL`，真实统计 `deferred_placeholders_count`）；并另起带 `rag-go` 权限的**独立盲审子席**（禁读台账）核查高风险条款蕴含与跨表物理自洽。
3. **Wave 2 · 承接第 4 章三席并行精写**：调 `agents.spawn`（`max_concurrency: 3`, `timeout_secs: 900`, `post_check: "standards_ledger"`；子专席可按需精读 `ingest/extracted/` 原件与调用 `检索知识库`）并行拉起 `role_id: "plan_drafter_resources"`（`03-construction-plan.md`［`3.4` 指向第 6 章详表，若列人数须与第 6 章一致］与 `ch3_resource_plan.json`，单洞面 `≤9` 人、零孤儿设备）、`role_id: "plan_author_compliance"`（**无字数上限**按十四局 `5.1.1～5.6` 详实编写 `05-guarantee.md`）与 `role_id: "plan_author_itp_emergency"`（并行写出 `06-management.md`、`07-acceptance.md`、`08-emergency.md`）。
4. **Wave 3 · 跑计算器 → 两席并行回头写《第 1/2 章》||《第 9/10 章》**：用 `ch3_resource_plan.json` + `ch4_craft_decision.json` 按 `tool-and-schema-playbook.md` 紧凑 schema 跑 `verify_plan_calcs.py`（能力不足回写第 3 章！），再调 `agents.spawn`（`max_concurrency: 2`, `timeout_secs: 900`, `post_check: "standards_ledger"`）并行拉起 `role_id: "plan_drafter_org"`（`01-overview.md` 含 `1.8` 风险辨识与 LEC 表 + `02-basis.md` 四节正式公文）与 `role_id: "plan_drafter_mandatory"`（`09-mandatory.md` 第九章强条识别及执行 + `10-drawings-calcs.md` 第十章计算书及相关施工图纸）。
5. **Stage 4 · 红线总审与带图双版 Word 交付**：运行 `run_redline_audit.py --strict`（**严禁主控翻读 `.py`/`.json` 规则源码**，直接读 `redline_audit.json` 的 `findings` 数组）修复至 `0 HARD_FAIL`、`0` 占位符，再跑 `export_annotated_docx.py` 输出十章制 `_正式报审版.docx`、`_溯源批注审稿版.docx` 与 `draft.md`。
