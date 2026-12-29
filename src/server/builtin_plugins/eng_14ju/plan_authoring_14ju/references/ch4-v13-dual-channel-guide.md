# 第 1～4 章 V13 双通道图文联编与门禁说明

本目录已升级为**第 1～4 章全自动神经符号双通道图文联编流水线**（`4 → 3 → 1 → 2` 总工因果序），替代单体超长对话写稿与“正文混写免责声明”模式。**全部脚本零项目、零公司、零标准号硬编码，具体输入清单由每次运行的外部参数传入。**

## 1. 核心架构（双层物理分离 + 真原文检索 + 自动出图 + 确定性门禁）
1. **源件解析与进度锁定** — `scripts/ingest_upstream.py` + `scripts/schedule_parser.py` + `scripts/render_source_tables.py`
   - 自动抽取 PDF / Word / Excel / CAD（扫描 PDF 与缺字 CAD 自动走 OCR 回填）；`schedule_parser.py` 通用解析 Primavera P6 `.xer`（GB18030）、甘特图 PDF 与 Excel（非重叠 IDF 覆盖 + `及/与/和/、` 归一化）；`render_source_tables.py` 原样切块 Excel 源表并核验算术闭合。
2. **写前规范真原文检索与适用范围核对** — `scripts/run_ch4_v11_ab.py` → `rag-go` `POST /api/v1/retriever` + `POST /api/v1/standards/check-batch`
   - 读取 `m["snippet"]` 真实条文原文并附带完整规范书名、`p.页码`、行业归口与适用提示；严禁把与本项目地质/专业不符的专门规范写入正文或参数表。
3. **跨项目脱敏风格范本** — `references/exemplars/`（5 类专业目录：`open_air_road_slope`、`surface_civil_site_works`、`surface_steel_structure`、`surface_water_treatment`、`underground_tunnel_cavern`）
   - 仅供学习颗粒度、动词与短句节奏，不含项目数值或未核验标准条号。做严格留一盲测时，可配合 `--exclude-case-id` 排除 `toc_case_bank.json` 中同专业案例。
4. **神经符号 DAG 与双通道结构化产出** — `scripts/plan_dag.py` + `scripts/build_ch4_spec.py` + `scripts/run_ch4_v13_proto.py` + `scripts/plan_v13_pipeline.py`
   - `build_ch4_spec.py` 构建 `PatchBoard` 强类型参数锁与分站/责任台账，按物理依赖拦截倒置（如回填晚于调试），且未确认站别/设备对应关系时禁硬拆互斥小节。
   - 正文严格遵守老总工紧实排版：**禁止单一工序拆碎 `####` 四级标题**；规范原文已给实操硬参数时直引并标标准号，未给定制参数才标“待设计确认”并入 `issues`。
   - **正式报审版**（`chapters/*.md`）与**溯源审稿版**（`chapters_review/*.md`，含右侧原生气泡 + 节末《待核与源件异常清单表》）物理分离；`prose_polish.py` 负责表去重与 1:1 表号重排（跳过审稿版内嵌附表）。
5. **自动中文流程图与原图/CAD 裁切** — `scripts/auto_figures.py`
   - 基于实际 DAG 工序与 `schedule_nodes.json` 自动渲染 A4 比例中文流程图（`fig4_1_overall_flow.jpg`、`fig3_1_schedule_logic.jpg`），并复用 `maiyulao-cad render` / `pdftoppm` 裁切 `figure_assets.json` 中真实 `.dwg` 与小页数 `.pdf` 蓝图，自动剔除白边与空白页后幂等嵌入双版 Word（同步剥离多余的 ```` ```text ```` 字符流程框）。
6. **确定性门禁与跨章审计**
   - `scripts/ch4_assemble_and_gate.py`（`G1～G9`）+ `scripts/prose_lint.py`（`G10_PROSE_LINT` + 数字/标准号守恒拆改）+ `scripts/cross_audit.py`（跨章只读三阶段矛盾审计）+ `scripts/export_annotated_docx.py`（静态 `表X.X-N` 书签表题，避免 LibreOffice/WPS `STYLEREF` 误展开标题全文）。

## 2. 全自动编排命令（线上资源目录，已接入 `plan_authoring_team` 默认主开关）
- **全书十章全自动图文联编（推荐）**：
  `python3 scripts/plan_v13_pipeline.py --title "<方案正式全称>" --as-of-date "<YYYY-MM-DD>" --ingest-dir "<RUN_DIR>/ingest" --materials-dir "<MATERIALS_DIR>" --run-dir "<RUN_DIR>/v13_full" --full-10 --concurrency 3 --export-docx`
  *(可选：`--blind-no-exemplar` 关闭全部范本做零先验盲测、`--exclude-case-id <ID>` 留一盲测、`--calcs-receipt <JSON>`、`--no-auto-figures`；去掉 `--full-10` 即仅编第 1～4 章。)*
- **构建 RAG 现行标准工艺卡库**：
  `python3 scripts/build_craft_cards.py --rag-url http://127.0.0.1:8082 --as-of-date "<YYYY-MM-DD>"`
- **第 1～4 章全自动图文联编**：
  `python3 scripts/plan_v13_pipeline.py --title "<方案正式全称>" --as-of-date "<YYYY-MM-DD>" --ingest-dir "<RUN_DIR>/ingest" --materials-dir "<MATERIALS_DIR>" --run-dir "<RUN_DIR>/v13_ch1_4" --concurrency 3 --export-docx`
  *(可选：`--schedule-dir <进度计划目录>`、`--schedule-json <已解析JSON>`、`--exclude-case-id <盲测排除案例>`、`--no-auto-figures`)*
- **仅单编第四章**：
  `python3 scripts/build_ch4_spec.py --title "<方案正式全称>" --as-of-date "<YYYY-MM-DD>" --ingest-dir "<RUN_DIR>/ingest" --materials-dir "<MATERIALS_DIR>" --run-dir "<RUN_DIR>/ch4_v13"`
  `python3 scripts/run_ch4_v13_proto.py --spec "<RUN_DIR>/ch4_v13/ch4_v13_spec.json" --concurrency 3 --assemble --export-docx --title "<方案正式全称>"`
- **单独补跑出图与嵌图**：
  `python3 scripts/auto_figures.py --run-dir "<RUN_DIR>/v13_ch1_4" --ingest-dir "<RUN_DIR>/ingest" --schedule-json "<RUN_DIR>/v13_ch1_4/schedule_nodes.json"`
- *(说明：外层使用含 `pyyaml` 的系统 `python3`；脚本内部自动选取含 `openpyxl`/`python-docx` 的 `.venv-ooxml/bin/python` 调用 `render_source_tables.py` 与 `export_annotated_docx.py`。)*

## 3. 边界与运维说明
- `agent_teams.json` / `agent_roles.json` / `multi-agent-authoring/SKILL.md` / `construction-plan-review/SKILL.md` 由 `codex-workspace-mcp` 编译期 `include_str!` 嵌入；改完须重编 release 二进制并核验 SHA256 与 `/proc/<pid>/maps`。
- 历史导出 `.docx` 默认使用 Windows 标准公文字体（宋体/黑体/Times New Roman）；在 Linux WPS 打开时若提示缺失字体，属本机未安装 Windows 字体映射，不影响 Windows 端版式。
- 第 5～10 章已迁入 `scripts/plan_v13_ch5_10.py`（通过 `--full-10` 一次跑通全书十章，`Ch2` 自动放在末尾实现十章零孤儿闭环）。
- 早期项目专用测试 spec（`s1_*.json`、`s4_*.json`、`v13_proto_spec.json`）已归档至 `scripts/archive/`。
