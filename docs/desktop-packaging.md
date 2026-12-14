# 桌面端打包

在对应的操作系统和 CPU 架构上检出最新代码后执行。脚本默认读取根目录 Cargo.toml 的版本号，并将结果写入 dist/。构建会占用较多空间，入口会检查磁盘至少有 20 GiB 可用空间。

## macOS

安装 Xcode Command Line Tools 和 Rust，然后运行：

```bash
./package.sh
```

生成 `dist/QuickAgent-版本-macOS-架构.dmg`。DMG 包含 QuickAgent.app 和 Applications 快捷方式。默认包未经 Apple 签名和公证，分发给其他用户时可能被 Gatekeeper 拦截。设置 `MACOS_CODESIGN_IDENTITY` 可以签名应用，公证仍需另行完成。Apple Silicon 和 Intel 需分别在对应架构环境构建。

## Windows

在 Windows x64 安装 Rust MSVC 工具链、Visual Studio C++ Build Tools 和 Inno Setup 6。双击 `package.cmd` 或在 PowerShell 中运行：

```powershell
.\package.cmd
```

生成 `dist\QuickAgent-Setup-版本-x64.exe` 和便携 ZIP。可以运行 `package.cmd -InstallDeps` 使用 winget 安装依赖。安装包默认未签名。

## Linux

安装 Rust 和项目所需的图形开发依赖，运行：

```bash
./package.sh
```

生成适合当前架构的便携 tar.gz。如果安装了 `dpkg-deb`，还会生成 Debian/Ubuntu 的 deb 安装包。

## 可选配置

- macOS / Linux 设置 `VERSION` 和 `OUT_DIR` 可覆盖版本与输出目录。Windows 使用 `package.cmd -Version 0.2.1 -OutDir C:\输出目录`。
- macOS / Linux 使用 `--internal-daily-report`、`--smart-search` 开启可选组件。Windows 对应 `-InternalDailyReport`、`-IncludeSmartSearch`。
- 仓库的 `bundled_plugins/` 是生成目录。打包脚本会复制其中已有的 Office 插件资源，同时构建 Office 服务。若目录尚未生成，包内不会包含这些插件的页面和清单，脚本会给出提示。需要这些插件时，先在对应系统运行 `scripts/bundle-all-plugins.sh` 或 `scripts/bundle-all-plugins.ps1`，再打包。这些脚本需要 Node.js、npm、wasm-pack 等构建依赖，并会更新生成目录。
- 每次更新代码后重新执行打包入口。重复运行会覆盖同名安装包，构建失败时应以进程退出状态和日志为准。
