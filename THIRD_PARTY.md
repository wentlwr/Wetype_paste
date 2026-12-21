# 第三方组件与声明

## wx-ime-sdk（Apache License 2.0，带修改）

本仓库的协议层和异步客户端位于 `vendor/wx-ime-sdk/`：

| 项 | 内容 |
| --- | --- |
| 上游 | https://github.com/mkdir700/wx-ime-sdk |
| 上游基线提交 | `1ec70393cc9524c6c341cf768f090b0176586f72` |
| 本副本来源 | https://github.com/YuleBest/wetype-clipboard-sync-linux 提交 `d6160d52900bde407ebc457cec525271c668442d` 内嵌的修改版 |
| 位置 | `vendor/wx-ime-sdk/` |
| 许可 | Apache-2.0，全文见 `vendor/wx-ime-sdk/LICENSE` |
| 相对上游的改动 | 见 `vendor/wx-ime-sdk/VENDORED.md`（解绑命令 35、剪贴板版本游标、WebSocket 推送通道等）；本工作区未进一步修改该目录 |

Apache-2.0 是宽松许可，没有传染性。根目录的 MIT 许可证保留原上游桌面前端项目 YuleBest 的版权声明；本工作区新增的 `src/`、`examples/`、`packaging/` 和文档同样按 MIT 分发。`vendor/` 下的代码仍按其 Apache-2.0 条款分发。分发本仓库时请一并保留 `LICENSE`、`THIRD_PARTY.md` 和 `vendor/wx-ime-sdk/LICENSE`。

Cargo 依赖从 crates.io 获取，各自保留其原始许可；本仓库不分发其源码。

## 商标与声明

微信、WeChat、微信输入法（WeType）等名称与商标归腾讯及其关联方所有，此处仅用于说明兼容对象。本项目是非官方实现，与腾讯无关联，未获其授权、赞助或背书。

使用本项目会与官方服务通信，请仅在本人拥有或已获授权的设备与数据上使用。
