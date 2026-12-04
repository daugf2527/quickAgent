---
name: word
description: 通过结构化工具读取、编辑和创建工作区中的 Word .docx 文档。
---

# Word 文档协作

- 使用工作区相对路径指定 `.docx`。禁止访问工作区以外的路径。
- 先用 `word__get_outline` 查看标题、大致内容规模和表格数，再用 `word__read_blocks` 读取具体块及稳定 ID。
- 普通分页使用 `next_index` 作为下一次的 `start_index`，并保持 `block_ids` 的内容与顺序不变。若返回 `fragment`，拼接各页 `fragment.text`，用 `next_fragment_offset` 作下一次的 `fragment_offset`；最后将拼接结果解析为一个 JSON 项。读下一项时把 `fragment_offset` 归零。
- 替换段落用 `word__replace_block`；表格更新用 `word__update_table_cell`，行、列从 0 开始。`text` 与 `runs` 只能提供一种；需要保留或指定复杂样式时传入 `runs`。
- `word__insert_blocks` 用 `after_block_id: null` 在文首插入；新增块、行、单元格和段落都要有唯一 ID。删除前先核对 `word__delete_blocks` 的目标 ID。
- 批量替换先用 `word__search_replace` 并设置 `dry_run: true` 预览匹配数量，核对后再写回。
- 用 `word__create_docx` 创建文档。默认不覆盖现有文件；仅经确认才设置 `overwrite: true`。

浏览器中的未导出修改不在工作区文件里；先导出并把文件放入工作区，再通过工具继续编辑。
