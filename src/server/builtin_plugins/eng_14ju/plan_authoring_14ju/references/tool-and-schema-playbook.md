# 纯工具调用指南（`tool-and-schema-playbook.md` · 十四局官方十章制 `4 → 3 → 1` 三波六专席并行版）

> **环境与运行时强提醒（必看）**：
> - QuickJS JS 工具沙箱内**不存在 `process.env`**，严禁在 JS 代码里写 `process.env.PLAN_PKG_ROOT`！
> - **严禁主控席用 `io.read` / `io.search` / `grep` / `slice` / `cat` 翻读 `plan_authoring_14ju/scripts/*.py` 或 `rules/*.json` 源码！**（红线排错直接读 `redline_audit.json` 的 `findings` 数组改对应章节 `.md`。）
> - **严禁主控席在 Stage 0 从 `<RUN_DIR>` 以外的任何历史运行或兄弟输出目录拷贝旧 `ingest/`、`upstream_facts.json` 或 `frozen_standards.json`！** 必须对当前 `<MATERIALS_DIR>` 全新执行 `ingest_upstream.py` 与 `search_ingested.py`（注：各子专席按需精读本 `<RUN_DIR>/ingest/extracted/` 原件与调用 `检索知识库` 的权限 100% 保留）。
> - 执行 Python 脚本一律走命令工具，固定前缀：
>   `PLAN_PKG_ROOT=/home/user10/v2-deploy/quickagent-web/resources/src/server/builtin_plugins/eng_14ju/plan_authoring_14ju`
>   `PY_BIN=/home/user10/v2-deploy/.venv-ooxml/bin/python`（Python 3.12；若不存在则回退 `python3`）。
> - **原生 `role_id` 纪律**：调 `agents.spawn` 必须传入 `role_id`（自动挂载 `14ju-10chapter-authoring-guide.md` 与对应原装 `vendor_skills/`）+ `post_check: "standards_ledger"` + `as_of_date`，**严禁漏传 `role_id` 手拼裸 `skill_paths`**！
> - **核心因果铁律与成书目录分离**：成书严格采用**十四局官方十章制（`01-overview.md` ～ `10-drawings-calcs.md`）**；后台编写顺序固定：**Stage 0 建档锁标（不画图、不算风水电） → Wave 1 第 4 章（翻一手原件+查库+画真图/流程图） → Wave 2 三席并行（第 3 章 || 第 5 章 || 第 6～8 章）→ Wave 3 算风水电后两席并行回头写（第 1/2 章 || 第 9/10 章）→ Stage 4 红线硬审与双版 Word**。

---

## 一、Stage 0：全页资料建档 + 查库锁标（主控席 · 绝不算风水电、不提前瞎画图、绝不拷兄弟目录！）

```bash
PLAN_PKG_ROOT=/home/user10/v2-deploy/quickagent-web/resources/src/server/builtin_plugins/eng_14ju/plan_authoring_14ju
PY_BIN=/home/user10/v2-deploy/.venv-ooxml/bin/python
[ -x "$PY_BIN" ] || PY_BIN=python3
"$PY_BIN" "$PLAN_PKG_ROOT/scripts/ingest_upstream.py" --source "<MATERIALS_DIR>" --out "<RUN_DIR>/ingest"
"$PY_BIN" "$PLAN_PKG_ROOT/scripts/search_ingested.py" --ingest-dir "<RUN_DIR>/ingest" --title "<方案正式全称>" --keywords "<核心部位词1,核心部位词2>"
```

- `ingest_upstream.py` 自动桥接 PyMuPDF + 复用官方 `docx_inspect.py`/`openpyxl`（**两遍孤岛切表产出 `[EXCEL_TABLE]` 独立表题边界**）+ 识别双层扫描 PDF（`3 Tr`）走内网 `glm-ocr` 0.9B（带 SHA-256 持久化缓存，并对蓝图实施正交投影视图消歧），按图签图号主键跨文件识别新旧版本覆盖产出 `version_conflicts.json` 与 `unprovided_referenced_docs`（引而未附原图清单），输出两级轻量目录树 `<RUN_DIR>/ingest/materials_nav_index.md`（顶部 `## 零` 置顶 4 类施工工法与专项附件必读清单及 `E` 节版本/缺图提醒）、轻量化 `<350 KB` 的 `materials_toc_slim.json`（适配 QuickJS 1 MiB `io.read` 上限）、完整树 `materials_catalog.json`、带按页图名 `page_titles` 的真实原图清单 `figure_assets.json`、`must_cover_checklist.json` 与 `read_manifest.json`（残留 `vlm_fallback_files` 调 `识别扫描蓝图`）。
- **Stage 0 空间几何闭合 hard-gate（必跑！）**：提取横断面图或三维尺寸说明中的真实跨度/宽度 `span_width_m`（严禁从纵剖面取柱距/洞长作跨度！若新旧图纸存在断面跨度变化，同时填写 `alt_legacy_span_width_m` 与 `legacy_span_note`）与各主分层高程/面积，落盘 `<RUN_DIR>/geometry_input.json` 并运行校验器生成 `<RUN_DIR>/geometry_receipt.json`（Exit 2 拒算则当场复核横断面原图纠偏！）：
```json
{
  "geometry": {
    "span_width_m": 0.0,
    "alt_legacy_span_width_m": null,
    "legacy_span_note": "",
    "length_m": 0.0,
    "top_el_m": 0.0,
    "bottom_el_m": 0.0,
    "total_height_m": 0.0,
    "section_type": "arch",
    "check_total_height_closure": true,
    "layers": [
      {"name": "L1", "height_m": 0.0, "top_el_m": 0.0, "bottom_el_m": 0.0, "full_width": true, "excav_area_m2": 0.0, "area_uses_legacy_span": false}
    ],
    "source": "<横断面图/分层断面图图号>"
  }
}
```
```bash
"$PY_BIN" "$PLAN_PKG_ROOT/scripts/verify_plan_calcs.py" --input "<RUN_DIR>/geometry_input.json" --out "<RUN_DIR>/geometry_receipt.json"
```
- `search_ingested.py` 动态读取 `cad_frames/*.json` 生成本项目子图框/表名核对清单（含 `scope_rule` 主次定界规则），调用 `rag-go` 提取 Tier-1 技术书标准号，生成 `focused_context.md` 与 `ch5_8_tech_specs_digest.md`；并支持后续专席用 `--expand-doc "<文件名片段>"` 毫秒级下钻长文档 3～4 级精确章节行号。
- 调 `十四局工程.检索知识库`（先 `action:"libraries"` 获取 `controlled_libraries`；含标准号并查 `action:"check_ledger"`；查单版 `action:"standard"` 必填 `message` 且**不传 `as_of_date`**；书名严格照录官方 `standard_name`；`【证据:hex】` 单独存 `evidence_tag` 字段），落盘 `<RUN_DIR>/frozen_standards.json`。**效力红线**：凡 `rag-go` 返回“即将实施（未到生效日 / `HTTP 422 未开放查阅`）”的新版标准，只单独登记进 `upcoming_reference` 供第 `2.1` 节写 1 句换版衔接说明，**严禁作为现行标准锁入 `standards` 主表**，并必须同时锁入报审基准日现行有效版本！
- 落盘纯客观事实 `<RUN_DIR>/upstream_facts.json`（必须严格按方案标题区分 `primary_target_subparts`［目标工程本体，须精读 `materials_nav_index.md` 第零节专项施工附图与横道图提取真实分层、斜坡道留拆、岩台与竖井工法］与 `access_channels_and_interfaces`［借路施工通道及交岔锁口接口］，并记录几何/高程/桩号/纵坡、地质涌水、里程碑、排除边界、技联单/换版项、证照核验情况——绝不提前编造工作面台数或风水电结论）。
- **Stage 0 前置硬约束卡片（必写进 `frozen_standards.json` 与 `upstream_facts.json`，防写完 10 章再返修！）**：
  - `frozen_standards.json` 新增 `forbidden_series`（如抽蓄/水电行业禁用 `JGJ/T 46` 系列、禁混纯水利 `SL` 系列）与 `abolished_alerts`（已废止红牌，严禁入文）；
  - `upstream_facts.json` 新增 `cad_dimension_overrides_and_load_warnings`（CAD 覆盖标注尺寸告警、计算书异常低荷载、未附原图清单）与 `required_special_trades`（涉及脚手架必配持证架子工、涉及吊装必配起重司索信号工）。
- **Stage 0 不再提前调用 `render_14ju_figures.py` 瞎画假断面图**，只将上游真实图纸登记进 `ingest/figure_assets.json` 交给 Wave 1 按定稿工序配图。

---

## 二、Wave 1：先定《第四章 施工工艺方法》+ 附图 + `ch4_craft_decision.json`（走原生 `role_id`）

Wave 1 第四章专席在敲定真实工序后，自行编写 `<RUN_DIR>/figures_request.json` 并调用 `render_14ju_figures.py`（至少 2～4 张：流程框图走 `cad_template` `process_flowchart`；布置/断面/施工图优先从 `ingest/figure_assets.json` 真实原图做 `pdf_crop` 裁切）：

```json
{
  "task_id": "<RUN_ID>",
  "project": "<项目全称>",
  "subproject": "<本方案子项简称>",
  "date": "<YYYY年MM月>",
  "figures": [
    {
      "fig_no": "图4.1-1",
      "caption": "<本工程名称>总体施工工艺流程图",
      "slug": "fig_4_1_1_flowchart",
      "source": "cad_template",
      "template_id": "process_flowchart",
      "fields": {"title1": "<工程简称>", "title2": "施工工艺流程图", "drawingNo": "FA-01"},
      "params": {"flow_steps": "施工准备|测量放样|<核心工序>|...|竣工验收"}
    },
    {
      "fig_no": "图4.x-1",
      "caption": "<真实蓝图或施工附图名称>",
      "slug": "fig_4_x_1_blueprint",
      "source": "pdf_crop",
      "pdf_path": "<ingest/figure_assets.json 中登记的真实 PDF 绝对路径>",
      "page": 1,
      "dpi": 140
    }
  ]
}
```
```bash
"$PY_BIN" "$PLAN_PKG_ROOT/scripts/render_14ju_figures.py" --spec "<RUN_DIR>/figures_request.json" --out-dir "<RUN_DIR>/figures"
```

*(仅当无可用真实 PDF 原图且参数源自 CAD 实标值时，方可选用其余 22 套母版 ID：`site_general_and_gantt`、`a3_blank_1to75`、`a2_blank_1to100`、`cavern_bench_sequence`、`cavern_crane_beam_blast`、`tunnel_arch_support`、`tunnel_circular_lining`、`tunnel_blast_design`、`cavern_bench_blast`、`tunnel_steel_arch_pipe_shed`、`cavern_monitoring_layout`、`tunnel_mep_utilities`、`tunnel_longitudinal_profile`、`grouting_ring_layout`、`tunnel_concrete_lining_stage`、`tunnel_plug_blocks`、`grouting_pid_diagram`、`vertical_shaft_support`、`vertical_shaft_blast`、`inclined_shaft_raise_bore`、`tunnel_rock_slope_portal`、`anchor_bolt_detail`。)*

```js
await agents.spawn({
  max_concurrency: 1,
  timeout_secs: 900,
  as_of_date: "<YYYY-MM-DD>",
  post_check: "standards_ledger",
  agents: [
    {
      role_id: "plan_drafter_process",
      task: "【第四章总工编制任务（先锁几何与边界→点齐全部施工原件→锁死十四局专业母版二～四级目录树→再写正文→过 Wave 1 红线门禁！严禁复述提示词元标签！）】\n你是水电十四局项目部总工程师，负责定稿《第四章 施工工艺方法》（全书 4→3→1 因果链的龙头）。必须严格按以下 5 步执行：\n- **路径与工具纪律**：QuickJS JS 沙箱无 `process.env`；**严禁对 `PLAN_PKG_ROOT`（`/home/user10/v2-deploy/quickagent-web/resources/...`）或 workspace 以外任何路径调用 `io.list` / `io.read` / `io.search` 翻读脚本源码目录**（免越界审批挂起，且下文已完整给出 JSON schema 与工具签名）。\n\n第一步：先锁空间几何真源与主次边界 + 100% 精读 `materials_nav_index.md` 第零节全部一手原件（零进程纯工作区 `io.read`！）\n1. 先读 `<RUN_DIR>/geometry_receipt.json`（**主跨度 `span_width_m`、`alt_legacy_span_width_m` 与分层高程唯一真源，严禁偏离或把纵剖面柱距/洞高误作跨度 `B`**）、`<RUN_DIR>/upstream_facts.json`、`<RUN_DIR>/frozen_standards.json`、`<RUN_DIR>/ingest/must_cover_checklist.json`、`<RUN_DIR>/ingest/figure_assets.json`、`<RUN_DIR>/ingest/materials_nav_index.md`（含 `### E` 版本覆盖与未提供原图边界清单）与轻量化 `<RUN_DIR>/ingest/materials_toc_slim.json`（`<350 KB`，**勿直接全量 `io.read` 超 1 MiB 的 `materials_catalog.json`**）。\n2. **主次定界与防串表/防脑补铁律**：① 必须以方案正式标题锁定的目标工程本体为唯一编制主角，相邻运输洞、施工支洞、廊道仅作借路通道与交岔锁口接口交代；② 读 Excel 时务必核对每个 `[EXCEL_TABLE #k | title=\"...\"]` 块头表题归属实体，**严禁将表题指向其他单体/邻近洞室的残留参数表混抄进本方案！** ③ 凡 `version_conflicts` 标注被新版覆盖的旧版页，一律执行终版图尺寸并仅在批注交代与旧参数表/进度表的差异；④ 凡 `unprovided_referenced_docs` 列明的引而未附项目图号，一律如实标注“资料夹未附原图，具体要求按专项原图核定”，**严禁伪装已读原图脑补敷设或构造规则！**\n3. **必须 100% 逐份精读 `materials_nav_index.md` 第零节置顶的 4 组必读原件（一份不许漏！不要只读设计蓝图而跳过 `附件/` 目录下的施工附图和试验报告！）**：\n   ① **本方案专项施工附图与进度横道图**（提取真实分层高程、斜坡道留拆顺序、竖井真实开挖出渣方式、斜岩台导向样架与期中穿插浇筑节点——**严禁不读施工附图就拿原理卡脑补现场未采用的设备如反井钻机，严禁把岩石斜岩台开挖踢作接口！**）；\n   ② 设计蓝图与 CAD 图框解析件（锁死本体几何尺寸、支护参数与工程量）；\n   ③ 本专业设计院《施工技术要求》与《技术联系单/设计通知单》（**凡其中规定的系统支护与不良地质随机加强支护手段——如随机预应力锚杆、预应力锚索、混凝土塞等——均须在 `4.5.3` 写出完整施工工艺与参数表！**）；\n   ④ 全部《专项计算书》《爆破/材料参数表 Excel》与**全部《现场工艺试验总结报告》**（喷射混凝土、锚杆注浆、铜绞线防雷接地放热焊接等，逐份落地到对应小节——写实型钢规格、外形尺寸、立杆纵横距×步距×连墙件、孔网药量、水灰比配合比、注浆压力与放热焊接参数）。\n\n第二步：主动动态查 `rag-go` 知识库（必做，凡拟列规范数值表必先查库取真值！）\n直接按以下精确 JS 签名调用 `十四局工程.检索知识库` 核实现行国标/行标/企标工法的操作规定、量化控制指标与准确条文号（地下监测须同时查地下建筑物安全监测与爆破安全监测现行规范）：\n- 查库列表：`const libsRes = 十四局工程.检索知识库({ action: \"libraries\" }); const controlled = libsRes.data.controlled_libraries;`\n- 查规范原文（**`standard` 不支持 `as_of_date` 参数，切勿传入！**）：`十四局工程.检索知识库({ action: \"standard\", message: \"<完整标准号 关键词>\", selected_libraries: controlled, text_top_k: 6 })`\n- 查主题/工法（带 `as_of_date`）：`十四局工程.检索知识库({ action: \"search\", query: \"<工艺关键词>\", search_mode: \"hybrid\", enable_rerank: false, selected_libraries: [...new Set([...controlled, \"企业工法库\"])], as_of_date: \"<YYYY-MM-DD>\", text_top_k: 6 })`\n- **无真值禁成表红线**：凡挂国家/行业标准名号编列的允许值/频次/偏差数值表，其表内数值必须来自 `检索知识库` 返回原文或项目《施工技术要求》原表；若库内未收录某规范附表原文，**严禁凭记忆编造数值表**（改写已核实条文定性规定或引项目《施工技术要求》原表）。\n- **即将实施标准红线**：若某新版标准报 `HTTP 422 即将实施期未开放查阅`，**严禁在第四章正文或批注中硬引该未生效版**，一律改引报审基准日现行有效标准及本项目《施工技术要求》。\n\n第二步·补：Wave 1A 定制 → Wave 1B 模板装配（互斥分支锁 + 动态 Chain-of-RAG 附表检索！）→ Wave 1C 独立盲审官\n1. **Wave 1A（定制核心）**：先 `io.read` `<RUN_DIR>/ingest/ch4-section-cards.md`、`<RUN_DIR>/ingest/ch4_section_roles.json` 与（地下开挖支护类）`<RUN_DIR>/ingest/ch4-content-points.md`（仅作覆盖参考，禁逼迫假打卡）。只定制精写 `4.1`、`4.2`、`4.3.3`，并落盘 `ch4_craft_decision.json`（含 `scaffold_type: \"ringlock\"|\"coupler\"|\"none\"` 与 `grounding_type`）。\n2. **Wave 1B（模板装配，严禁从白纸重写 `4.3.2` 与 `4.3.4～4.8`！）**：逐份读取 `<RUN_DIR>/ingest/ch4-templates/00-index.md` 及对应模块底稿——① **互斥分支唯一锁**：`4.8` 按 `scaffold_type` 二选一（删另一分支全文，禁盘扣表混贴扣件正文），`4.7` 彻底删去标题及表格 `分支 A/B` 标签；② **动态 Chain-of-RAG 附表检索**：装配 `4.6`、`4.8`、`4.3.2.6` 前必调 `检索知识库`（`action:\"standard\"`/`\"search\"`）拉取 `DL/T 5863`、`JGJ/T 231`、`GB 55023`、`JGJ 130`、`GB 6722`（区分第 6.9.3 浅孔与第 6.9.4 深孔）真实条文回填，不得只查 `check_ledger` 就留空；项目缺图维持 `〔待原图核定〕` 且严禁关键词盲填；③ **跨表/同句闭合**：`4.3.2.4` 堵塞长度与 `4.4.2` 最小抵抗线不打架、电子雷管不套“同段并联异段串联”、PVC-U 不写热熔、永久/临时抽检率不倒挂、母材电阻报告不冒充接头结论；④ `4.2` 表必写人机配合，不自立原则，无出处参数写 `〔待项目部提供：…〕`/`〔待现场试验确定：…〕`/`〔待总工确认：…〕`/`〔待原图核定：…〕` 并清零原始 `〔参数：…〕` 与 `<!--`。\n3. **Wave 1C（独立盲审官 · 带 `rag-go` 工具权限！）**：合成 `04-process.md` 并过 `--wave 1 --strict` 后，另起干净上下文审核子席（**禁读 `ch4_source_ledger.json`**），直接拿 `04-process.md`、`ingest/extracted/` 与 `检索知识库` 做去锚定抽查：高风险条款是否真实查库、摘录是否非 OCR 页眉/空表头、表文与物理常识是否自洽。\n\n第三步：按正文出现顺序递增编号生成本章附图（`<RUN_DIR>/figures/`，严禁图号倒挂！）\n用 `io.write` 将 JSON 写入 `<RUN_DIR>/figures_request.json`（至少 3～5 张：① 用 `source: \"cad_template\"` + `template_id: \"process_flowchart\"` 生成总体及关键分层开挖/支护流程框图；② **必须先查看 `figure_assets.json` 中的 `page_titles` 页码—图名映射**，优先从新版专项施工附图中精准裁切有效页码，**严禁偷懒全传 `page: 1` 裁出封面**，**同一 `图4.x-` 小节前缀下严格按正文嵌入先后顺序递增编号**），严格按此模板：\n`{\"project\":\"<项目全称>\",\"subproject\":\"<本方案子项简称>\",\"date\":\"<YYYY年MM月>\",\"figures\":[{\"fig_no\":\"图4.1-1\",\"caption\":\"<本工程>总体施工工艺流程图\",\"slug\":\"fig_4_1_1_flowchart\",\"source\":\"cad_template\",\"template_id\":\"process_flowchart\",\"fields\":{\"title1\":\"<工程简称>\",\"title2\":\"施工工艺流程图\",\"drawingNo\":\"FA-01\"},\"params\":{\"flow_steps\":\"工序1|工序2|工序3|...\"}},{\"fig_no\":\"图4.x-1\",\"caption\":\"<真实施工附图页图名>\",\"slug\":\"fig_4_x_1_drawing\",\"source\":\"pdf_crop\",\"pdf_path\":\"<ingest/figure_assets.json 中登记的真实 PDF 绝对路径>\",\"page\":<page_titles 中对应的真实页码>,\"dpi\":140}]}`\n然后直接调用：\n`process.exec_command({ cmd: \"/home/user10/v2-deploy/.venv-ooxml/bin/python /home/user10/v2-deploy/quickagent-web/resources/src/server/builtin_plugins/eng_14ju/plan_authoring_14ju/scripts/render_14ju_figures.py --spec <RUN_DIR>/figures_request.json --out-dir <RUN_DIR>/figures\" })`\n读取 `<RUN_DIR>/figures/manifest.json` 获取 `markdown_embed` 嵌入正文。\n\n第四步：先锁十四局专业母版二～四级目录树与表格单一宿主（SSOT），再落盘三个交付文件（含来源台账）\n1. `<RUN_DIR>/chapters/04-process.md`（一级标题固定 `# 第四章 施工工艺方法`）：\n   - **目录骨架严格遵循 `14ju-10chapter-authoring-guide.md` 第四章对应专业分支定型二～四级目录**：\n     - 地下/开挖支护类（分支 A）固定二级顺序：`4.1 总体施工程序`（注意事项交代技术超挖与梯段孔倾角等实操控制） → `4.2 总体施工方案`［`表4.2-1`］ → `4.3 开挖施工工艺及方法`［`4.3.1` 分层流程与框图、`4.3.2` 定型 8 步开挖方法、`4.3.3` 本体实有关键部位（大跨含顶拱开挖、含岩壁梁必含岩台开挖与 `Φ48` 导向样架、交口段、竖井等）、`4.3.4` 不良地质、`4.3.5` 塌方处理、`4.3.6` 地下水防治及排水孔、`4.3.7` 顶拱掉块、`4.3.8` 具体已浇结构（如岩壁吊车梁混凝土）安全保护措施］ → `4.4 钻爆设计`［原则/全部分层爆破参数表与振速表/爆破器材］ → `4.5 <本部位>支护`［`4.5.1` 按表格单一宿主写 1 段定量综述并引用第 1 章 `表1.1.2-1/2`（不重复堆 3 张支护大表）/`4.5.2` 程序与工艺试验/`4.5.3` 全实有系统与随机支护工种（预应力锚杆含率定管理、预应力锚索含端头+对穿双参数表、造孔测斜与扶正器、分级加载序列、伸长值公式 `ΔL=PL/(EA)` 与 `-5%～+10%` 双控及夹片错牙判据、排水孔、钢筋肋拱与网/钢支撑、混凝土塞等；无管棚小导管不硬写超前支护）］ → `4.6 安全监测`［`4.6.1` 定型 8 个四级节：测点设置要求、监测频率（距开挖面测次表+变形速率测次表，**跨度 `B` 严格取自 `geometry_receipt.json`**）、监测要求（埋设后达规定龄期方可爆破，**严禁错写“1h 内方可爆破”**）、巡视检查、监测资料整编及分析、监控及反馈、洞室稳定判定（无库内附表真值时禁凭记忆造表）、量测数据处理与应用；`4.6.2` 永久监测］ → `4.7 防雷接地施工`［图纸/技术要求/接地试验报告涉及时必设，写清铜绞线放热焊接实测指标；未附电气原图的参数诚实标待原图核定］ → `4.8 脚手架安装、拆除`［有排架计算书时设在末尾：安装/拆除/注意事项/验收及验收表］。\n     - **严禁在第四章单开“施工通风、排水与临时用电照明”二级节**；**严禁表格单元格写“同上”**；**严禁把电气设备电压误写为不超过 36V**（仅局部照明安全电压 `≤36V/24V`，动力设备 `380V/220V`）；**严禁复述提示词元标签**；正文采用十四局正式报审公文语体，溯源与新旧图裁定写入句末 `〖批注｜来源：...｜位置：...｜说明：...〗`。\n2. `<RUN_DIR>/ch4_craft_decision.json`：结构化锁死 `work_environment`、`layering_plan`、`active_workfaces_count`、`required_subparts`、`craft_methods`、`required_equipment_list`、`has_blasting`、`has_anchor_cable`、`has_wet_drilling_or_shotcrete`、`has_hydro_test`、`drainage_mode_by_slope`、`fs_ss_sequence`、`structural_or_hoist_check_loads` 共 13 项下游交底字段。\n3. `<RUN_DIR>/ch4_source_ledger.json`：按 `ingest/ch4-section-cards.md` 第六节格式，**04-process.md 每个叶子小节（无下级编号）登记一条**：顶层必填 `points_catalog_applied`（地下爆破开挖支护类填 `true`；钢构/混凝土等非开挖类填 `false`，非地下爆破需附 `points_catalog_skip_reason`）；每个叶子小节必填 `section`、`role`（取自 `ch4_section_roles.json`）、`source_kind`、`source_file`、`clause`、`excerpt`（**除 `flow_chart` 外均须填 ≥15 字逐字实质条款原文，禁空、禁冒号结尾导语行、禁 OCR/VLM 页缓存头或 Excel 空表头**）；`covered_points` 等字段仅作覆盖参考（不强制硬过门禁，严禁凑数假打卡）；搬运型小节正文末带 `〖批注｜来源：<文件名或条款>｜位置：…｜说明：…〗`。\n\n第五步：Wave 1 出口必过硬门禁（自检修至 0 HARD_FAIL 再返回！）\n调用：`process.exec_command({ cmd: \"/home/user10/v2-deploy/.venv-ooxml/bin/python /home/user10/v2-deploy/quickagent-web/resources/src/server/builtin_plugins/eng_14ju/plan_authoring_14ju/scripts/run_redline_audit.py --chapters-dir <RUN_DIR>/chapters --wave 1 --industry <industry> --as-of-date <YYYY-MM-DD> --strict --out <RUN_DIR>/redline_wave1.json\" })`。\n若返回非 0，直接读取 `<RUN_DIR>/redline_wave1.json` 中 `findings` 数组（**严禁翻读 `.py` 脚本源码**），逐条修正 `04-process.md`（及必要时更新 `figures_request.json` 重生图序），重跑 `--wave 1 --strict` 直至 `hard_fail_count === 0` 方可结束任务！"
    }
  ]
});
```

---

## 三、Wave 2：承接第 4 章，三席并行写《第 3 章》||《第 5 章》||《第 6～8 章》（走原生 `role_id`）

*(各子专席可按需精读 `<RUN_DIR>/ingest/extracted/` 原件与调用 `检索知识库` 核实工程细节与条款，但须只写各自负责的目标章节文件。)*

```js
await agents.spawn({
  max_concurrency: 3,
  timeout_secs: 900,
  as_of_date: "<YYYY-MM-DD>",
  post_check: "standards_ledger",
  agents: [
    {
      role_id: "plan_drafter_resources",
      task: "【写作任务】依据 <RUN_DIR>/chapters/04-process.md、<RUN_DIR>/ch4_craft_decision.json 与 <RUN_DIR>/upstream_facts.json（可按需精读 ingest/extracted/ 原件核实参数），严格按 14ju-10chapter-authoring-guide.md 只写两个文件：1) <RUN_DIR>/chapters/03-construction-plan.md（一级标题“# 第三章 施工进度计划及主要资源配置计划”；3.1 施工进度计划：概述推进顺序 + 表3.1-1 全生命周期进度表［含前期已完/在建工序及形象进度备注，日期差与工期天数算术闭合］+ 小时级单循环作业时间表/单仓周转表及设备强度匹配校核；3.2 施工机械设备配置计划：表3.2-1 必含设备名称、规格型号、数量，与第 4 章工序严格对应、零孤儿设备；3.3 施工材料计划：表3.3-1 必含材料名称、规格型号、单位、数量，不混入土石方开挖工程量；3.4 人员配置计划：写明入场三级教育/交底/体检/班次轮换及地下单工作面同时作业 6～9 人管控，指向第六章详表，如列人数汇总须与第六章严格相等）；2) <RUN_DIR>/ch3_resource_plan.json（结构化导出表3.2-1全量机械的name/model/qty/unit_kw/unit_m3min/unit_water_lph/role、compressors数组、welders_kva、pumps含installed_pump_count/duty_pump_count/standby_pump_count/single_pump_flow_m3h/single_stage_rated_head_m/series_stages、max_crew_per_face<=9、total_crew、schedule_start/schedule_end/total_days）。\n【公文净稿与溯源批注要求】正文一律采用十四局项目部正式报审工程技术公文语体，不写任何编制过程自述、资料核对说明、检索证据哈希、英文下划线变量名或未填方括号占位符；取数依据与冲突纠偏说明一律写入句末〖批注｜来源：...｜位置：...｜说明：...〗；所引标准编号与官方书名严格取自 frozen_standards.json。"
    },
    {
      role_id: "plan_author_compliance",
      task: "【写作任务】依据 <RUN_DIR>/chapters/04-process.md、<RUN_DIR>/ch4_craft_decision.json、<RUN_DIR>/upstream_facts.json、<RUN_DIR>/frozen_standards.json 与 <RUN_DIR>/ingest/ch5_8_tech_specs_digest.md（可按需精读 ingest/extracted/ 技术书原件并调用检索知识库核实条款），严格按 14ju-10chapter-authoring-guide.md 无字数上限详实编写一个文件：<RUN_DIR>/chapters/05-guarantee.md（一级标题固定“# 第五章 施工安全保证措施”；5.1 安全保障措施［5.1.1 依据项目实提组织机构文件建立管理机构、5.1.2 按项目实际岗位与部门逐岗展开安全职责、5.1.3 安全生产管理体系、5.1.4 管理制度、5.1.5 检查与控制程序、5.1.6 安全保证措施（劳动保护、施工用电三级剩余电流保护、电气防火与消防A级阻燃/动火隔离/ABC干粉与CO2灭火器、车辆运输、防水防火防汛、辅助作业、照明安全及照度表且区分照明安全电压与动力电压、特种设备、起重吊装、氧气乙炔气瓶间距与回火防止器、有害气体监测及通风降尘含极限浓度表、施工排水、高处作业与脚手架台车、安全施工作业票、机械管理、应急消防物品、人机料法环验证、危大旁站与恶劣天气/监测停工触发条件及本专业专项措施）］；5.2 工期保证措施［准备/组织/管理/技术/设备/物资/后勤7小节］；5.3 文明施工保证措施；5.4 质量保障措施［5.4.1体系+5.4.2措施］；5.5 环境保护和水土保持控制措施［大气/噪声/固废/危废按现行贮存标准防渗暂存联单转移且禁掩埋填埋焚烧/林木植被/生活污水/生产废水100%回用零外排/水土保持8小节］；5.6 季节性施工措施［按实际跨期月份精准选写］）。\n【公文净稿与溯源批注要求】正文一律采用十四局项目部正式报审工程技术公文语体，不写任何编制过程自述、资料核对说明、检索证据哈希、英文下划线变量名或未填方括号占位符；取数依据与冲突纠偏说明一律写入句末〖批注｜来源：...｜位置：...｜说明：...〗；所引标准编号与官方书名严格取自 frozen_standards.json；电力/水电工程不使用“有限空间”术语，严禁出现已淘汰卤代烷灭火器。"
    },
    {
      role_id: "plan_author_itp_emergency",
      task: "【写作任务】依据 <RUN_DIR>/chapters/04-process.md、<RUN_DIR>/ch4_craft_decision.json、<RUN_DIR>/upstream_facts.json、<RUN_DIR>/frozen_standards.json 与 <RUN_DIR>/ingest/ch5_8_tech_specs_digest.md（可按需精读 ingest/extracted/ 原件及人员/防汛/应急台账并调用检索知识库核实条款），严格按 14ju-10chapter-authoring-guide.md 只写三个文件：1) <RUN_DIR>/chapters/06-management.md（一级标题“# 第六章 施工管理及作业人员配备和分工”；6.1 表6.1-1 与表6.1-2 按项目实际机构设置、6.2 表6.2-1 特种作业去重闭合与表6.2-2、6.3 特种作业管理要求）；2) <RUN_DIR>/chapters/07-acceptance.md（一级标题“# 第七章 验收要求”；7.1 按第 4 章实际专业分部/分项聚合设量化检验标准表［主控/一般/允许偏差/频次/依据条号/H·W停检点］、7.2 验收人员及程序［三检制+由施工总承包单位组织危大联合验收与归档清单］）；3) <RUN_DIR>/chapters/08-emergency.md（一级标题“# 第八章 应急处置措施”；8.1目的→8.2组织机构→8.3职责及表8.3-1实名+电话→8.4各事故类型专项预案→8.5紧急处置及表8.5-1→8.6现场救治→8.7定点救治医院及行车路线［禁填政府局办］→8.8应急物资维护及表8.8-1）。\n【公文净稿与溯源批注要求】正文一律采用十四局项目部正式报审工程技术公文语体，不写任何编制过程自述、资料核对说明、检索证据哈希、英文下划线变量名或未填方括号占位符；取数依据与冲突纠偏说明一律写入句末〖批注｜来源：...｜位置：...｜说明：...〗；所引标准编号与官方书名严格取自 frozen_standards.json；电力/水电工程不使用“有限空间”术语，严禁写由建设单位组织危大验收。"
    }
  ]
});
```

---

## 四、Wave 3：跑计算器 → 两席并行回头写《第 1/2 章》||《第 9/10 章》

先用 `ch3_resource_plan.json` + `ch4_craft_decision.json` 组装 `<RUN_DIR>/calcs_input.json` 并运行（**严禁翻读 `verify_plan_calcs.py` 源码！**）：
- `concurrent_workfaces`: 整数
- `cycles`: `{items, schedule_checks}`
- `air`: `{drills_per_face, station_capacity_m3min, required_air_m3min, tools, compressors, source}`
- `water`: `{items, k1_loss, k2_uneven, pipe_velocity_ms, adopted_main_pipe_dn_mm, phase_routing, transfer_tank, source}`
- `power`: `{scope_verified_from_text_table, substation_desc, installed_transformer_kva, cos_phi, k1_motor, k2_weld, k3_indoor, k4_outdoor, welders_kva, indoor_light_kw, outdoor_light_kw, required_ventilation_fan_kw, motors_kw, backup_power: {ventilation_kw, drainage_kw, lighting_kw, other_emergency_kw, margin_factor, generator_rated_kw, anti_backfeed_interlock}, hv_cable, lv_main_cable, lv_branch_cable, source}`
- `ventilation`（地下工程）: `{duct_length_m, min_access_channel_length_m, max_people, k_person, excav_area_m2, blast_charge_kg, smoke_time_min, smoke_throw_m, v_min_ms, diesel_total_kw, site_elevation_m, altitude_flow_factor, leak_rate_per_100m, duct_diameter_m, fan_rated_pressure_pa, installed_fan_sets, fan_config, phase_plan, source}`
- `drainage`: `{normal_inflow_m3d, max_inflow_m3d, design_drain_m3h, phases, source}`（抽排阶段必填：`installed_pump_count`、`duty_pump_count`、`standby_pump_count`、`single_pump_flow_m3h`、`total_duty_pump_flow_m3h`、`single_stage_rated_head_m`、`series_stages`，严格满足 `installed = duty + standby` 与 `total_duty_flow = single_flow × duty`）
- `calc_audit`: `{support_frame_audit, crane_load_chart_audit}`（`support_frame_audit` 优先传入 `line_load_kn_per_m`［及可选 `service_line_load_kn_per_m`］或 `dead_load_kn_per_m` + `live_load_kn_per_m` 分项荷载，计算器按精确量纲恒等式 `1 kN/m ≡ 1 N/mm` 自动换算；`member_profile` 截面参数严格取自现行热轧型钢国家标准值）

```bash
"$PY_BIN" "$PLAN_PKG_ROOT/scripts/verify_plan_calcs.py" --input "<RUN_DIR>/calcs_input.json" --out "<RUN_DIR>/calcs_receipt.json"
```
*(若任一项未通过，须先增配/升级机型或纠偏荷载单位并回写第 3 章重算全绿！)*

```js
await agents.spawn({
  max_concurrency: 2,
  timeout_secs: 900,
  as_of_date: "<YYYY-MM-DD>",
  post_check: "standards_ledger",
  agents: [
    {
      role_id: "plan_drafter_org",
      task: "【写作任务】依据 <RUN_DIR>/upstream_facts.json、<RUN_DIR>/ch4_craft_decision.json、<RUN_DIR>/ch3_resource_plan.json、<RUN_DIR>/calcs_receipt.json、<RUN_DIR>/frozen_standards.json、<RUN_DIR>/figures/manifest.json 及 chapters/03～08.md（可按需精读 ingest/extracted/ 原件核实参建单位/地质/水文/气象并调用检索知识库核验标准），严格按 14ju-10chapter-authoring-guide.md 只写两个文件：1) <RUN_DIR>/chapters/01-overview.md（一级标题“# 第一章 工程概况”；1.1.1 总体工程概况→1.1.2 本部位概况［表1.1.2-1 + 表1.1.2-2 + 多单体桩号图号对应表］→1.2.1 工程地质→1.2.2 工程水文→1.2.3 工程气象［含气象表与正文全年值一致］→1.3 参建单位［纯文本禁画表禁混分包］→1.4 周边环境→1.5 施工总布置［源自第 3 章锁定设备与 calcs_receipt.json，含弃渣场/便道/供风/供水/供电含防反送电/通风/排水按坡向自流或抽排且100%回用零外排/炸药库(仅涉爆)/通讯/加工拌制/营地/洞内三管两线(地下)/照明安全电压/应急逃生］→1.6 质量/安全/纯技术保证条件/整体工期要求→1.7 施工重难点分析→1.8 风险辨识与分级［LEC 评价方法表 + 风险分级管控表，按控后剩余风险取值确保 D<160 且等级名称与 D 区间严格匹配］）；2) <RUN_DIR>/chapters/02-basis.md（一级标题“# 第二章 编制依据及原则”；2.1 编制说明［1段公文判定危大/超危大，如有即将换版标准仅补1句平实执行衔接］→2.2 编制依据［严格4节：2.2.1法律法规/2.2.2现行国行标官方全称/2.2.3合同及批复/2.2.4已提取设计文件与图纸］→2.3 编制原则［5条］→2.4 编制范围［1～2段］）。\n【公文净稿与溯源批注要求】正文一律采用十四局项目部正式报审工程技术公文语体，不写任何编制过程自述、资料核对说明、检索证据哈希、英文下划线变量名或未填方括号占位符；取数依据与图纸差异裁定说明一律写入句末〖批注｜来源：...｜位置：...｜说明：...〗；所引标准编号与官方书名严格取自 frozen_standards.json。"
    },
    {
      role_id: "plan_drafter_mandatory",
      task: "【写作任务】依据 <RUN_DIR>/upstream_facts.json、<RUN_DIR>/ch4_craft_decision.json、<RUN_DIR>/ch3_resource_plan.json、<RUN_DIR>/calcs_receipt.json、<RUN_DIR>/frozen_standards.json 及 chapters/03～08.md（可按需调用检索知识库核实黑体字强条精确原文），严格按 14ju-10chapter-authoring-guide.md 只写两个文件：1) <RUN_DIR>/chapters/09-mandatory.md（一级标题“# 第九章 强制性条文识别及执行”；9.1 职责分工→9.2 强制性条文识别［简洁正式导语 + 表9.2-1：仅收 rag-go 核实现行真强条且对象匹配，一条一行、无推荐性标准、落实章节精确对应第 4～8 章真实小节号］→9.3 工程施工强制性条文执行［9.3.1 表9.3-1 检查人员及电话 + 与表9.2-1 严格 1:1 对应的表9.3-2 检查表（报审阶段“执行情况/检查结论”列统一填“施工过程逐项检查签认”），9.3.2 不符合强条的处置措施］）；2) <RUN_DIR>/chapters/10-drawings-calcs.md（一级标题“# 第十章 计算书及相关施工图纸”；10.1 相关施工图纸及附件清单［施工图纸/进度横道图/证书核验清单/计算书附件合卷索引，未嵌入 PDF/DWG 原件标“[报审合卷附原件]”］→10.2 施工供风、供水、供电、通风及排水计算书［照录 calcs_receipt.json 纯中文说明与公式，与 1.5/3.2 数值 100% 相等］→10.3 临时结构受力及起重吊装安全计算书［采用现行国家热轧型钢标准截面特性、ULS/SLS 与吊装 K≥1.25 复核］）。\n【公文净稿与溯源批注要求】正文一律采用十四局项目部正式报审工程技术公文语体，不写任何编制过程自述、资料核对说明、检索证据哈希、英文下划线变量名或未填方括号占位符；核验与取数依据一律写入句末〖批注｜来源：...｜位置：...｜说明：...〗；所引标准编号与官方书名严格取自 frozen_standards.json；报审阶段表9.3-2 不得预填“签认合格/检查合格”。"
    }
  ]
});
```

---

## 五、Stage 4：红线硬审 + 带图双版 Word 交付

```bash
"$PY_BIN" "$PLAN_PKG_ROOT/scripts/run_redline_audit.py" \
  --chapters-dir "<RUN_DIR>/chapters" \
  --industry "<industry>" \
  --as-of-date "<YYYY-MM-DD>" \
  --strict \
  --out "<RUN_DIR>/redline_audit.json"
```

**排错铁律：严禁打开或 `grep/slice` `run_redline_audit.py` / `verify_standards_and_clauses.py` / `rules/*.json` 源码！** 直接用以下 3 行读取报错并逐条改对应 `.md`（若并行写完后出现孤儿标准提示，直接将该现行标准按官方书名补入 `02-basis.md` 的 `2.2.2` 后重审）：
```js
const ra = JSON.parse(io.read({ path: "<RUN_DIR>/redline_audit.json" }).content);
ra.findings.filter(f => f.severity === "HARD_FAIL").map(f => `[${f.ruleId}] ${f.file}:${f.line} | ${f.match} | ${f.message}`);
```

清零至 `hard_fail_count == 0` 且 `placeholders_count == 0` 后，执行导出（输出十章制完整合册 Word）：
```bash
"$PY_BIN" "$PLAN_PKG_ROOT/scripts/export_annotated_docx.py" \
  --chapters-dir "<RUN_DIR>/chapters" \
  --title "<方案正式全称>" \
  --out "<RUN_DIR>/溯源批注审稿版.docx" \
  --clean-out "<RUN_DIR>/正式报审版.docx" \
  --clean-md-out "<RUN_DIR>/draft.md"
```
