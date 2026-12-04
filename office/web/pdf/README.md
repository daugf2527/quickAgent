# PDF Studio · 阅读与批注

离线 PDF 阅读、文本检索、批注与页面编排工作台，也可作为 QuickAgent 随包插件。编辑后的矢量与文本不重栅格化。中文和便签通过随包 Noto Sans SC 字体生成 2× 透明 PNG 外观，再嵌入 PDF。

## 本地运行

需要 Node.js 22.12+、npm、Rust 和 Cargo。AI 逐页视觉工具需要 PATH 中的 Poppler `pdftoppm`，Debian/Ubuntu 可安装 `poppler-utils`。浏览器验收默认使用已安装的 Google Chrome。

```sh
npm ci
npm run backend          # 终端 1，默认 127.0.0.1:8082
npm run dev              # 终端 2，默认 127.0.0.1:5173
```

生产预览：`npm run build` 后执行 `npm run preview`，在 `http://127.0.0.1:4282/` 打开。PDF.js、Worker、CMap、WASM、标准字体与批注字体均随包发布。`BIND=127.0.0.1:8089` 可指定完整监听地址；端口变更时用 `PDF_API_TARGET` 设置 Vite 代理目标。

## 验证与打包

```sh
cargo test --locked --manifest-path rust-pdf/Cargo.toml
npm run typecheck
npm test
npm run build
npm run test:browser     # 启动 API 和生产预览后运行
./scripts/bundle-quickagent.sh
```

浏览器报告、四张截图和测试导出的 PDF 保存在 `artifacts/browser/`。打包脚本默认写入 `/home/goodtime/Documents/project/codex-workspace-mcp/bundled_plugins/pdf`；可用 `QUICKAGENT_BUNDLED_PLUGINS_DIR` 指定其他父目录。脚本安装前检查清单、独立样式表、本地资源以及发布二进制的 HTTP、全部 8 个 stdio 工具和 PNG 输出。

## 接口边界

- 工作区内的工具文件建议使用相对路径。默认不覆盖；读页和搜索用 `next_page`、`next_char_offset` 续读。
- 旋转为相对角度；编排列出的原页顺序就是输出顺序。HTTP 导出批注页码按编排后的顺序计数，坐标仍是原页的 PDF 用户坐标。
- 固化批注在 PDF 内可显示，不会在重导入时还原成可编辑批注。加密 PDF 不支持服务端编辑；扫描件没有文字层时不会做 OCR，可调用 `pdf__render_pages`。
- PHP 或云服务不是运行依赖；独立 HTTP 工作台读入单份 PDF 上限 64 MiB，而 QuickAgent 当前宿主代理请求体上限为 16 MiB（含 Base64 与批注外观）。合并以第一份 PDF 为目录和元数据来源。

架构与闸门见 [PLAN.md](docs/PLAN.md)，AI 工具用法见 [SKILL.md](scripts/quickagent/SKILL.md)。
