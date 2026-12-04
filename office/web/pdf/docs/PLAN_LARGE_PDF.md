# PDF 大文件支持改造计划（解除 64 MiB 限制 · 修订版）

> 本计划已吸收源码核对评审意见，修正了 PDF.js 稀疏缓冲、`lopdf 0.38` 内存语义、`split/merge` 保留未固化草稿、以及 `Poppler` 保持 `cap_std` 文件句柄防 TOCTOU 边界等关键细节。

## 1. 问题根因：全链路 6 层卡点盘点

当前“只能打开 64 MiB 以下 PDF”从前端到 QuickAgent 宿主代理再到 `rust-pdf` 引擎存在 **6 层叠加限制**：

| 层级 | 位置 | 现状与瓶颈 |
| --- | --- | --- |
| **L1 前端打开拦截 + 多份整文件拷贝** | `packages/pdf-studio/src/main.ts:209`<br>`packages/pdf-studio/src/pdf-viewer.ts:6` | 硬校验 `file.size > 64 MiB`；打开时 `await file.arrayBuffer()` + `bytes.slice()` + Worker 拷贝 + `History` 留存，导致主线程与内存多倍膨胀。 |
| **L2 前端 JSON + Base64 传输** | `packages/pdf-studio/src/api-client.ts:17-21`<br>`packages/pdf-studio/src/main.ts:219-243` | 导出/合并/拆分将整份 `Uint8Array` 用 `String.fromCharCode` + `btoa` 拼成巨型字符串（体积膨胀 33%），且 `split`/`merge` 先导出一份完整 PDF 再 Base64 二次上传。 |
| **L3 QuickAgent 宿主代理 16 MiB 限制** | `codex-workspace-mcp/src/server/ai_proxy.rs:1238,1250,1282` | `skill_local_api_proxy` 硬写 `to_bytes(..., 16 MiB)`、30s 总超时且整块缓冲响应体；桌面端导出 >12 MiB 的 PDF（Base64 后 >16 MiB）在宿主层就会被拦截。 |
| **L4 `rust-pdf` HTTP 128 MiB + 64 MiB 校验** | `rust-pdf/src/server.rs:55,85-88` | `DefaultBodyLimit::max(128 MiB)` + `decode()` 内校验 `MAX_PDF (64 MiB)`，整份解码后再 `save() -> Vec<u8>` 全内存返回。 |
| **L5 `rust-pdf` 核心 `MAX_PDF` 与重复缓冲** | `rust-pdf/src/lib.rs:14-27`<br>`rust-pdf/src/tool_rpc.rs:82-85,303` | `MAX_PDF = 64 MiB` 硬卡加载与合并；应用层先 `read_to_end` 到 `Vec<u8>` 再给 `lopdf`，写出时又先构造整份输出 `Vec<u8>`。 |
| **L6 `render.rs` 为渲染单页全量加载并复制整文件** | `rust-pdf/src/render.rs:18,36-37` | 渲染单页扫描件前，先 `lopdf::load_mem` 全量解析对象表，再把整个 PDF 字节整份 `fs::write` 到临时文件喂给 `pdftoppm`。 |

---

## 2. 总体架构目标与诚实边界

1. **按需分块阅读（消除前端 64 MiB 硬限与整文件预读）**：
   - 前端对大文件使用 `pdf.js` 原生 `PDFDataRangeTransport` 从 `File/Blob.slice()` 按 256 KiB 按需读取，不再把整份文件先 `arrayBuffer()` 再 `slice()` 拷贝。
   - **边界说明**：`PDF.js` Worker 内部仍会分配与文件等长的稀疏 `Uint8Array`（虚拟地址空间按页延迟提交），因此显著降低首屏读取字节数与物理内存，但不做“恒定低于 100 MB / GB 级秒开”的夸大承诺；验收时以**首屏耗时、实际读取字节数、浏览器峰值内存**三项实测指标为准。
2. **会话式二进制分块上传 + 保留草稿的句柄化导出/拆分/合并**：
   - 引入 `docId` 临时文件句柄 + **8 MiB 二进制分块上传** + 流式 `application/pdf` 响应下载，彻底淘汰大文件 JSON + Base64。
   - **保留当前未固化草稿**：`split` 与 `merge` 后端直接接收当前文档的草稿操作（`pageOps` + `annotations`），一次服务端调用完成“固化 + 拆分/合并”，既不会丢失用户刚做的旋转/重排/中文批注，又省掉原先“先下载完整导出 PDF 再整份重传”的一整轮大文件往返！
3. **依赖前置（Part A 宿主代理优先）**：
   - 先完成 [PLAN_LOCAL_API_STREAMING.md](/home/goodtime/Documents/project/codex-workspace-mcp/docs/PLAN_LOCAL_API_STREAMING.md)（Part A：QuickAgent `skill_local_api_proxy` 双向真流式转发），再完成桌面端大文件联调验收；Part B 自身的本地开发与单元/浏览器测试可同步或紧随推进。
4. **`rust-pdf` 解除 64 MiB 限制 + 消除应用层重复缓冲 + 渲染独立走 Poppler**：
   - 将输入上限改为默认 **512 MiB**、可通过环境变量 `PDF_MAX_BYTES` 配置最高 **2 GiB**（明确定义为输入上限，因为 `lopdf 0.38` 的 `load_from()` 内部仍会 `read_to_end` 并构建完整对象图，编辑仍需承担文件级内存开销；通过消除应用层多余 `Vec<u8>` 拷贝与输出直接流式写盘，显著压低峰值倍数）。
   - 单页视觉渲染（`pdf__render_pages`）**彻底绕过 `lopdf`**，独立使用 Poppler（`pdfinfo` + `pdftoppm`），并且**严格保留 `cap_std` 已校验的文件句柄边界（不回退为把用户路径字符串直接交给 Poppler 重新打开，避免符号链接 TOCTOU 竞态）**。

---

## 3. 分阶段实施路线

### 前置依赖：Part A（QuickAgent 宿主 `codex-workspace-mcp`）
见 `/home/goodtime/Documents/project/codex-workspace-mcp/docs/PLAN_LOCAL_API_STREAMING.md`，完成后 `/agent/skill-packages/pdf/local-api/` 具备双向真流式转发能力与 300s 读空闲超时。

---

### Phase L1：前端按需分块阅读与生命周期清理（`packages/pdf-studio`）

1. **数据源模型重构（`main.ts`）**：
   - 删除 `read()` 中 `file.size > 64 * 1024 * 1024` 拦截；
   - `Source` 改为 `{ pdf: PDFDocumentProxy; blob: Blob; filename: string; docId?: string; uploadedSize?: number }`；
   - 本地打开直接保留原生 `File`（即 `Blob` 引用），不再 `await file.arrayBuffer()`；
   - 切换文档、重置或历史栈淘汰旧 `Source` 时，显式调用 `old.pdf.destroy()` 并异步 `DELETE /api/pdf/uploads/:docId` 释放后端临时文件。
2. **按需分块传输（`pdf-viewer.ts`）**：
   - 小文件（`< 8 MiB`）可走内存 `Uint8Array` 快速路径；
   - 大文件（`>= 8 MiB`）基于 `PDFDataRangeTransport(blob.size, null)` 实现 `BlobRangeTransport`，在 `requestDataRange(begin, end)` 中仅读取 `blob.slice(begin, end).arrayBuffer()` 回填，配置 `rangeChunkSize: 256 * 1024, disableAutoFetch: true, disableStream: true`；
   - 记录实际读取字节计数（便于诊断与测试断言按需读取确实生效，未拉取整份大文件）；
   - 缩略图 `IntersectionObserver` 渲染加上轻量并发限制（最多同时渲染 2 页），防止多页快速滚动时 Worker 积压。

---

### Phase L2：二进制分块上传 + 保留草稿的句柄化 `export` / `split` / `merge`

1. **后端会话临时存储（`rust-pdf/src/server.rs`）**：
   - 服务启动创建独占 `tempfile::TempDir`，维护 `UploadStore`（`docId` -> 临时文件路径、当前大小、最后访问时间；含总磁盘配额上限如 2 GiB + 30 分钟 TTL 惰性清理）；
   - 新增上传端点：
     - `POST /api/pdf/uploads`：创建新临时文件，返回 `{ "docId": "<uuid>" }`；
     - `PUT /api/pdf/uploads/{id}`：接受单块二进制流（前端按 8 MiB 切块，校验 `X-Chunk-Offset` 等于当前文件大小后追加写盘，单块上限 `16 MiB`），累计体积不超过 `max_pdf_bytes()`，返回 `{ "docId", "size" }`；
     - `DELETE /api/pdf/uploads/{id}`：删除对应临时文件并释放配额；
   - **升级业务端点（保留未固化草稿 + 向后兼容旧 Base64 字段）**：
     - `POST /api/pdf/export`：优先接收 `{ docId, pageOps, annotations }`（兼容旧 `{ pdfBase64, ... }`）；
     - `POST /api/pdf/split`：优先接收 **`{ docId, pageOps, annotations, ranges }`**（先应用当前草稿的旋转/重排/批注，再按 `ranges` 提取页；兼容旧 `{ pdfBase64, ranges }`）；
     - `POST /api/pdf/merge`：优先接收 **`{ primary: { docId, pageOps, annotations }, extraDocIds: string[] }`**（先对首份文档应用草稿操作，再依次拼入 `extraDocIds`；兼容旧 `{ filesBase64 }`）；
     - `POST /api/pdf/inspect`：支持 `{ docId }` 或原始二进制流落盘临时文件后检查；
   - **流式输出与自动回收**：所有返回 PDF 的接口统一先将 `lopdf::Document` 直接流式写盘到临时输出文件（`BufWriter<File>`），再通过 `tokio::fs::File` + 流式 Body wrapper 返回 `application/pdf`（附带 `Content-Length`），在流消费完成或连接断开 Drop 时自动删除该临时输出文件。

2. **前端分块上传与草稿直传（`api-client.ts` & `main.ts`）**：
   - `ensureUploaded(source, onProgress)`：复用已缓存的 `source.docId`（若后端因超时清理返回 404 则自动重传），按 8 MiB 分块循环上传并在状态栏提示 `正在上传 42%…`；
   - 导出、拆分、合并统一收集当前草稿的 `pageOps` 与 `appearances`（矢量 + 透明 PNG 外观）直接发给对应接口，**彻底取消 `split`/`merge` 前先整份导出下载再 Base64 二次上传的冗余链路**；
   - 响应统一 `await response.blob()` 直接触发下载或作为新的 `Source.blob`。

---

### Phase L3：`rust-pdf` 核心层与 8 个 AI 工具文件流化 + Poppler 安全零拷贝渲染

1. **可配置输入上限与无冗余拷贝 I/O（`lib.rs`）**：
   - `pub const DEFAULT_MAX_PDF: u64 = 512 * 1024 * 1024;`（512 MiB），`pub const HARD_MAX_PDF: u64 = 2 * 1024 * 1024 * 1024;`（2 GiB）；
   - `pub fn max_pdf_bytes() -> u64`：读取环境变量 `PDF_MAX_BYTES` 并钳位在 `64 MiB ..= HARD_MAX_PDF`；
   - 新增 `load_file(&Path)` / `load_reader<R: Read>(reader, size)`（消除应用层多余 `Vec<u8>` 分配，注意 `lopdf 0.38` 内部仍会整文件读入，文档中诚实标注）与 `save_to_writer<W: Write>(doc, &mut writer)`（输出直接流式落盘，消灭输出端整份 `Vec<u8>` 拷贝）。

2. **AI 工具零应用层双份缓冲（`tool_rpc.rs`）**：
   - `ws.open_pdf(input)` 沿用 `cap_std::fs::Dir` 校验常规文件、拒绝符号链接与穿越、`metadata.len() <= max_pdf_bytes()`，返回已打开的文件句柄直接交给 `load_reader(BufReader::new(file), len)`；
   - `ws.save_pdf` 直接 `save_to_writer(doc, &mut BufWriter::new(tmp_file))` -> `flush` + `sync_all` -> 原子 `rename`/`hard_link`；
   - `pdf__merge` 校验单文件 `<= max_pdf_bytes()` 且总输入 `<= max_pdf_bytes() * 2`，不再硬卡 64 MiB。

3. **单页渲染绕过 `lopdf` 且严守 `cap_std` 句柄安全边界（`render.rs`）**：
   - 新增基于已打开只读文件句柄的渲染入口 `render::pages_from_file(file: &std::fs::File, selected: &[u32], dpi: u32)`（供 `tool_rpc.rs` 从 `cap_std::fs::File::into_std()` 直接传入）：
     - **严禁把用户路径字符串重新交给 Poppler 打开**（防止校验后、Poppler 打开前被替换为符号链接的 TOCTOU 竞态）；
     - 通过把已打开的只读 `std::fs::File` 传给子进程 stdin（`pdfinfo -` / `pdftoppm -` 支持从标准输入读取，或在 Linux 上通过受控只读 fd 如 `/dev/fd/N` 配合 `pre_exec` 清除 `FD_CLOEXEC` 以支持随机 seek——优先验证 `pdfinfo` / `pdftoppm` 对 `/proc/self/fd/<fd>` 或继承 fd 的随机 seek 能力，因为 PDF 交叉引用表在文件尾部，需可 seek fd！）；
     - 校验页数与每页宽高直接解析 `pdfinfo -f <min> -l <max>` 输出，完全不调用 `lopdf`，避免为渲染 1 页扫描件而全量解析几百 MB PDF 对象表；
     - 渲染超时放宽至 60s，保留 32 MiB 单张 PNG 上限与像素总量限制；
     - 保留 `render::pages(pdf: &[u8], ...)` 包装函数（写入私有临时文件后委托 `pages_from_file`）兼容现有测试。

---

### Phase L4：端到端大文件验收与 QuickAgent 随包联调

1. **Rust 自动化验收（`rust-pdf/tests/pdf_engine.rs`）**：
   - 构造真实 **72 MiB** 合法多页 PDF（用不可压缩载荷确保真实体积 >70 MiB），验证：
     - 8 个 stdio 工具（保持 `cwd = plugin_root` 与 `workspace_root` 分离）在 72 MiB PDF 上全部通过；
     - `pdf__render_pages` 在 72 MiB PDF 上通过句柄直喂 Poppler 成功渲染 PNG，且符号链接攻击用例仍 100% 被拒；
     - HTTP 分块上传（8 MiB/块）-> 带旋转/重排/中文 PNG 批注的 `export` / `split` / `merge` 全部通过，**验证拆分与合并后的输出均保留了旋转、页序与中文批注像素**，且 `DELETE` 与流结束后临时目录无残留文件；
     - 超过 `PDF_MAX_BYTES` 时优雅报错。
2. **Playwright 浏览器验收（含大文件实测）**：
   - 既有 `scripts/browser-smoke.mjs` 全绿；
   - 新增 72 MiB（及可选更大扫描 PDF 基准）浏览器验证：记录**首屏渲染耗时、实际 `BlobRangeTransport` 读取字节数、导出/拆分/合并后保留旋转+重排+中文批注重导入验证、以及浏览器内存快照**，全程 0 报错、0 失败请求、0 外网请求。
3. **QuickAgent 桌面端实装联调**：
   - 运行 `bash scripts/bundle-quickagent.sh` 更新 `codex-workspace-mcp/bundled_plugins/pdf/`；
   - 在已合入 Part A 流式代理的 QuickAgent 桌面端，实测通过 `/agent/skill-packages/pdf/local-api/` 完成 **72 MiB PDF 的打开、批注、旋转、导出、重导入与临时文件回收**。
