# 贡献指南

感谢你对 ClassIn Downloader 的关注！我们欢迎各种形式的贡献。

## 贡献类型

- Bug 报告：遇到问题请开 Issue 描述复现步骤与环境
- 功能建议：欢迎提 Issue 讨论
- 代码贡献：欢迎提交 PR
- 文档改进：修复错误、补充说明
- 翻译：帮助本地化项目文档

## 开发环境搭建

```bash
# 克隆仓库
git clone https://github.com/2130606191/ClassIn-DL.git
cd ClassIn-DL

# 安装依赖（Rust 版本由 rust-toolchain.toml 自动指定为 1.92.0）
npm install
npm --prefix src/frontend install

# 启动开发模式
npm run tauri:dev
```

## 提交前检查

```bash
npm run check   # 前端类型检查
npm run test    # Rust 单元测试
npm run lint    # Clippy（-D warnings）
npm run fmt     # Rust 格式检查
```

## 提交规范

遵循 [Conventional Commits](https://www.conventionalcommits.org/) 规范：

```text
<type>(<scope>): <subject>

<body>

<footer>
```

**类型 (type)**：
- `feat`: 新功能
- `fix`: 修复 bug
- `docs`: 文档变更
- `style`: 代码格式（不影响功能）
- `refactor`: 重构
- `perf`: 性能优化
- `test`: 测试相关
- `chore`: 构建/工具链相关
- `security`: 安全加固

## 代码风格

- Rust：遵循 `cargo fmt` 与 `cargo clippy --all-targets -- -D warnings`
- 前端：TypeScript 严格模式，通过 `svelte-check`
- 新增核心逻辑请补充对应单元测试

## 行为准则

参与本项目即表示你同意遵守 [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md)。
