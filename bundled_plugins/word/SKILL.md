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
- 生成高保真 PDF（Typst / LaTeX 排版引擎）用 `word__export_typeset_pdf`（JS 库方法 `word.export_typeset_pdf` / `word.promises.export_typeset_pdf`）：
  - `engine`: `"typst"`（默认，快、单遍出 PDF）/ `"latex"`（XeLaTeX，公式与学术排版强）/ `"both"`（一次产出两份，文件名加 `.typst.pdf` / `.latex.pdf` 后缀）。
  - 内容源：传 `path`（已有 `.docx`）或 `document` / `blocks`（直接传 AST，不经过 OOXML 往返）；输出用 `outputPath` 或 `outputPrefix`，默认不覆盖，确认覆盖时传 `overwrite: true`。
  - `profile: "compat"`（默认，严格按原版 AST 元素排版）/ `"pro"`（三线表、代码块高亮、数学公式等增强排版，扩展块放 `extraBlocks`）。
  - `includeToc: true` 生成带真实页码与可点击跳转的目录；`style` 可调 `bodyFontSizePt`（默认 10.5）、`westernFont`（默认 Calibri）、`cjkFont`（默认 SimSun）。
  - 注意：原版 `word__create_docx` 写出的 `.docx` 目前只落地页面尺寸和页边距，`headerText`/`footerText`/`showPageNumbers`/`watermarkText`/`backgroundColor` 只在 AST 中记录而不写入 OOXML 页面；本工具会把这些页面属性直接渲染进 PDF。输出 PDF 可用 `pdf__inspect` / `pdf__render_pages` 验收。

- **`Document` AST 精确字段格式（务必严格按此结构传参，切勿在块字段或 `style` 中猜测额外键）**：
  - 顶层字段：`version: 1`, `title: 字符串`, `page: {...}`, `blocks: [...]`, `media: {...}`, `blockStyles: {...}`。
  - **`blockStyles` 是 `document` 顶层的字典，键为块的 `id`，值为段落样式对象**！不在 block 内、也不在工具参数 `style` 内。支持键：`lineSpacing`(倍数如 1.45)、`firstLineIndentChars`(首行缩进字符数如 2)、`firstLineIndentAll`(可选，默认 true 表示所有段落含标题后第一段都缩进；传 false 则标题后第一段不缩进)、`indentLevel`(左缩进级数 0-6)、`spaceBeforePt`、`spaceAfterPt`、`shading`(底纹 `#RRGGBB`)、`borderLeft`(左边框颜色)、`borderBox`(四边框颜色)、`divider`(bool 分割线)。
  - `Block` 类型（`type` 字段值）：`heading`(`level` 1-4, `align`, `runs`)、`paragraph`(`align` left/center/right/justify, `runs`)、`list_item`(`ordered` bool, `level` 0-8, `runs`)、`table`(`rows` 含 `id` 与 `cells`；每个 `cell` 含 `id`、`blocks`(只能放 paragraph，且段落也要有全局唯一 id)、可选 `shading` 与 `colSpan`、可选 `keepTogether` bool 控制表格跨页)、`image`(`mediaId`, `widthPx`, `heightPx`, `alt`；图片内容放顶层 `media[mediaId] = {"mime":"image/png","dataBase64":"完整base64"}`)、`page_break`(`id`)。
  - `Run` 字段：`text`, `bold`, `italic`, `underline`, `strike`, `color`(`#RRGGBB`), `highlight`, `fontSizePt`(半磅步进如 12), `fontFamily`, `vertAlign`(`superscript`/`subscript`), `link`。
  - 工具参数 `style` **只支持**这 5 个键：`bodyFontSizePt`(默认10.5)、`westernFont`(默认Calibri)、`cjkFont`(默认SimSun)、`threeLineTables`(bool)、`boldCallouts`(bool，默认false)。不支持其他键。
  - 一个完整可抄的最小 `document` AST 示例已保存在工作区 `word_ast_example.json`（如果存在），也可以直接按下例组装：
    ```json
    {"version":1,"title":"示例","page":{"widthMm":210,"heightMm":297,"marginsMm":{"top":25.4,"right":25.4,"bottom":25.4,"left":25.4},"headerText":"页眉","footerText":"页脚","showPageNumbers":true,"watermarkText":"内部资料"},"blocks":[{"id":"p1","type":"paragraph","align":"justify","runs":[{"text":"核心结论：","bold":true},{"text":"正文内容"}]}],"media":{},"blockStyles":{"p1":{"lineSpacing":1.4,"shading":"#EFF6FF","borderLeft":"#2563EB"}}}
    ```
  - **高效直出建议（少步数、不试探）**：核对材料数字后直接生成正式 `report.docx`，不要先创建临时测试 docx/PDF 去试探样式、页眉或目录效果。正文按章节合并成 3–6 次中等大小的 JS 调用完成（每次可写入一整个章节的多个块；避免单次几万字符的超长调用，也避免每次只 push 一两个块刷几十个小步）。图片直接用 `word__insert_image` 传本地 `image_path` 插入（不要转 base64 拼进 JS）。文件生成后用 `word__export_typeset_pdf` 一次导出 `report.pdf` 并核对页数即可交付。
  - 目录：用 Typst 导出且传 `includeToc: true` 时会自动生成带页码的原生目录，此时正文 blocks 里不要再手写目录段落；若已手写目录段落则传 `includeToc: false`。

- 附件与插图补充（标准能力）：
  - 当用户在消息中附带 `.md` / `.txt` / `.csv` 等材料文件时，可用 `host.read_attachment`（工具名 `read_attachment`）读取附件正文内容；超大文本可分页 `char_offset` 续读。
  - `word__insert_image`（JS 调用 `word.insert_image`）：向已生成的 `.docx` 插入工作区图片（参数：`path` 为 docx 路径，`image_path` 为图片相对路径，`after_block_id` 指定插入位置，`width_px` 宽度建议 420–480，`alt` 图注）。注意该工具参数为 `snake_case`（下划线命名）。
  - `word__insert_toc`（JS 调用 `word.insert_toc`）：向 `.docx` 文首插入简洁目录。参数仅 `path`。

- 表格跨页控制（`word__export_typeset_pdf` 用 Typst 时生效）：表格块可选 `"keepTogether": true/false`。`true` 整表不跨页并与“表…”表题绑定；`false` 允许跨页并自动重复表头、表题不孤立；不传默认 14 行以内不跨页、超过 14 行跨页并重复表头。

- 表格单元格垂直对齐 `valign`：单元格（`cell`）支持可选字段 `"valign": "top" | "center" | "bottom"`（顶对齐 / 垂直居中 / 底对齐，省略时默认 `"center"` 垂直居中）。该参数在 Word `.docx`（WPS/Word 打开）和 `word__export_typeset_pdf` 导出的 Typst PDF 中都会生效并写入 OOXML `<w:vAlign>`；单元格内段落的 `align` 只控制水平对齐，垂直对齐统一用 `valign` 指定。

- 目录块与位置由你自行决定：在 `blocks` 数组里放置 `{"id":"toc1","type":"toc"}` 块，即可把目录渲染在该块的精确位置（例如放在标题/封面信息段落之后、第一章标题之前，模型自己判断目录放在哪里最合适）。可选字段：`title`（目录标题，默认“目录”）、`depth`（收录最大标题级别 1–6，默认 `3`）、`pageBreakAfter`（目录后是否自动分页，默认 `true`，传 `false` 则目录后紧接正文）。该块会随 `word__create_docx` 写入 `.docx`（`de:toc` 标记），之后用 `word__export_typeset_pdf` 传 `path` 导出 PDF 时也会按原位置渲染。若 `blocks` 中已含 `toc` 块，同时传 `includeToc: true` 不会重复生成目录；若未放 `toc` 块而传 `includeToc: true`，仍按旧行为在文档开头插入目录。放了 `toc` 块就不要再用 `word__insert_toc`，避免双目录。

- Word 与 PDF 同源一致约定：当你已经用 `word__create_docx` 把文档写入某个 `.docx`（例如 `report.docx`）后，调用 `word__export_typeset_pdf` 导出对应的正式 PDF 时请传 `path` 指向这个已落盘的 `.docx`（如 `path: "report.docx"`），让 Word 与 PDF 来自同一份最终文档；不要先落盘 `.docx` 后又在另一次调用里传一份内联 `document` AST 去生成同名 `report.pdf`（两份 AST 若有差异会导致 Word 和 PDF 内容或分页不一致）。若需修改，先更新 `.docx`，再从该 `path` 重新导出 PDF；做对照测试时请使用其他测试文件名，不要覆盖正式 `report.pdf`。

浏览器中的未导出修改不在工作区文件里；先导出并把文件放入工作区，再通过工具继续编辑。
