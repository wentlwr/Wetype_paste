# WeType Paste

把电脑和手机变成一对剪贴板：在电脑上 `Ctrl+C`，拿起手机就能粘贴；在手机上复制一段话，回到电脑也能直接粘贴。

电脑端支持 **Windows、macOS、Linux**，手机端支持 **Android**。不需要双方都安装微信输入法：可以电脑配合 Android 应用使用，也可以只用电脑 + 手机浏览器，在同一 Wi-Fi 下收发剪贴板文字。多个设备彼此可以形成一个设备组，设备组之间共享剪贴板，一个设备复制，其余设备都能直接粘贴

![四种设备、两种连接方式总览](assets/overview.svg)

> **它只同步文字。** 图片、文件、富文本格式不会传过去。
>
> 请只在自己的设备或信任的设备间使用。剪贴板里可能临时出现密码、验证码、地址等私密内容，配对前先确认对方设备是你的。

---

## 1. 先选一种玩法

| 方式 | 你需要什么 | 怎么连 | 适合谁 |
| --- | --- | --- | --- |
| **模式 A：设备组配对** | 电脑装 `wetype-paste`；手机装 Android 应用，**或**手机用微信输入法（二选一即可） | 输入 6 位配对码，之后自动双向同步 | 想长期使用、希望离开家也能同步（两端都需要联网） |
| **模式 B：手机网页桥接** | 只装电脑端；手机用自带浏览器 | 手机扫二维码打开电脑开的网页，同一 Wi-Fi 下收发文字 | 不想在手机装应用、不想弄 LSPosed，或临时用一下 |

两种方式可以同时开着，互不冲突。

按你的情况这样选：

- **电脑 + Android 手机，两边都没装微信输入法**：电脑端 + Android 应用，用模式 A。已经整合进本项目的 Android 应用会自行处理收发，不需要额外装微信输入法。
- **电脑装本项目，手机用微信输入法**：用模式 A，和微信输入法的跨设备剪贴板互通。
- **电脑用微信输入法，手机用 Android 应用**：同样用模式 A。
- **不想装 Android 应用，或手机不是 Android**：用模式 B，手机浏览器打开局域网网页即可。
- **Android 手机愿意折腾、想锁屏后也自动同步**：Android 应用 + 模式 A；应用需要 LSPosed。只想简单用，优先模式 B。

---

## 2. 下载与准备

前往 [Releases 最新版本](https://github.com/wentlwr/Wetype_paste/releases/latest) 下载对应文件。一般按电脑系统选择：

| 电脑系统 | 下载文件（`x.y.z` 是版本号） |
| --- | --- |
| Windows 10/11（64 位） | `wetype-paste-x.y.z-windows-x86_64.zip` |
| macOS（Intel 芯片） | `wetype-paste-x.y.z-macos-x86_64.tar.gz` |
| macOS（Apple M 系列芯片） | `wetype-paste-x.y.z-macos-aarch64.tar.gz` |
| Linux（常见 x86_64） | `wetype-paste-x.y.z-linux-x86_64.tar.gz` |
| Linux（ARM64） | `wetype-paste-x.y.z-linux-aarch64.tar.gz` |
| Android 手机（ARM64 / 64 位） | `wetype-paste-x.y.z-android-arm64-v8a.apk` |
| Android 手机（Universal 通用包，含 64 位与 32 位 ARM） | `wetype-paste-x.y.z-android-universal.apk` |

压缩包里已经包含安装脚本、运行程序和说明；下载页的 `SHA256SUMS.txt` 可用来核对文件是否完整。

**系统要求**

- Windows：Windows 10/11，64 位。
- macOS：Intel 或 Apple Silicon。
- Linux：64 位或 ARM64，图形桌面环境（X11 或 Wayland）；命令行的剪贴板读写需要 `wl-clipboard`（Wayland）或 `xclip` / `xsel`（X11）。
- Android 应用：Android 10 及以上、ARM 手机（近年的 64 位手机用 `...-android-arm64-v8a.apk`，不确定或 32 位老设备用 `...-android-universal.apk`），且安装了可用的 [LSPosed](https://github.com/LSPosed/LSPosed)。应用目前使用调试签名，适合自用与测试。

> 只使用模式 B 时，Android 手机不需要安装 APK、不需要 LSPosed，也不需要 root。

---

## 3. 安装电脑端

安装脚本只把程序放到你的用户目录，并注册登录后自启动，不需要管理员权限。

### Windows

解压下载的 `.zip`，在解压后的文件夹里打开 PowerShell：

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

脚本会：

- 复制程序到 `%LOCALAPPDATA%\Programs\wetype-paste`；
- 注册登录自启动；
- 尝试给专用网络添加 TCP `17321` 的防火墙入站规则（用于模式 B，失败时会提示但可继续）；
- 启动后台服务。

如果 Windows 弹出防火墙询问，允许“专用网络”即可，手机才能访问模式 B 的网页。

### macOS / Linux

解压后，在文件夹里执行：

```bash
bash install.sh
```

- macOS：程序安装到 `~/.local/bin`，并创建 LaunchAgent 开机自启。
- Linux：程序安装到 `~/.local/bin`，并创建 systemd 用户服务开机自启。
- Linux 如果缺少剪贴板工具，先安装：

```bash
# Ubuntu / Debian（X11）
sudo apt install xclip
# Ubuntu / Debian（Wayland）
sudo apt install wl-clipboard
# Fedora
sudo dnf install wl-clipboard
# Arch
sudo pacman -S wl-clipboard
```

> 不需要手机网页功能时，可以在安装时加 `--no-bridge` 关闭它（只限制电脑端监听，不影响模式 A）。想以后重新开启，重新运行安装脚本去掉该参数即可。

### 确认装好了

打开一个新终端，执行：

```bash
wetype-paste status
```

能看到本机身份、配对状态和手机桥接状态，就装好了。后台服务已经自动启动，不需要每次手动运行。

---

## 4. 把手机加进来

### 方式 A：设备组配对（Android 应用或微信输入法）

先确认电脑上的后台服务正在运行（`wetype-paste status` 会告诉你）。然后在电脑和手机中**任选一端生成 6 位配对码**，在另一端输入并确认即可。

![模式 A 三步配对](assets/pairing.svg)

**做法 1：电脑出码，手机加入**

1. 在电脑终端运行：

   ```bash
   wetype-paste code
   ```

   终端会显示一个 6 位数字（例如 `248 615`）。
2. 打开 Android 应用，在“6 位配对码”输入框填入这 6 个数字，点 **加入**。如果手机用的是微信输入法，就在微信输入法的配对入口输入这个码。
3. 回到电脑终端，按提示输入 `y` 确认配对。终端显示配对成功后，两端就开始同步了。

**做法 2：手机出码，电脑加入**

1. 在 Android 应用里点 **生成配对码**（或在微信输入法里生成配对码），记住手机上的 6 位数字。
2. 在电脑终端运行：

   ```bash
   wetype-paste pair 123456
   ```

   把 `123456` 换成手机显示的号码。
3. 在手机端弹出的确认提示里确认。Android 应用会显示待配对请求，点确认即可。

配对成功后检查一下：

```bash
wetype-paste devices
wetype-paste sync-now
```

`devices` 会列出电脑和已经绑定的设备；`sync-now` 会立即拉取一次最新剪贴板。之后正常复制粘贴，稍等几秒即可传过去。

需要注意：

- **配对码约 60 秒内有效**。超时了就在同一端重新生成。
- **同一时间只生成一个配对码**。输错了或过期了，重新生成即可。
- 和微信输入法互通时，手机和电脑的微信输入法需要处于登录且开启跨设备剪贴板功能的状态；本项目不要求注册或登录微信账号。
- 配对需要两端都能联网。模式 A 的文字会经过微信输入法所对应的服务；如果介意云端传输，改用模式 B。

### 方式 B：手机浏览器网页桥接（不装 App）

手机和电脑连**同一个 Wi-Fi / 局域网**，电脑端保持运行。然后：

![模式 B 网页桥接](assets/web-bridge.svg)

1. 在电脑终端运行：

   ```bash
   wetype-paste phone
   ```

   终端会打印一个 `https://电脑局域网IP:17321/...` 的一次性链接，并显示二维码。
2. 用手机相机或浏览器扫码，打开这个网页。也可以手动把地址输入手机浏览器。
3. 第一次打开自签 HTTPS 证书时，浏览器会提示“不安全 / 证书不受信任”。确认地址确实是你家电脑的局域网 IP，再选择“高级 → 继续访问”即可。只在你信任的家庭网络里这样做。
4. 在网页里确认电脑名称并加入。加入后可以：
   - 查看电脑当前剪贴板文字，点“复制”拿到手机上；
   - 在输入框里输入文字，点“发送”，电脑剪贴板就会收到。

管理桥接：

```bash
wetype-paste phone       # 查看当前网页链接和二维码
wetype-paste phones      # 查看已经加入的手机
wetype-paste phones revoke <ID>  # 让某台手机的访问失效
wetype-paste phone --rotate-token # 生成新的加入链接（旧链接作废）
```

小提示：

- 一次性加入链接约 5 分钟有效；已经加入的手机之后可以直接打开地址使用。
- 如果手机打不开，先确认手机和电脑在同一个 Wi-Fi，且没有开启“访客网络 / AP 隔离”；再看电脑防火墙是否允许 TCP `17321`（Windows 安装脚本会自动尝试添加）。
- 默认使用自签 HTTPS，仅适合局域网。不要把这个端口映射到公网。调试时可以用 `wetype-paste phone --no-tls`，但此时是明文 HTTP，不要在不信任的网络环境使用。
- 默认端口 `17321` 被占用时，可以编辑状态目录里的 `bridge.json` 修改监听端口（先 `wetype-paste stop`，改完 `wetype-paste restart`）；手机链接里的端口也会随之变化。

---

## 5. 日常使用

配对或加入后基本不需要再操作：

1. 在电脑复制一段文字；
2. 手机上打开任意输入框粘贴；
3. 手机上复制一段文字，回到电脑直接粘贴。

Android 应用可以保持后台运行；如果锁屏一段时间后不工作了，到系统设置里把“WeType Paste”的电池策略设为“不限制”，并允许后台运行。后台常驻时通知栏会显示一条“剪贴板同步”通知，这是正常现象。

### 常用命令速查

| 命令 | 作用 |
| --- | --- |
| `wetype-paste status` | 查看运行、配对、剪贴板和网页桥接状态 |
| `wetype-paste code` | 电脑生成配对码，等手机输入并确认 |
| `wetype-paste pair <六位码>` | 提交手机或微信输入法显示的配对码 |
| `wetype-paste devices` | 列出本机和已配对设备 |
| `wetype-paste unbind --peer <UIN>` | 解绑某台设备（可按提示加 `--yes` 跳过确认） |
| `wetype-paste sync-now` | 立刻同步一次远端剪贴板 |
| `wetype-paste phone` | 查看模式 B 的手机网页链接与二维码 |
| `wetype-paste phones` | 查看加入网页桥接的手机；`phones revoke <ID>` 可吊销 |
| `wetype-paste logs` | 显示后台日志文件的位置 |
| `wetype-paste restart` / `stop` | 重启或停止后台服务 |
| `wetype-paste version` | 查看版本 |

更多选项可以用 `wetype-paste --help` 查看。常用的小调整：

| 场景 | 做法 |
| --- | --- |
| 换了网络，想换一个设备显示名称 | 在首次配对前运行 `wetype-paste --name "我的电脑" ...`，名称只在首次创建身份时生效 |
| 修改轮询速度 | `wetype-paste run --interval 400 --poll-interval 1` 前台运行测试；后台参数修改请编辑自启动配置 |
| 启动时把当前剪贴板也发出去 | 前台运行：`wetype-paste run --send-current` |
| 完全不想开手机网页桥接 | 安装时加 `--no-bridge`；或从自启动服务参数里去掉桥接 |
| 只想临时试一下，不注册自启动 | `bash install.sh --no-start`（Windows：`install.ps1 -NoStart`），之后手动运行 `wetype-paste run` |

---

## 6. 数据放在哪、怎么更新和卸载

### 文件位置

| 内容 | Windows | Linux | macOS |
| --- | --- | --- | --- |
| 程序 | `%LOCALAPPDATA%\Programs\wetype-paste` | `~/.local/bin` | `~/.local/bin` |
| 身份、配对、日志等状态 | `%LOCALAPPDATA%\wetype-paste` | `~/.local/state/wetype-paste` | `~/Library/Application Support/wetype-paste` |
| 开机自启 | 注册表 `HKCU\...\Run` | systemd 用户服务 | LaunchAgent |

Android 应用的身份和配对信息保存在 App 自己的私有存储里，系统备份或卸载数据请自行留意。

### 更新

1. 下载新版本压缩包并解压。
2. 重新运行 `install.ps1` / `bash install.sh`。
3. 程序会原地替换，**原有的身份、配对、日志和网页桥接数据不会被删除**。

### 卸载

- **Windows**：解压目录里执行 `powershell -ExecutionPolicy Bypass -File .\uninstall.ps1`。
- **macOS / Linux**：解压目录里执行 `bash uninstall.sh`。

默认只移除程序和自启动，保留状态目录。请看清脚本提示，再决定是否加 `--purge` 等参数清理状态和日志。Android 在系统里正常卸载应用即可。

---

## 7. 常见问题

**需要安装微信输入法吗？**  
不需要。只要电脑端 + Android 应用就能用模式 A；完全不想装手机应用就用模式 B。

**一定要 LSPosed 吗？**  
只有 Android 应用走模式 A 需要。LSPosed 用来让应用在后台读取系统剪贴板，安装步骤见下节。不装 LSPosed 也能用模式 B。

**能同步图片、文件或带格式的 Word 内容吗？**  
不能，只同步纯文本。单条文本在 Android 端最大 `256 KiB`；超长内容请拆开或改用文件传输工具。

**`wetype-paste: command not found` 怎么办？**  
重开一个终端；确认 `~/.local/bin` 在 `PATH` 中（Windows 用新开的 PowerShell）。或者进入程序目录直接运行 `./wetype-paste`。

**提示 `IdentityInUse` / 服务已在运行？**  
说明后台服务已经活着，不要同时再开一个。先 `wetype-paste status`；需要停止用 `wetype-paste stop`。

**配对码过期或提示已被使用？**  
重新运行 `wetype-paste code`（或手机端重新生成），在 60 秒内输入并确认。同一个码不能重复使用。

**Linux 上复制没反应或读不到剪贴板？**  
安装 `wl-clipboard` 或 `xclip`。如果服务在无图形会话的地方启动，请退出后登录桌面再执行 `wetype-paste restart`。

**macOS 提示“无法验证开发者 / 已损坏”？**  
本项目发布包未做 Apple 公证。在“系统设置 → 隐私与安全性”里允许本次运行，或仅从本页官方 Releases 下载并核对文件。

**手机网页打不开？**  
检查同 Wi-Fi、访客隔离、电脑防火墙和端口占用。自签证书提示要选择“继续访问”；如果换了 Wi-Fi，链接里的 IP 会变化，重新运行 `wetype-paste phone` 看新地址。

**Android 手机锁屏后不自动同步了？**  
允许应用后台运行、关闭电池优化；保持通知栏同步通知不被清理。部分厂商系统需要把应用加入“自启动/后台白名单”。

**我担心隐私。**  
模式 B 的文字只在电脑和手机浏览器之间经局域网传输（启用 HTTPS 时内容加密）；模式 A 通过微信输入法对应服务中转。无论哪种方式，剪贴板内容都应视为可能被同步到另一端，请勿在不受信任的设备上配对。

---

## 8. Android 应用怎么装、怎么启用

面向准备使用模式 A 的 Android 用户。应用界面很简洁：启动同步 → 配对 → 看状态。

![Android 应用界面示意](assets/android-app.svg)

**前置操作：在 LSPosed 里启用模块**

1. 手机已安装并正常工作着 LSPosed。用文件管理器或 `adb install -r wetype-paste-x.y.z-android-arm64-v8a.apk`（32 位设备或不确认架构时改用 `...-android-universal.apk`）安装 APK。
2. 打开 LSPosed 管理器 → 模块 → 找到 **WeType Paste** → 启用模块。
3. 在作用域中勾选 **系统框架 / System Framework**，保存。
4. 重启手机。

**打开应用**

1. 打开 **WeType Paste**。首次启动按提示允许通知权限，让同步服务可以在后台保持运行。
2. 点 **开始同步**。状态显示“同步服务运行中 / 等待配对”后，就可以按“方式 A”和电脑配对。
3. 配对好后回到应用能看到已配对状态；之后正常复制粘贴即可。

**系统要求与说明**

- Android 10 及以上、ARM 手机；64 位手机用 `arm64-v8a` 包，32 位或不确定时用 `universal` 包（同时包含 `arm64-v8a` 与 `armeabi-v7a` 原生库）。
- 必须能使用 LSPosed（通常需要解锁 Bootloader / root，具体刷机步骤不在本项目范围）。
- 只同步文本，单条最大 `256 KiB`。
- 当前 APK 为项目自行构建的调试签名包，适合个人使用和测试。
- 不想装 LSPosed 时，直接用上面“方式 B：手机浏览器网页桥接”即可。

---

## 9. 从源码构建（开发与测试）

本仓库包含桌面端、Android 应用及其 Rust core，以及桌面 Rust 源码和打包脚本。构建桌面端需要：

- Rust `1.92.0`（仓库里有 `rust-toolchain.toml`）；
- `protoc`（Protobuf 编译器）；
- C 编译器与 OpenSSL 开发库（Linux 需要 `libssl-dev`、`pkg-config`；Windows 推荐 PowerShell 安装 Build Tools，并使用仓库的 `openssl-vendored` 特性）。

常见 Linux（Ubuntu / Debian）依赖：

```bash
sudo apt-get update
sudo apt-get install -y build-essential pkg-config protobuf-compiler libssl-dev
```

桌面端构建与测试：

```bash
cargo build --release --locked
cargo test --locked --all-targets
```

构建输出在 `target/release/`（Linux/macOS 为 `wetype-paste` 与 `wetype-paste-daemon`，Windows 带 `.exe`）。也可以直接运行：

```bash
cargo run --bin wetype-paste -- --help
cargo run --bin wetype-paste -- status
```

打包当前系统的发布压缩包：

```bash
bash packaging/build-release.sh
```

Android 端需要 Rust Android 目标、Android SDK（compileSdk/buildTools 36）、NDK `27.2.12479018` 和 JDK 17：

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi
# ANDROID_NDK_HOME 指向 NDK 目录，若安装在默认位置也可直接运行
export ANDROID_NDK_HOME=/你的路径/android-ndk-r27c
bash android/scripts/build-rust-android.sh
cd android && ./gradlew assembleRelease
```

产物在 `android/app/build/outputs/apk/release/` 目录下，包含 `app-arm64-v8a-release.apk`（64 位）、`app-armeabi-v7a-release.apk`（32 位）和 `app-universal-release.apk`（通用包）。Gradle 依赖和 Android 构建配置在 `android/` 下，CI 会自动执行桌面各平台、Android core 与 APK 的构建测试。

仓库结构速览：

```text
src/                    桌面端 Rust 源码（同步、剪贴板适配、配对、网页桥接、CLI）
android/                Android 应用（Java UI、LSPosed 模块、Rust core、Gradle 工程）
vendor/wx-ime-sdk/      协议 SDK（适配微信输入法互通，含协议/客户端 crate）
packaging/              安装、卸载、systemd / LaunchAgent、发布打包脚本
assets/                 README 里的示意图
.github/workflows/      CI 与 release 工作流
```

---

## 10. 参考项目与致谢

本项目整合了电脑端同步能力、微信输入法协议适配和移动端项目，主要参考/使用以下开源项目与组件：

- **wetype_link**（手机端来源项目）：提供 Android 应用、JNI + Rust core、LSPosed 集成与配对/同步流程，已经整合进本仓库的 `android/` 目录，无需再单独部署。
- **[wetype-clipboard-sync-linux](https://github.com/YuleBest/wetype-clipboard-sync-linux)**：桌面端剪贴板同步的早期实现与设计参考（MIT License）。
- **[wx-ime-sdk](https://github.com/mkdir700/wx-ime-sdk)**：微信输入法协议 SDK 的来源。本仓库在 `vendor/wx-ime-sdk/` 中保留了适用版本并做了本地化修改（Apache-2.0 License，许可证见 `vendor/wx-ime-sdk/LICENSE`）。
- **[LSPosed](https://github.com/LSPosed/LSPosed)**：Android 上的 Xposed 框架，用于在系统框架中钩住剪贴板；本项目不打包 LSPosed，需用户自行安装。
- **libxposed API / interface / service 101**：Android 模块使用的 Xposed API 依赖（从 Maven 仓库获取）。
- **Rust 生态**：桌面与 Android core 使用 `tokio`、`axum`、`tokio-rustls`、`rustls`、`rcgen`、`qrcode`、`ring`、`rand`、`serde`、`serde_json`、`prost`、`tonic`、`reqwest`、`tokio-tungstenite`、`blake3`、`anyhow` 等库，完整版本见各 `Cargo.lock`。
- **Android / Gradle 依赖**：AndroidX AppCompat / Material 等，在其 `build.gradle` 与 `settings.gradle` 中声明，遵循各自开源许可证。
- README 中的四张示意图为本项目用 SVG 绘制的原创示意图（`assets/overview.svg`、`assets/pairing.svg`、`assets/web-bridge.svg`、`assets/android-app.svg`），不依赖外部图片素材。

本项目自身以 [MIT License](LICENSE) 发布。第三方组件保留其原许可证；`vendor/wx-ime-sdk/` 内包含独立的 `LICENSE`。本项目与腾讯 / 微信输入法官方无关，仅做互操作适配，请遵守你所在地区及输入法服务的使用条款。

如果这个项目帮你省掉了来回给自己发消息的麻烦，欢迎在 [GitHub 仓库](https://github.com/wentlwr/Wetype_paste) 提问题和反馈。
