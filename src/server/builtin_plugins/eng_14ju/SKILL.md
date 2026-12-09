---
name: eng-14ju
description: 十四局水电危大工程全栈特种工具集：DWG/DXF 图纸解析（cadpeek-rs）、扫描蓝图多切块 VLM/内网 PaddleOCR VL 抽取（scan_blueprint_extract）、Universal Shield V3 无损审稿批注（shield_v3_review）、新版 rag-go 三维标签检索（rag_v2_search）与知识图谱查询（rag_v2_kg_query）、以及两阶段 10 章危大方案编排与本机 LibreOffice 3 轮 TOC 交付（plan_build_and_deliver）。
---

# 十四局水电工程特种工具使用规范

1. **DWG/DXF 图纸解析（`eng14ju.cadpeek_extract`）**：
   - 严禁直接把原始 DXF 组码当文本塞入上下文；统一调用 `cadpeek_extract`（底层调用 14MB 纯 Rust `cadpeek-rs` + `cadpeek_postprocessor.py`），直接获得清洗后的 `title_block`、`design_notes`、`diagram_callouts`、`tables`、`dims` 与 `full_text_preview`。
2. **扫描/矢量化 PDF 工程蓝图解析（`eng14ju.scan_blueprint_extract`）**：
   - 针对无文本层或纯扫描 PDF 施工蓝图，调用 `scan_blueprint_extract`（驱动 `scan_blueprint_parser.py`），自动完成页面密度检测与多区域高清切块，优先调用百炼 VLM（凭据由环境变量 / `QUICKAGENT_TOKEN_PLAN_CONFIG` 注入，绝不硬编码密钥），并在免外网/超时场景自动切换至内网 `OCR_API_URL`（`10.83.252.2:18071` PaddleOCR VL API `POST /parse`）兜底，返回结构化图名、图号、洞室尺寸、支护参数、工程量表与原文。
3. **施工方案 `.docx` 审查与批注（`eng14ju.shield_v3_review`）**：
   - **严禁**使用 `office/crates/word-server`（`word.*`）导出、编辑或批注工程施工方案 `.docx`（`word-server` 不支持 `comments.xml` 批注、TOC 目录刷新与合并单元格表格，且已被宿主防呆拦截）。
   - 统一调用 `shield_v3_review`（桥接 `universal_shield_v3.py`），返回结构化缺陷清单（`findings`）、OOXML 四元核验结果（`ooxml_verification`）以及原生批注版 `.docx` 路径（`output_docx`）。
4. **新版知识库三维标签检索与大纲查询（`eng14ju.rag_v2_search`）**：
   - 检索时必须显式传入 `selected_libraries` 或 `doc_ids`（禁止依赖全局 `ActiveLibrary`），支持 `domain`、`chapter_tags`、`domain_tags`、`norm_status`、`include_superseded`、`project_id`、`tag_value_ids`、`enable_rerank` 等三维生命周期过滤参数，并在响应中透出 `tag_filter_mode`。
   - 支持 `action: "outline"` 直接调用 `GET /api/v1/documents/{doc_id}/outline` 获取文档大纲与标准生命周期元数据。
5. **知识图谱红线与工法查询（`eng14ju.rag_v2_kg_query`）**：
   - 直接对接 `RAG_V2_BASE_URL`（`8082`）的 KG 图谱接口（`/api/v1/kg/tools/{query-graph,search-subjects,subject-entries,search-chunks,find-classes}` 及 `/api/v1/kg/code/{search,class}`），支持单轮多跳图谱检索、红线主体台账查询与源码证据块核验。
6. **两阶段 10 章危大方案编排与交付（`eng14ju.plan_build_and_deliver`）**：
   - 原生封装 `14ju-excavation-plan/2.1.31` 与 `skills/document-renderer/scripts/delivery.py`：支持 `stage: "phase1"`（1~3 章生成与锁死确认卡）、`"apply_confirm"`（总工改定参数落盘锁定）、`"phase2"`（4~10 章零漂移生成）、`"deliver"`（`review-and-delivery` + 本机无 Docker LibreOffice 3 轮 TOC 刷新 + Shield V3 硬否决门禁）及 `"full"` 全流程闭环。
