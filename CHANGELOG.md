# 更新日志 (Changelog)

所有重要变更都将记录在此文件中。格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.0.0/)。

## [2.1.0] - 2026-12-26

### 安全

- 收紧 Tauri CSP：生产环境移除 `script-src` 的 `unsafe-inline`/`unsafe-eval`，新增独立 `devCsp`
- 移除未使用的 `tauri-plugin-shell`、`tauri-plugin-dialog`、`hyper` 等依赖，减少攻击面
- 下载链接强制校验 `http`/`https` 协议与合法 URL
- `open_folder` 打开前校验路径存在且为目录
- 文件名清理新增 Windows 保留设备名（`CON`/`NUL`/`COM1` 等）处理与多字节安全截断
- 日志不再记录可能包含令牌的完整 URL；移除对敏感配置路径的硬编码

### 修复

- 修复 HTTP 下载对已存在文件使用只读 `File::open` 导致写入失败的问题
- 修复断点续传不更新已下载偏移、服务器忽略 Range 返回 200 时重复拼接内容的问题
- 修复 HLS 分片全部已存在时进度计数死循环、分片失败被静默吞掉导致输出损坏的问题
- 修复 HLS 相对地址解析（使用标准 URL 解析，支持 `..`、查询串、端口）、UTF-8 BOM、主播放列表码率选择
- 修复暂停/恢复按钮无效的问题（下载循环现在会响应暂停/取消）
- 修复 `start_downloads` 阻塞命令直到任务结束的问题，改为后台调度并立即返回
- 修复剪贴板监听停止后无法重新启动的问题
- 修复日志轮转时直接清空日志且测试串扰的问题，改为按 2MB 轮转到 `.old`
- 修复前端重复日志 key 报错、重复计数、`initialize_tool` 不存在命令、列宽/线程设置未持久化等问题
- 修复 ClassIn JSON 中 `Url`/`FileName` 字段未正确解析、链接重复的问题

### 变更

- 重构 Rust 后端模块：引入 `DownloadReporter` 事件抽象，支持无 Tauri 运行时测试下载核心
- 重构 Svelte 前端：拆分 `lib/` 与 `components/`，统一状态枚举与类型定义，全局样式独立为 `app.css`
- 新增设置读取规范化（并发数/线程数钳制、主题白名单），设置与续传元数据采用原子写入
- 日志接入 `log::Log` 实现，前端可实时查看运行日志
- 仓库清理：删除过期的 WPF/Iced 迁移与审计文档，重写 README、CONTRIBUTING、SECURITY
- CI 修复：升级 Rust 1.92、构建前端后再编译 Tauri、补齐 Linux 系统依赖、收敛工作流权限
- 单元测试扩充至 95+，覆盖解析去重、HLS 主列表/加密流/BOM、HTTP 续传/Range 回退、日志轮转等

## [2.0.0]

- 迁移至 Tauri 2 + Svelte 5 架构

## [1.0.0]

- 初始版本：剪贴板解析、多线程下载、断点续传、图形界面
