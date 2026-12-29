# 第四章 V13 双通道编制与门禁说明

本目录新增 6 个通用脚本与 5 份跨项目脱敏人工风格范本，用于替代单体超长对话写稿与“正文混写免责声明”模式。**全部脚本零项目硬编码，具体输入清单由每次运行的外部 `spec.json` 传入。**

## 1. 核心架构（双层物理分离 + 确定性门禁）
1. **源表确定性渲染** — `scripts/render_source_tables.py`
   - 从上游 Excel 原样切块输出 `tables_rendered.md`（带 `<!--BLOCK_START:tbl_xx-->` 锚点）与 `table_facts.json`。
   - 自动识别并排除跨部位混放表（如其他洞室表），自动核验小计、装药+堵塞=孔深、线装药密度口径、单耗/面积×进尺。
2. **写前规范台账核验** — 调 `rag-go` `POST /api/v1/standards/check-batch` 与 `POST /api/v1/retriever`
   - 在生成小节前注入权威效力台账（废止替代、`SIGNED_CLAUSE_REPEAL` 上位强条、`revision_plan_code` 修订立项预警）。
3. **跨项目脱敏风格范本** — `scripts/extract_style_exemplar.py` → `references/exemplars/underground_tunnel_cavern/*.md`
   - 仅提取非目标项目人工原文（`<w:t>`+`<w:delText>`，跳过评审 `<w:ins>`）并脱敏，仅供学习颗粒度与语气。
4. **双通道结构化产出（V13）** — `scripts/run_ch4_v13_proto.py`
   - 模型单次返回严格 JSON：`{"body_markdown": "...", "issues": [{location, severity, summary, source_ref, action}]}`。
   - **正式报审版**（`*_formal.md`）：干净工程短中句（25～45 字/句）+ `{{TABLE:<id>}}` 原样表 + 坐标/规范对比表；自动过滤误混入坐标表的图签/图号/图框行。
   - **溯源审稿版**（`*_review.md`）：正文不变，节末自动渲染结构化《待核与源件异常清单表》；待核实/源表异常/废止对照全留痕。
5. **10 道确定性硬门禁**
   - `scripts/ch4_assemble_and_gate.py`：`G1` 粘贴行号、`G2` 重标题、`G3` 残留占位、`G4` 源表原样、`G5` 进尺冲突、`G6` 废止标准、`G7` 假满足、`G8` 跨专业禁词、`G9` 必写项。
   - `scripts/prose_lint.py`（`G10_PROSE_LINT`）：正文均句长 `≤42`、单句 `≥75` 字告警、AI 工作流黑话清零、正文内联 `〔待核实〕`/`〖批注〗` 清零、坐标流水账段落清零、坏括号/双波浪号清零；`PROHIB_DENSITY` 仅统计正文散文（跳过表格与编号安全清单）。
6. **单句手术拆改 + 数字/标准号守恒**
   - 仅把 `G10` 命中的长句逐句拆短（压平意外换行），并执行 `check_numeric_conservation(before, after)`；任何数字、小数点或标准号变化立即回退原句。

## 2. 全自动编排命令（线上资源目录，已接入 `plan_authoring_team` Wave 1 主开关）
- 自动生成 `spec.json` 并切块 Excel 源表：
  `python3 scripts/build_ch4_spec.py --title "<方案正式全称>" --as-of-date "<YYYY-MM-DD>" --ingest-dir "<RUN_DIR>/ingest" --materials-dir "<MATERIALS_DIR>" --run-dir "<RUN_DIR>/ch4_v13"`
- 并发双通道生成 + `G1～G10` 门禁 + 单句数字守恒拆改 + 双版 Word 导出：
  `python3 scripts/run_ch4_v13_proto.py --spec "<RUN_DIR>/ch4_v13/ch4_v13_spec.json" --concurrency 3 --assemble --export-docx --title "<方案正式全称>"`
  *(说明：外层使用含 `pyyaml` 的系统 `python3`；脚本内部自动选取含 `openpyxl`/`python-docx` 的 `.venv-ooxml/bin/python` 调用 `render_source_tables.py` 与 `export_annotated_docx.py`。)*
- **第 1～4 章全自动双通道编排（`4 → 3 → 1 → 2` 总工因果序，含 `1.8` LEC 算术校核与 `2.2.2` 标准零孤儿闭合）**：
  `python3 scripts/plan_v13_pipeline.py --title "<方案正式全称>" --as-of-date "<YYYY-MM-DD>" --ingest-dir "<RUN_DIR>/ingest" --materials-dir "<MATERIALS_DIR>" --run-dir "<RUN_DIR>/v13_ch1_4" --concurrency 4 --export-docx`
- 单项工具命令：
  - `python3 scripts/render_source_tables.py --help`
  - `python3 scripts/extract_style_exemplar.py --help`
  - `python3 scripts/ch4_assemble_and_gate.py --help`
  - `python3 scripts/prose_lint.py --input <formal.md> --max-len 75`

## 3. 边界说明
- `agent_teams.json` / `agent_roles.json` / `multi-agent-authoring/SKILL.md` / `construction-plan-review/SKILL.md` 由 `codex-workspace-mcp` 编译期 `include_str!` 嵌入；改完须重编发布二进制上线。
- 第 1～3、5～10 章暂保持原有 Wave 2/3 流程，待第四章 V13 全自动在真实项目验证通过后再推广至全书十章。
- 项目专用测试 spec（`s1_*.json`、`s4_*.json`、`v13_proto_spec.json`）不进入生产资源目录。
