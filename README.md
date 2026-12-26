# ClassIn 视频下载工具

[![Build](https://github.com/2130606191/ClassIn-DL/actions/workflows/build.yml/badge.svg)](https://github.com/2130606191/ClassIn-DL/actions/workflows/build.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)
[![Rust](https://img.shields.io/badge/Rust-1.92%2B-orange.svg)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-2.x-blue.svg)](https://tauri.app/)

基于 **Rust + Tauri 2 + Svelte 5** 的 ClassIn 课程视频解析下载工具。支持从剪贴板自动解析课程请求、HTTP 断点续传、HLS（M3U8）分片并发下载、暂停/恢复/取消以及任务进度实时显示。

## 功能特性

- **智能解析**：支持 ClassIn 课程 JSON（`Playset`/`Url`/`FileName` 等字段）与纯文本链接，自动去重并保留顺序
- **剪贴板监听**：后台轮询剪贴板，检测到视频内容时自动解析（500ms 间隔，内容变化才触发）
- **HTTP 断点续传**：Range 请求续传，正确处理服务器忽略 Range 返回 200 的情况，避免文件损坏
- **HLS 下载**：支持主播放列表自动选择最高码率、分片并发下载与断点续传、临时文件原子替换、加密流检测
- **任务控制**：支持单任务/全部取消、暂停与恢复，失败自动指数退避重试
- **安全加固**：严格 CSP（生产环境禁止 `unsafe-eval`/`unsafe-inline` 脚本）、文件名清洗（防路径穿越与 Windows 保留设备名）、URL 协议校验、打开目录前校验路径
- **设置持久化**：列宽、并发数、线程数、下载目录自动保存，配置读取时自动规范化
- **日志系统**：同时输出到 stderr 与按大小轮转的日志文件，前端展示最近 500 行
- **跨平台**：支持 Windows、macOS、Linux

## 环境要求

- [Rust](https://www.rust-lang.org/tools/install) 1.92+（仓库根目录的 `rust-toolchain.toml` 已固定为 1.92.0）
- [Node.js](https://nodejs.org/) 20.19+ 或 22.12+（Vite 8 要求）
- 对应平台的 [Tauri 2 系统依赖](https://tauri.app/start/prerequisites/)（Linux 需 `libwebkit2gtk-4.1-dev` 等）

## 快速开始

```bash
# 安装根目录（Tauri CLI）与前端依赖
npm install
npm --prefix src/frontend install

# 开发模式（启动 Vite 与 Tauri 窗口）
npm run tauri:dev

# 仅构建前端
npm run build

# 生产构建（生成安装包）
npm run tauri:build
```

## 质量检查

```bash
# 前端类型检查
npm run check

# Rust 单元测试
npm run test

# Rust Clippy（警告视为错误）
npm run lint

# Rust 格式检查
npm run fmt
```

## 使用方法

1. 在 ClassIn 课程中复制课程请求内容（Ctrl+C）
2. 在应用中点击「2. 解析剪贴板中的请求头」，或直接复制后等待剪贴板监听自动解析
3. 解析成功后，视频列表会显示在界面中
4. 可调整最大同时下载数量、最大下载线程数并选择下载目录
5. 点击「3. 下载全部视频」开始下载，可对单个任务暂停、继续、取消或删除
6. 下载完成后，点击「4. 打开下载目录」查看文件

## 技术栈

| 层级 | 技术 |
|------|------|
| 桌面框架 | Tauri 2 |
| 后端 | Rust（Tokio + reqwest + rustls） |
| 前端 | Svelte 5 + TypeScript + Vite |
| 包管理 | Cargo / npm |

## 项目结构

```text
ClassIn-DL/
├── src-tauri/                 # Rust 后端
│   ├── src/
│   │   ├── main.rs            # 应用入口与 Tauri 命令
│   │   ├── models.rs          # 数据模型、设置结构、文件名/路径处理
│   │   ├── parser.rs          # JSON/文本视频链接解析
│   │   ├── m3u8.rs            # HLS 播放列表解析
│   │   ├── downloader.rs      # HTTP/HLS 下载引擎与任务管理
│   │   ├── clipboard.rs       # 剪贴板读写与后台监听
│   │   ├── logger.rs          # 文件日志与轮转
│   │   └── settings.rs        # 设置持久化
│   ├── Cargo.toml
│   └── tauri.conf.json
├── src/frontend/              # Svelte 前端
│   └── src/
│       ├── App.svelte         # 应用状态与流程编排
│       ├── app.css            # 全局样式
│       ├── lib/               # 类型、IPC 封装、格式化工具
│       └── components/        # Sidebar / VideoTable / LogPanel / StatusBar / ContextMenu
├── .github/                   # CI 与 Issue 模板
├── rust-toolchain.toml        # 固定 Rust 工具链版本
├── CHANGELOG.md
└── README.md
```

## 安全说明

- 下载链接仅允许 `http` / `https` 协议
- 视频文件名会清理非法字符、路径分隔符、控制字符与 Windows 保留设备名，并限制长度
- 日志与设置写入采用原子替换，避免部分写入
- 生产环境 CSP 禁止内联脚本与 `eval`；开发环境使用单独的 `devCsp`
- 下载目录打开前会校验路径存在且为目录

## 许可证

本项目采用 [MIT License](LICENSE) 开源协议。
