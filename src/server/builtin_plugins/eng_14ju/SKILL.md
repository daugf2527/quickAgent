---
name: eng-14ju
description: 十四局工程工具集（命名空间：`十四局工程`）：涵盖新版 rag-go 三维标签知识库检索（`检索知识库`）、知识图谱红线与工法查询（`查询知识图谱`）、DWG/DXF CAD 图纸解析（`解析CAD图纸`）、扫描/矢量 PDF 蓝图识别（`识别扫描蓝图`）、Universal Shield V3 无损审稿批注（`方案合规审稿`），以及两阶段 10 章危大方案编排与本机 LibreOffice 3 轮 TOC 交付（`生成十章方案`）。
---

# 十四局工程工具集使用规范（`十四局工程.*`）

1. **检索知识库（`十四局工程.检索知识库`）**：
   - 检索时必须显式传入 `selected_libraries` 或 `doc_ids`（禁止依赖全局 `ActiveLibrary`），常用库名：`["现行规范库", "红线安全库", "企业工法库", "计算模板库", "项目私有库"]`。
   - 支持 `domain`、`chapter_tags`、`domain_tags`、`norm_status`、`include_superseded`、`project_id`、`tag_value_ids`、`enable_rerank` 等三维生命周期过滤参数，并在响应中透出 `tag_filter_mode`。
   - 支持 `action: "outline"` 直接调用 `GET /api/v1/documents/{doc_id}/outline` 获取文档大纲与标准生命周期元数据，以及 `action: "libraries"` 列出全部知识库。
2. **查询知识图谱（`十四局工程.查询知识图谱`）**：
   - 默认查询 `"红线安全库"`，支持 `"现行规范库"` / `"企业工法库"` / `"红线安全库"`。
   - 直接对接 `RAG_V2_BASE_URL` 的 KG 图谱接口（`/api/v1/kg/tools/{query-graph,search-subjects,subject-entries,search-chunks,find-classes}` 及 `/api/v1/kg/code/{search,class}`），支持单轮多跳图谱检索、红线主体台账查询与源码证据块核验。
3. **解析 CAD 图纸（`十四局工程.解析CAD图纸` / 原生 `maiyulao-cad` MCP）**：
   - 严禁直接把原始 DXF 组码当文本塞入上下文；统一调用 `十四局工程.解析CAD图纸`（纯 Rust 常驻直连 `maiyulao-cad mcp`，零 Python 胶水、共享内存缓存）或直接调用已接入的 `maiyulao-cad` MCP 7 大原语（`cad_inspect` / `cad_query` / `cad_measure` / `cad_render` / `cad_audit` / `cad_diff` / `cad_annotate`）。
   - 单文件与目录模式**始终返回统一结构**：`{"ok": true, "mode": "file"|"directory", "count": N, "drawings": [...]}`；单文件模式同时在顶层保留 `drawing` 与 `title_block`、`design_notes`、`callout_clusters`、`diagram_callouts`、`tables`、`ole_tables`、`dims`、`full_text_preview` 等兼容字段，不会出现 `undefined`。
4. **识别扫描蓝图（`十四局工程.识别扫描蓝图`）**：
   - 驱动 `scan_blueprint_parser.py`，自动完成每页文字密度检测：当 `force_ocr=false`（默认）且页面被判为 `native_text`（内嵌文字充足：`text_chars >= 80` 且 `char_density_per_10k_pt2 >= 1.5`）时，**直接提取原生文字层结构化并跳过切块与 VLM/OCR**（返回 `backend_used: "native_pdf_text_direct"`, `skipped_ocr: true`）。
   - 针对无文本层/低文字密度扫描蓝图或显式 `force_ocr: true` 时，执行多区域高清切块，优先调用百炼 VLM（凭据由环境变量 / `QUICKAGENT_TOKEN_PLAN_CONFIG` 注入，绝不硬编码密钥），并在免外网/超时场景自动切换至内网 `OCR_API_URL`（`10.83.252.2:18071` PaddleOCR VL API `POST /parse`）兜底。
5. **方案合规审稿（`十四局工程.方案合规审稿`）**：
   - **严禁**使用 `office/crates/word-server`（`word.*`）导出、编辑或批注工程施工方案 `.docx`（`word-server` 不支持 `comments.xml` 批注、TOC 目录刷新与合并单元格表格，且已被宿主防呆拦截）。
   - 统一调用 `十四局工程.方案合规审稿`（桥接 `universal_shield_v3.py`），返回结构化缺陷清单（`findings`）、OOXML 四元核验结果（`ooxml_verification`）以及原生批注版 `.docx` 路径（`output_docx`）。
6. **生成十章方案（`十四局工程.生成十章方案`）**：
   - 原生封装 `14ju-excavation-plan/2.1.31` 与 `skills/document-renderer/scripts/delivery.py`：支持 `stage: "phase1"`（1~3 章生成与锁死确认卡）、`"apply_confirm"`（总工改定参数落盘锁定）、`"phase2"`（4~10 章零漂移生成）、`"deliver"`（`review-and-delivery` + 本机无 Docker LibreOffice 3 轮 TOC 刷新 + Shield V3 硬否决门禁）及 `"full"` 全流程闭环。
