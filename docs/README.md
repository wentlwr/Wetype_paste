# 文档索引

`wetype-paste` 是 Linux、macOS、Windows 上的跨平台剪贴板文本同步工具，支持微信输入法配对（模式 A）和局域网手机网页桥接（模式 B）。

| 文档 | 内容 |
| --- | --- |
| [../README.md](../README.md) | 项目总览、快速开始、命令参考、模式 B 说明、故障排查与开发测试 |
| [USER-GUIDE.md](USER-GUIDE.md) | 详细用户手册：安装与手动自启动、两种模式的完整操作、安全模型、更新卸载与排障 |
| [cross-platform-design.md](cross-platform-design.md) | 跨平台化（Linux / macOS / Windows）的架构、CLI、构建、发布、测试和风险设计 |
| [protocol.md](protocol.md) | 微信输入法剪贴板同步协议：传输、加密、业务封装、剪贴板消息格式 |
| [cmd-table.md](cmd-table.md) | 剪贴板业务命令表（cmdId 4814）、配对码时序与功能开关 |
| [reverse-notes.md](reverse-notes.md) | APK 逆向过程：模块划分、证据位置、与开源实现的交叉验证 |

`protocol.md`、`cmd-table.md`、`reverse-notes.md` 记录的是官方 4.0.0 版本 APK 的分析结论及 2026-10-12 的线上实测结果；官方协议可能随版本变化，结论请以实测为准。`cross-platform-design.md` 和 `USER-GUIDE.md` 描述本项目 v0.3 的跨平台设计与使用方式；CLI 行为以 `src/main.rs --help`、安装与卸载行为以 `packaging/` 下的脚本为准。

当前版本：v0.3.0。许可证见 [../LICENSE](../LICENSE)，第三方组件声明见 [../THIRD_PARTY.md](../THIRD_PARTY.md)。
