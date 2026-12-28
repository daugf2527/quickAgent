import assert from 'node:assert/strict'
import { spawn, spawnSync } from 'node:child_process'
import { constants, accessSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

const program = 'bin/word-server'
const string = (description) => ({ type: 'string', ...(description ? { description } : {}) })
const integer = (description) => ({ type: 'integer', minimum: 0, description })
const flag = { type: 'boolean', default: false }
const list = items => ({ type: 'array', items })
const object = (properties, required) => ({ type: 'object', properties, ...(required.length ? { required } : {}), additionalProperties: false })
const blockId = { type: 'string', minLength: 1, maxLength: 128 }
const run = object({ text: string(), bold: flag, italic: flag, underline: flag, strike: flag,
  color: { type: 'string', pattern: '^#[0-9a-fA-F]{6}$' }, fontSizePt: { type: 'number', minimum: 1, maximum: 1638, multipleOf: 0.5 }, fontFamily: string() }, ['text'])
const align = { type: 'string', enum: ['left', 'center', 'right', 'justify'], default: 'left' }
const typed = (type, rest, required) => object({ id: blockId, type: { type: 'string', const: type }, ...rest }, ['id', 'type', ...required])
const paragraph = typed('paragraph', { align, runs: list(run) }, ['runs'])
const valign = {
  type: 'string',
  enum: ['top', 'center', 'bottom'],
  default: 'center',
  description: '可选：单元格垂直对齐方式。top=顶部对齐，center=垂直居中（默认，省略时按 center），bottom=底部对齐。对 Word/WPS（.docx）与 Typst PDF 导出均生效；单元格水平对齐由段落 align 决定。'
}
const cell = object({ id: blockId, blocks: { ...list(paragraph), minItems: 1 }, valign }, ['id', 'blocks'])
const row = object({ id: blockId, cells: { ...list(cell), minItems: 1 } }, ['id', 'cells'])
const keepTogether = {
  type: 'boolean',
  description: '可选：表格跨页策略（Typst PDF 生效）。true=整表不跨页，若紧跟表题（如“表1 ...”）则表题与表格绑定在同一页；false=允许表格跨页，跨页时自动在每页重复表头行，同时表题通过 sticky 保持在表格开头所在页；省略该字段则由引擎自动判断（含表头14行以内整表不跨页，超过14行允许跨页并重复表头）。'
}
const blocks = list({ oneOf: [
  paragraph,
  typed('heading', { align, level: { type: 'integer', minimum: 1, maximum: 3 }, runs: list(run) }, ['level', 'runs']),
  typed('list_item', { ordered: { type: 'boolean' }, level: { type: 'integer', minimum: 0, maximum: 8 }, runs: list(run) }, ['ordered', 'level', 'runs']),
  typed('table', { rows: { ...list(row), minItems: 1 }, keepTogether }, ['rows']),
  typed('image', { mediaId: string('引用文档 media 字典中的资源'), widthPx: { type: 'number', exclusiveMinimum: 0 }, heightPx: { type: 'number', exclusiveMinimum: 0 }, alt: string() }, ['mediaId', 'widthPx', 'heightPx', 'alt']),
  typed('page_break', {}, []),
  typed('toc', {
    title: { type: 'string', description: '可选：目录标题，默认“目录”' },
    depth: { type: 'integer', minimum: 1, maximum: 6, description: '可选：目录收录最大标题级别（1–6），默认 3' },
    pageBreakAfter: { type: 'boolean', default: true, description: '可选：目录后是否自动分页，默认 true；传 false 则目录后连续排正文' },
  }, []),
] })
const mm = { type: 'number' }
const page = object({ widthMm: mm, heightMm: mm, marginsMm: object({ top: mm, right: mm, bottom: mm, left: mm }, ['top', 'right', 'bottom', 'left']) }, ['widthMm', 'heightMm', 'marginsMm'])
const document = object({ version: { type: 'integer', const: 1 }, title: string(), page, blocks, media: { type: 'object', additionalProperties: object({ mime: string(), dataBase64: string() }, ['mime', 'dataBase64']) } }, ['version', 'title', 'page', 'blocks', 'media'])
const content = { text: string('与 runs 二选一；采用原先首个文字片段的样式'), runs: list(run) }
const eitherContent = { oneOf: [{ required: ['text'] }, { required: ['runs'] }] }
const pagination = {
  start_index: integer('分页起始索引（从 0 开始）'),
  limit: { type: 'integer', minimum: 1, maximum: 500, default: 50 },
  fragment_offset: integer('仅在上页返回 next_fragment_offset 时，按该字节偏移续读同一项'),
}
const pathSchema = string('工作区内的 .docx 路径，优先使用相对路径')
const tool = (name, description, properties, required = [], constraints = {}) => ({
  name: 'word__' + name, description, program, args: ['--tool'],
  input_schema: { ...object({ path: pathSchema, ...properties }, ['path', ...required]), ...constraints },
})
const command_tools = [
  tool('get_outline', '分页读取 Word 的标题大纲和全篇字数、块数、表格数。', pagination),
  tool('read_blocks', '分页读取 Word 结构化块。超长项返回 fragment.text；按 next_fragment_offset 续读并拼接为 JSON。', { ...pagination, block_ids: list(blockId) }),
  tool('replace_block', '按 ID 替换正文、标题或列表项的文字和样式，保留块的类型。', { block_id: blockId, ...content }, ['block_id'], eitherContent),
  tool('insert_blocks', '在目标块后插入结构化块。未指定 after_block_id 或传入 null 时插在文首。', { after_block_id: { type: ['string', 'null'] }, blocks }, ['blocks']),
  tool('delete_blocks', '按 ID 删除指定块；任意 ID 不存在时不写回。', { block_ids: list(blockId) }, ['block_ids']),
  tool('update_table_cell', '按表格 ID 及零基行列索引，编辑单元格的首个段落。', { table_id: blockId, row: integer('零基行索引'), col: integer('零基列索引'), ...content }, ['table_id', 'row', 'col'], eitherContent),
  tool('search_replace', '字面查找替换（包括表格）。设置 dry_run 只预览命中数量，不写回。', { query: { type: 'string', minLength: 1 }, replacement: string(), case_sensitive: flag, dry_run: flag }, ['query', 'replacement']),
  tool('create_docx', '创建 Word 文件，可传入标题和结构化块，或传入完整 AST。默认不覆盖。', { title: string(), blocks, document, overwrite: flag }),
  {
    name: 'word__insert_image',
    description: '在工作区已有的 .docx 文档中按路径插入本地 PNG/JPEG 图片（无需 base64），自动保持宽高比。字段名为 snake_case。',
    program,
    args: ['--tool'],
    input_schema: {
      type: 'object',
      properties: {
        path: { type: 'string', description: '目标 .docx 工作区相对路径' },
        image_path: { type: 'string', description: '工作区内图片文件相对路径（注意是下划线 snake_case 字段）' },
        after_block_id: { type: ['string', 'null'], description: '插入到指定块之后；为 null 时插入到文首' },
        width_px: { type: 'number', description: '显示宽度像素（48-600，按原图比例缩放高度）' },
        alt: { type: 'string', description: '图片说明文字' },
        align: {
          type: 'string',
          enum: ['left', 'center', 'right'],
          default: 'center',
          description: '图片对齐方式（可选，默认 center 居中；字段名为 align）'
        },
      },
      required: ['path', 'image_path'],
      additionalProperties: false,
    },
  },
  {
    name: 'word__insert_toc',
    description: '在 .docx 文档开头插入一份简洁的目录（静态标题列表）。',
    program,
    args: ['--tool'],
    input_schema: {
      type: 'object',
      properties: {
        path: { type: 'string', description: '目标 .docx 工作区相对路径' },
      },
      required: ['path'],
      additionalProperties: false,
    },
  },
  {
    name: 'word__export_typeset_pdf',
    description: '使用 Typst（默认，快速）或 XeLaTeX(LaTeX) 排版引擎将已有 .docx 或结构化 Document AST 直接排版编译为高保真 PDF。与 word.create_docx 不同，本工具会把 page 中的页眉 headerText、页脚 footerText、页码 showPageNumbers、水印 watermarkText、背景色 backgroundColor 直接渲染进 PDF，并支持 includeToc 生成带真实页码与跳转链接的原生目录。段落行距、首行缩进、段落底纹请通过 document.blockStyles 字典设置。',
    program,
    args: ['--tool'],
    timeout_seconds: 360,
    input_schema: {
      type: 'object',
      properties: {
        path: {
          type: 'string',
          description: '工作区内已有 .docx 文件路径（与 document/blocks 二选一；直接传 path 会把 docx 解析回 AST 再排版）'
        },
        document: {
          type: 'object',
          properties: {
            version: { type: 'integer', const: 1, description: '固定为 1' },
            title: { type: 'string', description: '文档标题' },
            page: {
              type: 'object',
              properties: {
                widthMm: { type: 'number', description: '页宽 mm，A4 纵向 210' },
                heightMm: { type: 'number', description: '页高 mm，A4 纵向 297' },
                marginsMm: {
                  type: 'object',
                  properties: {
                    top: { type: 'number', description: '上边距 mm' },
                    right: { type: 'number', description: '右边距 mm' },
                    bottom: { type: 'number', description: '下边距 mm' },
                    left: { type: 'number', description: '左边距 mm' }
                  },
                  required: ['top', 'right', 'bottom', 'left'],
                  description: '页边距（毫米）',
                  additionalProperties: false
                },
                headerText: { type: 'string', description: '页眉文字（导出 Typst PDF 时直接渲染）' },
                footerText: { type: 'string', description: '页脚文字（与页码一起显示）' },
                showPageNumbers: { type: 'boolean', description: '页脚是否显示页码' },
                watermarkText: { type: 'string', description: '整页斜向水印文字，如 \'内部资料\'' },
                backgroundColor: { type: 'string', description: '页面背景色 #RRGGBB（浅色系如 #F8FAFC）' }
              },
              required: ['widthMm', 'heightMm', 'marginsMm'],
              description: '页面设置 Page',
              additionalProperties: false
            },
            blocks: {
              type: 'array',
              items: {
                type: 'object',
                properties: {
                  id: { type: 'string', description: '全局唯一块 ID，字母数字下划线均可，如 \'p1\'、\'h_sec2\'' },
                  type: {
                    type: 'string',
                    enum: ['heading', 'paragraph', 'list_item', 'table', 'image', 'page_break', 'toc'],
                    description: '块类型：heading/paragraph/list_item/table/image/page_break'
                  },
                  level: {
                    type: 'integer',
                    minimum: 1,
                    maximum: 8,
                    description: 'heading 时 1-4；list_item 时 0-8 缩进层级'
                  },
                  align: {
                    type: 'string',
                    enum: ['left', 'center', 'right', 'justify'],
                    description: '对齐方式：heading/paragraph 支持 left/center/right/justify；image 图片也支持可选 align（left/center/right，不传时 Typst 默认居中）'
                  },
                  runs: {
                    type: 'array',
                    items: {
                      type: 'object',
                      properties: {
                        text: { type: 'string', description: '文字内容' },
                        bold: { type: 'boolean', description: '加粗（仅需要加粗的词句设为 true，普通正文不要设置）' },
                        italic: { type: 'boolean', description: '斜体' },
                        underline: { type: 'boolean', description: '下划线' },
                        strike: { type: 'boolean', description: '删除线' },
                        color: { type: 'string', description: '字体颜色 #RRGGBB' },
                        highlight: { type: 'string', description: '文字背景高亮色 #RRGGBB' },
                        fontSizePt: { type: 'number', description: '字号（磅，半磅步进，如 10.5 或 12）' },
                        fontFamily: { type: 'string', description: '字体名（如 Calibri/SimHei/Times New Roman）' },
                        vertAlign: { type: 'string', enum: ['superscript', 'subscript'] },
                        link: { type: 'string', description: '超链接 URL' }
                      },
                      required: ['text'],
                      description: '文字片段 Run（camelCase 字段）',
                      additionalProperties: false
                    }
                  },
                  ordered: { type: 'boolean', description: 'list_item 是否为有序编号列表' },
                  rows: {
                    type: 'array',
                    description: 'table 专用：表格行数组',
                    items: {
                      type: 'object',
                      properties: {
                        id: { type: 'string', description: '行唯一 ID' },
                        cells: {
                          type: 'array',
                          items: {
                            type: 'object',
                            properties: {
                              id: { type: 'string', description: '单元格唯一 ID' },
                              blocks: {
                                type: 'array',
                                description: '单元格内段落（仅放 type=paragraph 且带独立 id 的块）',
                                items: {
                                  type: 'object',
                                  properties: {
                                    id: { type: 'string', description: '段落唯一 ID' },
                                    type: { type: 'string', enum: ['paragraph'] },
                                    align: { type: 'string', enum: ['left', 'center', 'right', 'justify'] },
                                    runs: {
                                      type: 'array',
                                      items: {
                                        type: 'object',
                                        properties: {
                                          text: { type: 'string', description: '文字内容' },
                                          bold: { type: 'boolean', description: '加粗（仅需要加粗的词句设为 true，普通正文不要设置）' },
                                          italic: { type: 'boolean', description: '斜体' },
                                          underline: { type: 'boolean', description: '下划线' },
                                          strike: { type: 'boolean', description: '删除线' },
                                          color: { type: 'string', description: '字体颜色 #RRGGBB' },
                                          highlight: { type: 'string', description: '文字背景高亮色 #RRGGBB' },
                                          fontSizePt: { type: 'number', description: '字号（磅，半磅步进，如 10.5 或 12）' },
                                          fontFamily: {
                                            type: 'string',
                                            description: '字体名（如 Calibri/SimHei/Times New Roman）'
                                          },
                                          vertAlign: { type: 'string', enum: ['superscript', 'subscript'] },
                                          link: { type: 'string', description: '超链接 URL' }
                                        },
                                        required: ['text'],
                                        description: '文字片段 Run（camelCase 字段）',
                                        additionalProperties: false
                                      }
                                    }
                                  },
                                  required: ['id', 'type', 'runs'],
                                  additionalProperties: false
                                }
                              },
                              shading: { type: 'string', description: '单元格底纹颜色 #RRGGBB（表头建议 #E2E8F0）' },
                              colSpan: { type: 'integer', minimum: 1, description: '横向跨列数，默认 1' },
                              valign: {
                                type: 'string',
                                enum: ['top', 'center', 'bottom'],
                                default: 'center',
                                description: '可选：单元格垂直对齐方式。top=顶部对齐，center=垂直居中（默认，省略时按 center），bottom=底部对齐。对 Word/WPS（.docx）与 Typst PDF 导出均生效；单元格水平对齐由段落 align 决定。'
                              }
                            },
                            required: ['id', 'blocks'],
                            additionalProperties: false
                          }
                        }
                      },
                      required: ['id', 'cells'],
                      additionalProperties: false
                    }
                  },
                  mediaId: { type: 'string', description: 'image 专用：指向顶层 document.media 字典的键名' },
                  widthPx: { type: 'number', description: 'image 专用：图片像素宽度（1px 按 0.75pt 换算）' },
                  heightPx: { type: 'number', description: 'image 专用：图片像素高度（保持原图比例）' },
                  alt: { type: 'string', description: 'image 专用：替代文本说明' },
                  title: { type: 'string', description: '仅 type=toc 时生效：目录标题（默认“目录”）' },
                  depth: { type: 'integer', minimum: 1, maximum: 6, description: '仅 type=toc 时生效：目录最大级别（默认 3）' },
                  pageBreakAfter: { type: 'boolean', default: true, description: '仅 type=toc 时生效：目录后是否分页（默认 true）' }
                },
                required: ['id', 'type'],
                description: '正文块 Block：注意段落行距/首行缩进/段落底纹不在 block 字段里，而是写在顶层 document.blockStyles 字典中',
                additionalProperties: false
              },
              description: '正文块数组，顺序即排版顺序'
            },
            media: {
              type: 'object',
              description: '图片资源字典，键为 mediaId',
              additionalProperties: {
                type: 'object',
                properties: {
                  mime: { type: 'string', enum: ['image/png', 'image/jpeg', 'image/gif'] },
                  dataBase64: { type: 'string', description: '图片完整 base64 字符串（不含 data: 前缀）' }
                },
                required: ['mime', 'dataBase64'],
                additionalProperties: false
              }
            },
            blockStyles: {
              type: 'object',
              description: '段落样式映射字典：键为段落/块的 id，值为该块的样式对象',
              additionalProperties: {
                type: 'object',
                description: '段落样式 BlockStyle',
                properties: {
                  lineSpacing: { type: 'number', description: '行距倍数，如 1.4 或 1.5', minimum: 0.5, maximum: 4.0 },
                  firstLineIndentChars: { type: 'number', description: '首行缩进字符数，正文通常设为 2', minimum: 0, maximum: 16 },
                  firstLineIndentAll: {
                    type: 'boolean',
                    description: '首行缩进是否应用于所有段落：true（默认）=每段首行都缩进（含标题后第一段，中文习惯）；false=西式习惯，标题后第一段不缩进、从第二段起缩进。仅在同时设置了 firstLineIndentChars 时生效。'
                  },
                  indentLevel: { type: 'integer', minimum: 0, maximum: 6, description: '整体左缩进级数' },
                  spaceBeforePt: { type: 'number', description: '段前间距（磅 pt）', minimum: 0 },
                  spaceAfterPt: { type: 'number', description: '段后间距（磅 pt）', minimum: 0 },
                  shading: { type: 'string', description: '段落底纹颜色 #RRGGBB，如 #EFF6FF' },
                  borderLeft: { type: 'string', description: '左边框颜色 #RRGGBB，如 #2563EB' },
                  borderBox: { type: 'string', description: '四周边框颜色 #RRGGBB' },
                  divider: { type: 'boolean', description: '是否显示段落底部分割线' }
                },
                additionalProperties: false
              }
            }
          },
          description: '完整 Document AST 对象',
          required: ['version', 'title', 'page', 'blocks', 'media']
        },
        title: { type: 'string', description: '无 document/path 时的文档标题' },
        blocks: {
          type: 'array',
          items: {
            type: 'object',
            properties: {
              id: { type: 'string', description: '全局唯一块 ID，字母数字下划线均可，如 \'p1\'、\'h_sec2\'' },
              type: {
                type: 'string',
                enum: ['heading', 'paragraph', 'list_item', 'table', 'image', 'page_break', 'toc'],
                description: '块类型：heading/paragraph/list_item/table/image/page_break'
              },
              level: { type: 'integer', minimum: 1, maximum: 8, description: 'heading 时 1-4；list_item 时 0-8 缩进层级' },
              align: {
                type: 'string',
                enum: ['left', 'center', 'right', 'justify'],
                description: '对齐方式：heading/paragraph 支持 left/center/right/justify；image 图片也支持可选 align（left/center/right，不传时 Typst 默认居中）'
              },
              runs: {
                type: 'array',
                items: {
                  type: 'object',
                  properties: {
                    text: { type: 'string', description: '文字内容' },
                    bold: { type: 'boolean', description: '加粗（仅需要加粗的词句设为 true，普通正文不要设置）' },
                    italic: { type: 'boolean', description: '斜体' },
                    underline: { type: 'boolean', description: '下划线' },
                    strike: { type: 'boolean', description: '删除线' },
                    color: { type: 'string', description: '字体颜色 #RRGGBB' },
                    highlight: { type: 'string', description: '文字背景高亮色 #RRGGBB' },
                    fontSizePt: { type: 'number', description: '字号（磅，半磅步进，如 10.5 或 12）' },
                    fontFamily: { type: 'string', description: '字体名（如 Calibri/SimHei/Times New Roman）' },
                    vertAlign: { type: 'string', enum: ['superscript', 'subscript'] },
                    link: { type: 'string', description: '超链接 URL' }
                  },
                  required: ['text'],
                  description: '文字片段 Run（camelCase 字段）',
                  additionalProperties: false
                }
              },
              ordered: { type: 'boolean', description: 'list_item 是否为有序编号列表' },
              rows: {
                type: 'array',
                description: 'table 专用：表格行数组',
                items: {
                  type: 'object',
                  properties: {
                    id: { type: 'string', description: '行唯一 ID' },
                    cells: {
                      type: 'array',
                      items: {
                        type: 'object',
                        properties: {
                          id: { type: 'string', description: '单元格唯一 ID' },
                          blocks: {
                            type: 'array',
                            description: '单元格内段落（仅放 type=paragraph 且带独立 id 的块）',
                            items: {
                              type: 'object',
                              properties: {
                                id: { type: 'string', description: '段落唯一 ID' },
                                type: { type: 'string', enum: ['paragraph'] },
                                align: { type: 'string', enum: ['left', 'center', 'right', 'justify'] },
                                runs: {
                                  type: 'array',
                                  items: {
                                    type: 'object',
                                    properties: {
                                      text: { type: 'string', description: '文字内容' },
                                      bold: { type: 'boolean', description: '加粗（仅需要加粗的词句设为 true，普通正文不要设置）' },
                                      italic: { type: 'boolean', description: '斜体' },
                                      underline: { type: 'boolean', description: '下划线' },
                                      strike: { type: 'boolean', description: '删除线' },
                                      color: { type: 'string', description: '字体颜色 #RRGGBB' },
                                      highlight: { type: 'string', description: '文字背景高亮色 #RRGGBB' },
                                      fontSizePt: { type: 'number', description: '字号（磅，半磅步进，如 10.5 或 12）' },
                                      fontFamily: { type: 'string', description: '字体名（如 Calibri/SimHei/Times New Roman）' },
                                      vertAlign: { type: 'string', enum: ['superscript', 'subscript'] },
                                      link: { type: 'string', description: '超链接 URL' }
                                    },
                                    required: ['text'],
                                    description: '文字片段 Run（camelCase 字段）',
                                    additionalProperties: false
                                  }
                                }
                              },
                              required: ['id', 'type', 'runs'],
                              additionalProperties: false
                            }
                          },
                          shading: { type: 'string', description: '单元格底纹颜色 #RRGGBB（表头建议 #E2E8F0）' },
                          colSpan: { type: 'integer', minimum: 1, description: '横向跨列数，默认 1' },
                          valign: {
                            type: 'string',
                            enum: ['top', 'center', 'bottom'],
                            default: 'center',
                            description: '可选：单元格垂直对齐方式。top=顶部对齐，center=垂直居中（默认，省略时按 center），bottom=底部对齐。对 Word/WPS（.docx）与 Typst PDF 导出均生效；单元格水平对齐由段落 align 决定。'
                          }
                        },
                        required: ['id', 'blocks'],
                        additionalProperties: false
                      }
                    }
                  },
                  required: ['id', 'cells'],
                  additionalProperties: false
                }
              },
              mediaId: { type: 'string', description: 'image 专用：指向顶层 document.media 字典的键名' },
              widthPx: { type: 'number', description: 'image 专用：图片像素宽度（1px 按 0.75pt 换算）' },
              heightPx: { type: 'number', description: 'image 专用：图片像素高度（保持原图比例）' },
              alt: { type: 'string', description: 'image 专用：替代文本说明' },
              title: { type: 'string', description: '仅 type=toc 时生效：目录标题（默认“目录”）' },
              depth: { type: 'integer', minimum: 1, maximum: 6, description: '仅 type=toc 时生效：目录最大级别（默认 3）' },
              pageBreakAfter: { type: 'boolean', default: true, description: '仅 type=toc 时生效：目录后是否分页（默认 true）' }
            },
            required: ['id', 'type'],
            description: '正文块 Block：注意段落行距/首行缩进/段落底纹不在 block 字段里，而是写在顶层 document.blockStyles 字典中',
            additionalProperties: false
          },
          description: '无 document 时直接给正文块数组'
        },
        engine: { type: 'string', enum: ['typst', 'latex', 'both'], default: 'typst' },
        outputPath: { type: 'string', description: '输出 .pdf 工作区相对路径（默认不覆盖）' },
        outputPrefix: { type: 'string', description: 'engine 为 both 时的输出路径前缀' },
        overwrite: { type: 'boolean', description: '是否覆盖已有输出文件，默认 false', default: false },
        profile: {
          type: 'string',
          enum: ['compat', 'pro'],
          default: 'compat',
          description: 'compat 对齐标准网格样式；pro 支持三线表及扩展块'
        },
        includeToc: { type: 'boolean', description: '是否在正文前插入带真实页码的原生目录', default: false },
        style: {
          type: 'object',
          properties: {
            bodyFontSizePt: { type: 'number', description: '正文字号（磅），默认 10.5', default: 10.5 },
            westernFont: { type: 'string', description: '西文字体，默认 Calibri', default: 'Calibri' },
            cjkFont: { type: 'string', description: '中文字体，默认 SimSun', default: 'SimSun' },
            threeLineTables: { type: 'boolean', description: '是否使用三线表样式（compat 默认 false，pro 默认 true）' },
            boldCallouts: { type: 'boolean', description: '是否将带底纹/边框的提示框整段加粗（默认 false，建议 false 只按 run 的 bold 加粗）' }
          },
          description: '全局样式微调（只支持这 5 个键）'
        },
        extraBlocks: {
          type: 'array',
          description: 'pro 模式附加块（code_block/math_block/caption），追加在正文末尾',
          items: { type: 'object' }
        },
        keepSources: { type: 'boolean', description: '是否在 PDF 旁保留 .typ 源码文件', default: true },
        timeoutSeconds: { type: 'integer', default: 120 },
      },
      required: [],
      additionalProperties: true,
    },
  },
]
const manifest = {
  version: 1, id: 'word', library: 'word', title: 'Word 编辑器', enabled_by_default: true, skill: 'SKILL.md',
  pages: [
    { id: 'studio', title: 'Word 编辑器', entry: 'page/index.html', renderer: 'html' },
    { id: 'studio-iced', title: 'Word 编辑器（原生）', entry: 'bin/word-iced', renderer: 'iced' },
  ],
  local_service: { program },
  tools: command_tools.map(t => t.name),
  command_tools,
  attachment_extensions: ["md", "txt", "csv", "png", "jpg", "jpeg", "docx", "pdf"],
}

const root = process.argv[2]
assert.ok(root, 'usage: node manifest.mjs <bundle-directory>')
assert.match(readFileSync(join(root, manifest.skill), 'utf8'), /^---\r?\nname: word\r?\ndescription: \S[^\r\n]*\r?\n---\r?\n/)
const html = readFileSync(join(root, manifest.pages[0].entry), 'utf8')
const stylesheet = html.match(/<link\b[^>]*\brel="stylesheet"[^>]*\bhref="(\.\/assets\/[\w.-]+\.css)"[^>]*>/)?.[1]
const module = html.match(/<script\b[^>]*\btype="module"[^>]*\bsrc="(\.\/assets\/[\w.-]+\.js)"[^>]*>/)?.[1]
assert.ok(stylesheet && module && html.indexOf('rel="stylesheet"') < html.indexOf('</head>'), 'HTML must load separate relative CSS in <head> and relative JavaScript')
for (const asset of [stylesheet, module, 'word.svg']) accessSync(join(root, 'page', asset), constants.R_OK)
const binary = join(root, process.platform === 'win32' ? program + '.exe' : program)
accessSync(binary, process.platform === 'win32' ? constants.R_OK : constants.X_OK)
const probe = spawnSync(binary, ['--tool'], {
  input: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'word-bundle-check' }) + '\n', timeout: 3000, maxBuffer: 200 * 1024,
})
if (probe.error) throw probe.error
assert.equal(probe.status, 0)
assert.equal(probe.stderr.length, 0)
const response = JSON.parse(probe.stdout.toString('utf8'))
assert.equal(response.jsonrpc, '2.0')
assert.equal(response.id, 1)
assert.equal(response.error?.code, -32601)
// Use the same full-address BIND format as the QuickAgent local_service launcher.
const server = spawn(binary, [], { env: { ...process.env, BIND: '127.0.0.1:0', PORT: '0' }, stdio: ['ignore', 'ignore', 'pipe'] })
try {
  const address = await new Promise((resolve, reject) => {
    let log = ''
    const timer = setTimeout(() => reject(new Error('word-server did not start: ' + log)), 5000)
    server.once('error', error => { clearTimeout(timer); reject(error) })
    server.once('exit', code => { clearTimeout(timer); reject(new Error('word-server exited (' + code + '): ' + log)) })
    server.stderr.setEncoding('utf8').on('data', chunk => {
      log += chunk
      const address = log.match(/^word-server listening on (127\.0\.0\.1:\d+)$/m)?.[1]
      if (address) { clearTimeout(timer); resolve(address) }
    })
  })
  const health = await fetch('http://' + address + '/api/health', { signal: AbortSignal.timeout(5000) })
  assert.equal(health.status, 200)
  assert.equal((await health.json()).ok, true)
} finally {
  server.kill()
}
writeFileSync(join(root, 'plugin.json'), JSON.stringify(manifest, null, 2) + '\n', { mode: 0o644 })
console.log('Validated plugin manifest, SKILL frontmatter, HTML/assets, HTTP health, and JSON-RPC entry point')
