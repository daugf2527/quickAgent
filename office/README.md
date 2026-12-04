# QuickAgent Office & Workbench Modules (`office/`)

本目录整合了原先分散在 4 个独立仓库（`docx-editor-engine`、`excel-editor-engine`、`pdf-editor-engine`、`pptx-editor-engine`）中的全部办公与数据工作台模块，形成单一仓库内的统一 Rust Workspace 与 Web 前端目录。

## 目录结构

```text
office/
├── Cargo.toml                  # 统一 Rust Workspace（共享依赖与 target/ 编译缓存）
├── Cargo.lock                  # 锁定全部 12 个原生 Rust crate 依赖
├── crates/
│   ├── quickagent-iced-sdk/    # 原生 Iced Studio 共享 SDK（由原先 4 份重复代码合并为唯一一份）
│   ├── word-server/            # Word (.docx) 读写引擎 + local-api + JSON-RPC 工具服务
│   ├── word-iced/              # Word 原生 Iced 工作台
│   ├── markdown-iced/          # Markdown 原生 Iced 工作台
│   ├── excel-server/           # Excel (.xlsx) 读写引擎 + local-api + JSON-RPC 工具服务
│   ├── excel-iced/             # Excel 原生 Iced 工作台
│   ├── db-server/              # SQLite/MySQL/Postgres 引擎（desktop-iced 内嵌数据库工作台亦复用它）
│   ├── db-iced/                # 数据库原生 Iced 工作台
│   ├── pdf-server/             # PDF 检查/文本提取/批注/转换服务
│   ├── pdf-iced/               # PDF 原生 Iced 工作台
│   ├── ppt-font-server/        # PPT 本地系统字体服务
│   └── ppt-iced/               # PPT 原生 Iced 工作台
└── web/
    ├── docx/                   # Word / Markdown Web 前端、SKILL.md 与 plugin.json 生成脚本
    ├── excel/                  # Excel / DB Web 前端、SKILL.md 与 plugin.json 生成脚本
    ├── pdf/                    # PDF Web 前端、SKILL.md 与 plugin.json 生成脚本
    └── ppt/                    # PPT Rspack Web 前端 + rust-engine (WASM)
```

## 常用命令

### 运行全部 Office Rust 测试
```bash
cargo test --manifest-path office/Cargo.toml --workspace
```

### 一次性编译全部 11 个原生服务端与 Iced Studio 二进制
```bash
cargo build --release --manifest-path office/Cargo.toml --bins
```

### 打包到 `bundled_plugins/`
- **Linux / macOS**：
  ```bash
  ./scripts/bundle-all-plugins.sh
  # 仅重编 Rust 二进制并更新 bundled_plugins/*/bin/：
  ./scripts/bundle-all-plugins.sh --rust-only
  # 仅构建指定模块：
  ./scripts/bundle-all-plugins.sh --only word,markdown
  ```
- **Windows (PowerShell)**：
  ```powershell
  .\scripts\bundle-all-plugins.ps1
  # 仅重编 Rust 二进制：
  .\scripts\bundle-all-plugins.ps1 -RustOnly
  # 仅构建指定模块：
  .\scripts\bundle-all-plugins.ps1 -Only word,markdown
  ```
