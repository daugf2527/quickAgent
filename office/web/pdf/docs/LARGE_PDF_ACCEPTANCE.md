# 大 PDF 本地验收

先在两个终端分别启动后端及生产预览（前端通过 Vite 反代本机 API）：

```sh
npm run backend
```

```sh
npm run build && npm run preview
```

运行以下命令生成可复现的 72 MiB 测试 PDF 并执行本地闸门：

```sh
mkdir -p artifacts/large-pdf
PDF_TEST_FIXTURE="$PWD/artifacts/large-pdf/scan-72mib.pdf" cargo test --locked --manifest-path rust-pdf/Cargo.toml
npm run typecheck && npm test
npm run test:browser && npm run test:browser:large
```

需要本机 Chrome、Poppler 的 `pdfinfo` / `pdftoppm` 和 Linux `/proc`。浏览器报告及截图位于 `artifacts/browser` 和 `artifacts/large-pdf`。测试 PDF 的第 2、3 页各含一个实际 4096×3072 RGB 图像，首屏为轻量封面；首屏数据不能外推到首张就是大型扫描图的文档。内存数字为 50 ms 间隔采集的 Chrome 渲染进程 RSS 总和，包含闲置渲染进程；不是整个浏览器的精确内存峰值。

本地构建通过后可运行 `bash scripts/bundle-quickagent.sh`。桌面端的大文件路径须等 Part A 宿主代理合入后另行验证。
