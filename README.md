# mai-linux

> **声明 / Notice**：本项目代码、界面与文档主要由 AI 生成与辅助编写，目前处于 Alpha 阶段，仅供学习与测试使用。

Linux 原生 `maimai DX`（`SDEZ` / `SDGA` / `SDGB`）启动器，采用 Rust 无界面后端 + PySide6 Qt Quick（QML）毛玻璃桌面界面。

## 目录结构

- `rust/mai-backend/`：无界面 Rust 后端（`--stdio-rpc` JSON-RPC 供前端调用，也支持 `mai-backend sdez` / `mai-backend sdgb` 无界面 CLI 快捷启动）。
- `ui-qml/`：PySide6 Qt Quick（QML）毛玻璃启动器界面，支持：
  - 底部悬浮启动栏与版本透明 Logo 自动识别（`image/`）；
  - 启动页折叠式「高级启动设置」抽屉；
  - 左侧边栏切页动画；
  - 本地插件系统（`plugins/`，默认不内置，已加入 `.gitignore`）；
  - 本地主题系统（`themes/`，支持自定义壁纸、左上角 Logo、主题色、反向视差与下雪特效，已加入 `.gitignore`）。
- `config.example.toml`：配置文件模板。

## 快速开始

1. **编译 Rust 后端**：
   ```bash
   cargo build --release
   ```

2. **无界面 CLI 快捷启动**：
   ```bash
   ./target/release/mai-backend sdez --monitor 2
   ```

3. **启动 QML 图形界面**（需安装 `PySide6`）：
   ```bash
   python3 ui-qml/main.py
   ```
