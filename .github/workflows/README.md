# 自动发布

推送到 `main`（包括合并 PR）后，在 [Actions → Release](https://github.com/wentlwr/Wetype_paste/actions/workflows/release.yml) 查看进度。每次推送按最后一个提交发布一次。连续推送会排队，不需要手动打标签。PR 在合并前只运行 CI。

- 自动发布从仓库最高的稳定版本标签递增补丁号，如 `v0.4.1` → `v0.4.2`。要切换到更高的基础版本，同时更新 `Cargo.toml`、`Cargo.lock` 和 Android 的 `versionName` 即可。
- 所有运行器使用同一提交和同一份版本文件。Android 的 `versionCode` 为源文件中的值加 Release 工作流运行编号。工作流不会把版本文件提交回 `main`。
- CI、桌面构建、APK 正式签名与证书校验全部通过后，工作流才会创建指向该提交的标签，发布 5 个桌面压缩包、2 个 APK 和 `SHA256SUMS.txt`。请保留 `packaging/` 中的打包、安装和服务文件。
- 临时故障可在原运行中选择 **Re-run failed jobs**。已经公开的版本不会被覆盖。手动推送 `v*` 标签或从 **Run workflow** 选择已有标签时，版本须与该提交的桌面和 Android 基础版本一致。
- Android 签名依赖仓库的四个 Actions Secrets 和证书指纹变量，名称及迁移步骤见[项目说明](../../README.md#android-正式发布)。CI 仅使用临时测试密钥。请将正式密钥库和恢复口令分开保存，不要提交到仓库。
