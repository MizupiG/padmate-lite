# 致谢与来源 / Credits

## 原作者 / Original author

**Cui Yuxuan** · GitHub [@wdcyxxycdw](https://github.com/wdcyxxycdw)

- 原项目：**[padmate](https://github.com/wdcyxxycdw/padmate)**
- 下载站：<https://padmate.download>
- 许可证：[MIT](LICENSE.padmate)，`Copyright (c) 2026 padmate contributors`

**真心感谢原作者创作了 padmate，并把它以 MIT 许可证开源。**

padmate lite 的界面、图标、交互方式、映射模型和配置格式都直接来自 padmate。原作者把 Windows 上手柄映射到键盘的体验、漂亮的界面和大量容易被忽略的细节都做好了；这个项目只是在他的成果之上，尝试用 Rust 做一个更轻的运行时。没有 padmate，就没有 padmate lite。希望每个看到这个项目的人，也去看看原版并给原作者一个 Star：

**<https://github.com/wdcyxxycdw/padmate>**

原版 padmate 功能更完整，支持脚本、宏、更多手柄类型和多手柄等；如果你需要这些能力，请优先使用原版。padmate lite 是一个非官方、社区爱好者维护的独立衍生项目，与原作者没有隶属或背书关系。

## 本项目具体使用了什么

| 来源 | 在 padmate lite 中的用途 | 许可 |
|---|---|---|
| padmate 原版界面（上游 `app/` 源码） | `app/` 保存了来自上游的前端源码快照，并在其上修改了界面（例如呼出轮盘快捷键、命名、设置项调整、移除日志/更新入口等）；`padmate-rs/ui/` 是由此得到的构建产物，由 Rust 宿主通过 WebView2 加载 | MIT |
| padmate 的原版图标 | `padmate-rs/assets/padmate.ico` 是在原版图标上改色而来（蓝紫渐变圆底 + 白色手柄），原图标的权利归原项目 | MIT |
| padmate 的配置与数据格式 | 兼容 `%APPDATA%\padmate` 数据目录、`profile.json`、`config.json`、`state.json`、`radial.json` 等，方便继续使用已有配置 | MIT |
| padmate 的设计与交互 | 映射模型、功能键/层/轮盘交互、径向菜单、界面布局与视觉语言 | MIT |
| padmate 上游界面源码快照 | 上游 padmate `main` 分支（2026-12，发布版本 v1.2.0）的 `app/` 源码；本仓库在此基础上做了 padmate lite 的改动 | MIT |

上游原始许可证全文保存在 [`LICENSE.padmate`](LICENSE.padmate)。padmate lite 新增与修改的部分同样以 MIT 许可证发布；完整声明见 [`LICENSE`](LICENSE)。

## 其他开源组件

padmate lite 的运行时依赖包括（详见 `padmate-rs/Cargo.lock`）：

- [`wry`](https://github.com/tauri-apps/wry)（WebView2 宿主）
- [`windows-sys`](https://github.com/microsoft/windows-rs)
- [`serde`](https://serde.rs/) / [`serde_json`](https://github.com/serde-rs/json)
- 构建/打包辅助：`resedit`（写入图标与版本信息）、NSIS 3.10、WebView2Loader（Microsoft）

界面源码中的依赖见 `app/package.json`。各组件分别遵循其各自的许可证。

## 开发协助 / Development assistance

- **DeepSeek Harness**（AI 编码助手）：协助实现 Rust 运行时与修复问题，整理中英文文档，并协助完成测试和发布。
- **MizupiG**：项目维护者，负责需求、测试与发布。

DeepSeek Harness 是 AI 编码助手，没有 GitHub 账号，因此不会出现在 GitHub 自动统计的 Contributors 列表里；它在 [README 的 Contributors 部分](README.md#contributors--贡献者) 以文字形式致谢。

## 再次感谢

谢谢 Cui Yuxuan，也谢谢所有为 padmate 提交代码、文档、翻译、问题反馈和设计建议的贡献者。你们让一个“把闲置手柄变成生产力工具”的想法变得完整而好用。

---

## In English

**Cui Yuxuan ([@wdcyxxycdw](https://github.com/wdcyxxycdw)) created [padmate](https://github.com/wdcyxxycdw/padmate)** — the project that padmate lite is built upon. The original renderer interface, icon, mapping model, interaction design, and configuration/data formats all come from padmate. Thank you for making it and releasing it under the MIT license.

padmate lite is an unofficial community derivative and is not affiliated with or endorsed by the original author. The upstream project is the more complete and widely compatible one; please support it at **<https://github.com/wdcyxxycdw/padmate>**.
