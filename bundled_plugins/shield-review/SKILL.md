---
name: shield-review
description: 危大工程施工方案 Shield V3 自动审稿工作台：红线拦截、规范核验、原生 OOXML 批注导出与 ONLYOFFICE 在线预览。
---

# 方案审稿（盾）

面向水电、地下洞室、深竖井、露天边坡/基坑与地面高支模等危大工程施工方案（`.docx`）的独立原生审稿插件。

## 核心能力

1. **三层审稿引擎（Universal Shield V3）**
   - 纯 `lxml` 高速文档结构解析与工种自动路由；
   - **L1 确定性工程规则**：红线否决、废止标准核查、LEC 算术核验、深竖井爬梯禁令、自绘图号拦截等；
   - **L2 章节全覆盖并发深审**：按自然章节分块深审跨章矛盾、量级/算术错误与缺项；
   - **L3 原生 OOXML 批注注入与四元闭环校验**：零破坏目录、样式与合并单元格，直接生成标准 `word/comments.xml` 批注气泡。
2. **原生批注 Word 导出**
   - 审稿完成后一键下载带 Word 原生批注气泡的 `*_专家审稿版.docx`。
3. **ONLYOFFICE 在线批注预览**
   - 配置 `ONLYOFFICE_DOCUMENT_SERVER_URL` 与 `ONLYOFFICE_PUBLIC_BASE_URL`（如启用 JWT 校验则同时配置 `ONLYOFFICE_JWT_SECRET`）后，可在审稿台内直接调用 ONLYOFFICE Document Server 在线预览批注文档。
4. **人工风格原生修订模式（Track Changes：`<w:del>`/`<w:ins>`）**
   - 脚本路径：`v5-autonomous-engine/scripts/docx_track_changes.py <src.docx> <dst.docx> <revisions.json>`；
   - 按词/字符级最小 diff 生成 `<w:del>` 删除线与 `<w:ins>` 插入下划线（绝不整段抹重写），同步挂原生批注气泡解释规范依据，并开启 `word/settings.xml` 的 `<w:trackRevisions/>`；
   - 导出后在 **Microsoft Word / WPS / ONLYOFFICE** 中可直接逐条点击 **✅ 接受修订 / ❌ 拒绝修订**；内置接受全部/拒绝全部自检，且保留目录、表格、页眉页脚与原格式。
