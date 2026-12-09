---
name: eng-14ju
description: 十四局水电危大工程特种工具集：桥接 cadpeek-rs 解析 DWG/DXF 图纸、桥接 Universal Shield V3 无损审查并批注施工方案 .docx、桥接新版 rag-go 三维标签检索与文档大纲查询（协同 /kg-plugin）。
---

# 十四局水电工程特种工具使用规范

1. **DWG/DXF 图纸解析（`eng14ju.cadpeek_extract`）**：
   - 严禁直接把原始 DXF 组码当文本塞入上下文；统一调用 `cadpeek_extract`（底层调用 14MB 纯 Rust `cadpeek-rs` + `cadpeek_postprocessor.py`），直接获得清洗后的 `title_block`、`design_notes`、`diagram_callouts`、`tables`、`dims` 与 `full_text_preview`。
2. **施工方案 `.docx` 审查与批注（`eng14ju.shield_v3_review`）**：
   - **严禁**使用 `office/crates/word-server`（`word.*`）导出、编辑或批注工程施工方案 `.docx`（`word-server` 不支持 `comments.xml` 批注、TOC 目录刷新与合并单元格表格，且已被宿主防呆拦截）。
   - 统一调用 `shield_v3_review`（桥接 `universal_shield_v3.py`），返回结构化缺陷清单（`findings`）、OOXML 四元核验结果（`ooxml_verification`）以及原生批注版 `.docx` 路径（`output_docx`）。
3. **新版知识库三维标签检索与大纲查询（`eng14ju.rag_v2_search`）**：
   - 检索时必须显式传入 `selected_libraries` 或 `doc_ids`（禁止依赖全局 `ActiveLibrary`），支持 `domain`、`chapter_tags`、`domain_tags`、`norm_status`、`include_superseded`、`project_id`、`tag_value_ids`、`enable_rerank` 等三维生命周期过滤参数，并在响应中透出 `tag_filter_mode`。
   - 支持 `action: "outline"` 直接调用 `GET /api/v1/documents/{doc_id}/outline` 获取文档大纲与标准生命周期元数据；若需跨文档多跳图谱关系查询，配合 `/kg-plugin` 远程图谱插件协同使用。
