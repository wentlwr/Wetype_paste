# wetype-paste

在电脑和手机之间双向同步剪贴板文本的跨平台命令行工具。支持 Linux、macOS、Windows，既可以接入微信输入法的跨设备剪贴板（模式 A），也可以不装微信输入法，直接用手机浏览器通过局域网网页桥接（模式 B）。

> 本项目与腾讯、微信输入法没有关联，是使用公开协议实现的非官方工具。剪贴板可能包含敏感内容，请只在自己的设备上使用。

## 功能特性

- **三平台桌面端**：Linux、macOS、Windows 各提供 `wetype-paste`（命令行）和 `wetype-paste-daemon`（后台入口）两个二进制。
- **模式 A（微信输入法配对）**：与手机微信输入法配对后，电脑复制文字会自动出现在手机输入法剪贴板，手机复制文字也会同步到电脑；文本超过 256 KiB 时自动改用该协议的 COS 通道。
- **模式 B（手机网页桥接）**：手机不装微信输入法也能用。电脑开启一个局域网 HTTPS 页面，手机扫码或打开链接后，可在浏览器里查看电脑剪贴板、复制文本，或把文字发送到电脑。
- **一键安装与自启动**：Linux/macOS 用 `install.sh`，Windows 用 `install.ps1`；按平台注册 systemd 用户服务、LaunchAgent 或注册表启动项。
- **服务控制通道**：后台服务运行时，`code`、`pair`、`unbind` 等命令会通过本地控制通道交给守护进程执行，不必先停服务。
- **只同步文本**：图片、文件、富文本格式等不会同步。

## 快速开始

### 1. 下载发布包

到 [Releases](https://github.com/wentlwr/Wetype_paste/releases) 下载与系统匹配的压缩包：

| 系统 | 架构 | 文件名示例 |
| --- | --- | --- |
| Linux | x86_64 | `wetype-paste-0.3.0-linux-x86_64.tar.gz` |
| Linux | aarch64 | `wetype-paste-0.3.0-linux-aarch64.tar.gz` |
| macOS | x86_64（Intel） | `wetype-paste-0.3.0-macos-x86_64.tar.gz` |
| macOS | aarch64（Apple 芯片） | `wetype-paste-0.3.0-macos-aarch64.tar.gz` |
| Windows | x86_64 | `wetype-paste-0.3.0-windows-x86_64.zip` |

同一 Release 还提供 `SHA256SUMS.txt`，可用 `sha256sum -c SHA256SUMS.txt`（Linux）、`shasum -a 256 -c SHA256SUMS.txt`（macOS）或 PowerShell 的 `Get-FileHash`（Windows）校验。解压后目录里的二进制、脚本和说明文件是平铺在一起的，请在解压目录内运行安装脚本。

### 2. 安装

**Linux / macOS：**

```bash
tar -xzf wetype-paste-0.3.0-<系统>-<架构>.tar.gz
cd wetype-paste-0.3.0-<系统>-<架构>   # 压缩包解压出的目录名以实际为准
bash install.sh
```

**Windows（PowerShell）：**

```powershell
Expand-Archive .\wetype-paste-0.3.0-windows-x86_64.zip -DestinationPath .\wetype-paste
cd .\wetype-paste
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

安装脚本会先把程序复制到用户目录，再注册自启动并启动后台服务。常用选项：

- `install.sh [--bin-dir DIR] [--no-start] [--no-bridge]`：`--bin-dir` 指定待安装二进制所在目录（默认脚本所在目录、其上级或仓库 `target/release`）；`--no-start` 复制并注册但不立即启动；`--no-bridge` 给自启动命令加上 `--no-bridge`，禁用模式 B 桥接（模式 A 不受影响）。安装位置由 `WETYPE_PASTE_INSTALL_DIR` 覆盖（默认 `~/.local/bin`）。
- `install.ps1 [-BinDir DIR] [-NoStart] [-SkipFirewall]`：`-BinDir` 指定待安装二进制所在目录；`-NoStart` 复制并注册启动项，但不立即启动守护进程；`-SkipFirewall` 不添加入站防火墙规则。安装目录固定为 `%LOCALAPPDATA%\Programs\wetype-paste`。
- Linux 的 systemd 服务需要可用的用户会话；若安装脚本提示无法连接 systemd 用户实例，可先手动运行 `~/.local/bin/wetype-paste run --poll-interval 1`。
- Windows 安装脚本会尝试为“专用”网络添加允许 TCP 17321 入站的防火墙规则 `WeType Paste (LAN bridge)`。需要权限时请以管理员身份运行 PowerShell；用 `-SkipFirewall` 或规则添加失败时，可稍后手动放行。

Linux 上还需要剪贴板工具：Wayland 会话安装 `wl-clipboard`（提供 `wl-paste`、`wl-copy`），X11 会话安装 `xclip`。安装脚本检测到缺失时会给出提示，但不会替你安装系统包。

### 3. 配对（模式 A）

安装完成后打开一个新终端（让 PATH 生效），先确认后台服务在运行：

```bash
wetype-paste status
```

配对有两种方式：

- **电脑出码**：运行 `wetype-paste code`，在手机微信输入法的跨设备剪贴板/配对口令处输入终端显示的 6 位数字，然后在电脑终端确认（加 `--yes` 可跳过确认）。
- **手机出码**：在手机上生成 6 位配对码，在电脑运行 `wetype-paste pair 123456`（把 `123456` 换成实际验证码）。

配对成功后，`wetype-paste devices` 可以查看已配对设备。手机与电脑需登录同一微信账号，并启用微信输入法的跨设备剪贴板功能。

### 4. 可选：开启手机网页桥接（模式 B）

后台服务运行时执行：

```bash
wetype-paste phone
```

终端会打印网页地址、二维码和一条 5 分钟内有效的一次性加入链接。用同一局域网下的手机扫码，或把链接复制到手机浏览器打开，确认加入后即可在网页里收发剪贴板文本。详细说明见下方[模式 B：手机网页桥接](#模式-b手机网页桥接)。

如果提示命令找不到：Linux/macOS 可把 `~/.local/bin` 加入 PATH，或直接运行 `~/.local/bin/wetype-paste`；Windows 需要新开终端，或到 `%LOCALAPPDATA%\Programs\wetype-paste` 下运行。

## 从源码构建

### 先决条件

- **Rust 1.92+**（仓库的 `rust-toolchain.toml` 固定为 1.92.0，使用 rustup 时会自动选择）。
- **Protocol Buffers 编译器 `protoc`**：微信输入法 SDK 构建需要。
- **Linux**：C 编译工具链、`pkg-config`、OpenSSL 开发包；运行时按会话准备 `wl-clipboard` 或 `xclip`。

  ```bash
  sudo apt-get update
  sudo apt-get install -y build-essential pkg-config libssl-dev protobuf-compiler
  # 运行时按需安装其中一个
  sudo apt-get install -y wl-clipboard   # Wayland
  sudo apt-get install -y xclip          # X11
  ```

- **macOS**：Xcode 命令行工具（`xcode-select --install`）和 `brew install protobuf`。推荐用仓库的 `vendored-openssl` feature 编译自带 OpenSSL，避免 Homebrew OpenSSL 路径问题；该方式还需要 Perl（Xcode 命令行工具自带）和 `make`。
- **Windows**：rustup（MSVC 工具链）、Visual Studio Build Tools 的“使用 C++ 的桌面开发”工作负载、`protoc`、Perl、NASM。使用 Chocolatey 时：

  ```powershell
  choco install protoc strawberryperl nasm zip -y
  ```

使用 vendored OpenSSL 时，Linux/macOS 也要确保有 C 编译器（`gcc`/`clang`、`make`）；如果已有系统 OpenSSL 开发包，也可以按下面的普通命令构建。

### 构建

```bash
git clone https://github.com/wentlwr/Wetype_paste.git
cd Wetype_paste
cargo build --release --locked
```

如果系统没有 OpenSSL 开发包、或需要可移植的二进制（发布流程就是这样构建的），加上：

```bash
cargo build --release --locked --features vendored-openssl
```

产物为 `target/release/wetype-paste` 和 `target/release/wetype-paste-daemon`（Windows 为 `.exe`）。

运行时的状态目录默认值见[状态、日志与自启动位置](#状态日志与自启动位置)。可以用 `--state DIR`（优先）或环境变量 `WETYPE_PASTE_STATE` 覆盖。

发布打包脚本位于 `packaging/build-release.sh`：

```bash
bash packaging/build-release.sh --version 0.3.0
```

它从 `target` 收集两个二进制，生成平铺目录结构的 `dist/wetype-paste-<版本>-<系统>-<架构>.tar.gz`（Windows 且存在 `zip` 命令时为 `.zip`），并输出 SHA-256。`--target TRIPLE` 可指定构建目标，`--skip-build` 可跳过 cargo 编译。

## 常用命令

所有命令都可以加全局选项 `--state DIR` 和 `--name NAME`（设备在手机微信输入法中显示的名字，仅首次创建身份时生效），放在命令前后均可。下表以 `wetype-paste` 为例。

| 命令 | 作用 |
| --- | --- |
| `wetype-paste code [--yes]` | 在电脑端生成 6 位配对码，等待手机输入并确认。`--yes` 跳过本机确认。 |
| `wetype-paste pair <CODE>` | 提交手机上生成的 6 位配对码。 |
| `wetype-paste devices` | 显示本机设备信息和已配对设备列表。 |
| `wetype-paste unbind --peer <UIN> [--yes]` | 解绑指定设备（按对方 Uin）。不加 `--yes` 会先确认。 |
| `wetype-paste status` | 显示配对状态、服务/剪贴板状态和模式 B 桥接状态。 |
| `wetype-paste sync-now` | 立即触发一次剪贴板同步（需要后台服务运行）。 |
| `wetype-paste run [选项]` | 在前台运行同步客户端。 |
| `wetype-paste phone [选项]` | 开启手机网页桥接，打印 URL、一次性加入链接和二维码。 |
| `wetype-paste phones [revoke <ID>]` | 列出网页桥接已加入的手机；`revoke <ID>` 吊销一台。 |
| `wetype-paste stop` | 停止后台守护进程。 |
| `wetype-paste restart` | 停止后台守护进程并重新启动平台自启。 |
| `wetype-paste logs` | 打印日志文件路径；Linux 上同时提示 journald 查看命令。 |
| `wetype-paste version` | 显示版本信息。 |
| `wetype-paste help` | 显示帮助。 |

`run` 的选项：

- `--interval <毫秒>`：本机剪贴板轮询间隔，默认 400。
- `--poll-interval <秒>`：远端剪贴板轮询间隔，默认 1。
- `--send-current`：启动时发送一次当前剪贴板内容。
- `--no-bridge`：禁止本次运行启动模式 B 桥接（`phone` 会报错）。
- `--log-file <路径>`：把日志写到指定文件。
- `--quiet` / `-q`：减少终端日志。

`phone` 的选项：

- `--json`：以 JSON 输出桥接状态（机器可读）。
- `--no-tls`：用明文 HTTP 提供网页，不启用自签 HTTPS。
- `--host <地址>`：监听地址（默认所有地址，即 `0.0.0.0`）。
- `--port <端口>`：监听端口，默认 `17321`；`0` 表示随机端口。
- `--rotate-token`：重新生成一次性加入令牌（旧的加入链接立即失效）。

> 说明：`--host`、`--port`、`--no-tls` 只在桥接尚未启动时生效并写入 `state/bridge.json`；桥接已在运行时再执行 `phone`，只有 `--rotate-token` 会生效，其余监听选项会被忽略。需要调整监听配置时，请先停止后台服务、编辑 `state/bridge.json` 再重启服务。

### 典型流程示例

```bash
# 查看状态和已配对设备
wetype-paste status
wetype-paste devices

# 电脑出码配对（在手机输入验证码后在终端确认）
wetype-paste code

# 或提交手机上的验证码
wetype-paste pair 123456

# 立即同步一次；查看日志
wetype-paste sync-now
wetype-paste logs

# 解绑一台旧设备（按 devices 显示对方 Uin）
wetype-paste unbind --peer 1234567890

# 停止 / 重启后台服务
wetype-paste stop
wetype-paste restart
```

未安装自启动、想临时使用时，也可以在前台直接运行：

```bash
wetype-paste run --poll-interval 1
```

这个前台实例同样提供本地控制通道：其他终端里的 `code`、`pair`、`unbind`、`devices`、`status`、`phone` 等会交给它执行；`wetype-paste stop` 可以让它退出。如果没有安装自启动、也没有前台实例运行，`code`、`pair`、`unbind`、`devices`、`status` 会临时打开本机身份文件直接连接（同一时间只能有一个本地实例占用身份）；`sync-now`、`phone`、`phones` 必须有一个正在运行的服务实例。`restart` 只适用于已安装的自启动服务，它会调用平台服务管理器或重新启动守护进程 exe。

## 模式 B：手机网页桥接

模式 B 适合手机上没有安装微信输入法、或不想用微信输入法剪贴板的场景。电脑上的 `wetype-paste` 开启一个只面向局域网的网页服务，手机通过浏览器加入。

### 开启与加入

1. 确保后台服务正在运行（`wetype-paste status`），在电脑执行 `wetype-paste phone`。
2. 终端打印：
   - 网页地址，例如 `https://192.168.1.20:17321`；
   - 一条带一次性令牌的加入链接（5 分钟内有效）；
   - 终端里的二维码（可用手机相机扫描打开加入链接）。
3. 手机和电脑连同一个局域网。手机浏览器打开加入链接，或在页面里粘贴加入链接；页面上会提示这台电脑的名称，点击“加入这台电脑”。
4. 加入成功后，浏览器会在本机保存一个长期设备令牌，下次直接打开网页地址即可连接；电脑端只在 `state/bridge/phones.json` 保存令牌的 SHA-256 哈希，不保存明文令牌。

首次执行 `phone` 会把桥接配置写入 `state/bridge.json` 并令 `enabled=true`，之后守护进程启动时（未带 `--no-bridge`）会自动启动桥接，不用每次手动执行 `phone`。如果安装时用了 `install.sh --no-bridge`，桥接会被禁用，`phone` 会报错；去掉该参数重新运行安装脚本即可恢复。

网页端功能：输入文字“发送到电脑”；查看“电脑剪贴板”的最新文本并一键复制。只支持纯文本，单条上限 2 MiB；超过上限或其他类型的内容不会同步。手机与电脑的剪贴板变化都会刷新到页面（电脑上的文本需在监听正常时捕获）。

### 管理手机与令牌

```bash
wetype-paste phones                  # 查看已加入的手机
wetype-paste phones revoke <ID>      # 吊销一台手机，立即断开其连接
wetype-paste phone --rotate-token    # 让旧的一次性加入链接失效，生成新链接
wetype-paste phone --json            # 查看桥接状态和当前地址
```

- 一次性加入令牌有效期为 5 分钟，成功兑换后作废；无论兑换成功与否，该令牌都会被消耗，需重新生成加入链接。
- 最多同时保存 32 台手机；达到上限后新手机加入会失败，需要先 `revoke` 旧手机。
- 被吊销或失效的手机再次连接时会被拒绝，页面会清除浏览器里保存的令牌并回到加入界面。
- 网页上的“退出本机”只删除浏览器本地保存的令牌，不会在电脑端吊销设备；要收回权限请用 `phones revoke`。

### 监听地址、端口与 TLS

- 默认监听 `0.0.0.0:17321`，页面使用自签 HTTPS 证书；首次打开时浏览器会提示证书不受信任，这是自签证书的正常现象，确认证书归属后可选择“高级 → 继续前往”（不同浏览器措辞略有差异）。
- 自签证书自动生成在状态目录的 `bridge/tls/cert.pem` 与 `bridge/tls/key.pem`，包含 LAN IP、`localhost`、`127.0.0.1` 和主机名等 SAN；默认证书损坏或不匹配时会自动重新生成。
- 可用 `--no-tls` 改为明文 HTTP（不推荐在不可信网络使用）。`--host` 可限制监听地址，例如 `--host 127.0.0.1` 只允许本机访问；手机访问时应监听局域网地址。
- 修改端口/监听地址/TLS 的步骤：先 `wetype-paste stop`，编辑状态目录下的 `bridge.json`（字段见下），再重新启动后台服务。`bridge.json` 中 `enabled` 为 `false` 时，守护进程启动不会自动开启桥接。
- 自定义证书：在 `bridge.json` 中成对设置 `tls_cert`、`tls_key`（相对状态目录的路径）。自定义证书加载失败会导致桥接启动报错；不设置时使用自动生成的自签证书。

`state/bridge.json` 的主要字段：`enabled`（是否随守护进程自动启动）、`host`、`port`（`0` 表示随机端口，实际端口以 `phone` 输出为准）、`no_tls`、`tls_cert`、`tls_key`。

### 防火墙与网络

- Windows 安装脚本会尝试添加专用网络入站规则 `WeType Paste (LAN bridge)`，放行 TCP 17321。若改了端口，需要相应调整防火墙规则；系统提示防火墙权限不足时，`install.ps1` 会给出警告。
- macOS 首次监听端口时系统可能询问是否允许传入连接，请允许；或在防火墙设置中放行二进制/端口。
- Linux 如启用防火墙（ufw/firewalld 等），需自行放行对应 TCP 端口。
- 手机和电脑必须在同一局域网（同一 Wi-Fi / 同一路由网段），且网络不能开启客户端隔离（AP isolation）；访客 Wi-Fi 常会阻止设备互访。桥接只面向局域网，不要把端口映射到公网。

### 安全说明

- **不经过云端**：模式 B 的网页、信令和文本只在手机与电脑之间的局域网内传输，不依赖微信输入法，也不经过腾讯服务器。没有加入令牌的客户端不能加入或建立 WebSocket 会话。
- **令牌**：一次性加入令牌 5 分钟内有效且仅能兑换一次；长期设备令牌只在加入时发给手机并保存在浏览器中，电脑端保存 SHA-256 哈希。不要分享加入链接、二维码或截图给他人；怀疑泄露时用 `--rotate-token` 换新链接并用 `phones revoke` 吊销旧设备。
- **TLS**：自签证书用于加密局域网传输，但浏览器不会自动信任它，首次访问需要手动确认；它证明的是“连接到了本机页面”而非第三方 CA 身份。不要关闭浏览器证书警告后在不信任的网络上继续使用。`--no-tls` 会让文本以明文经过局域网。
- **数据范围**：仅文本，网页单条上限 2 MiB；手机端不能获取图片/文件；电脑端剪贴板中的敏感内容可能被所有已加入且保持连接的手机查看，加入手机时请确认设备可信。
- **权限边界**：桥接只在后台服务启动且未被 `--no-bridge` 禁用时可用；`phone` 的端口/主机/TLS 选项在桥接运行中不会改变已有监听配置。

## 状态、日志与自启动位置

状态目录保存设备身份、配对信息、桥接配置、TLS 自签证书和手机记录（`phones.json`），请不要把整个状态目录同步到剪贴板或上传云端。默认位置：

| 平台 | 状态目录 | 安装目录 | 自启动方式 | 日志 |
| --- | --- | --- | --- | --- |
| Linux | `${XDG_STATE_HOME:-$HOME/.local/state}/wetype-paste` | `~/.local/bin` | systemd 用户单元 `wetype-paste.service` | journald：`journalctl --user -u wetype-paste -f` |
| macOS | `~/Library/Application Support/wetype-paste` | `~/.local/bin` | LaunchAgent `~/Library/LaunchAgents/com.wentlwr.wetype-paste.plist`（Label `com.wentlwr.wetype-paste`） | `state/logs/daemon.log`（错误另见 `daemon.err.log`） |
| Windows | `%LOCALAPPDATA%\wetype-paste` | `%LOCALAPPDATA%\Programs\wetype-paste` | 注册表 `HKCU\...\Run` 值 `WeTypePaste`，运行 `wetype-paste-daemon.exe` | `state/logs/daemon.log` |

- 状态目录可用 `--state DIR` 或环境变量 `WETYPE_PASTE_STATE` 覆盖；`--state` 优先。
- Linux systemd 服务的启动命令默认是 `%h/.local/bin/wetype-paste run --poll-interval 1`，标准输出和错误进入用户 journald。需要额外诊断时可改用手动前台运行 `~/.local/bin/wetype-paste run --poll-interval 1 --log-file /tmp/wetype-paste.log`。
- macOS 和 Windows 守护进程把日志写到 `state/logs/daemon.log`；文件超过 2 MiB 时在启动时轮转为 `daemon.log.1`。`wetype-paste logs` 会打印当前日志文件路径，Linux 还会提示 journald 命令。
- `wetype-paste run --log-file <路径>` 可把某个前台实例的日志写到指定文件。

## 更新与卸载

### 更新

下载新版本并解压后，在解压目录重新运行对应安装脚本即可。安装脚本会保留状态目录（配对、设备、桥接配置）；Linux/macOS 会先停掉旧服务、替换二进制并重启自启动，Windows 会停掉旧守护进程、替换二进制并重新注册启动项。更新后建议执行 `wetype-paste status` 和 `wetype-paste version` 确认。

### 卸载

**Linux / macOS：**

```bash
bash uninstall.sh                 # 停服务，移除自启动；保留二进制和状态
bash uninstall.sh --remove-bin    # 同时删除两个二进制
bash uninstall.sh --purge         # 同时清理状态目录（不可恢复）
```

**Windows：**

```powershell
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1                # 移除自启动、防火墙规则和 PATH 项；保留二进制和状态
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -RemoveBin     # 同时删除安装目录（含二进制）
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -Purge         # 同时清理状态目录
```

默认卸载不会删除状态目录；`--purge` / `-Purge` 会删除配对身份、桥接证书、手机记录等，无法恢复，执行前请确认。Linux/macOS 脚本可用环境变量 `WETYPE_PASTE_INSTALL_DIR`、`WETYPE_PASTE_STATE` 覆盖安装目录和状态目录（`uninstall.sh --purge` 只允许清理显式覆盖或名称正确的状态路径）；Windows 脚本使用固定的用户目录。应用运行时始终可用 `--state` 或 `WETYPE_PASTE_STATE` 指定状态目录，但自启动配置和卸载脚本默认仍按各平台默认位置处理。

## 故障排查

**命令提示找不到 `wl-paste` / `wl-copy` / `xclip`**

当前会话是 Wayland 时安装 `wl-clipboard`，X11 时安装 `xclip`。安装脚本只提示不会自动安装系统包。可在对应图形会话的终端里验证：Wayland 运行 `printf test | wl-copy && wl-paste`，X11 运行 `printf test | xclip -selection clipboard && xclip -selection clipboard -o`。

**Wayland 下安装脚本说检测到 wl-clipboard，但服务读不到剪贴板**

systemd 用户服务必须在图形会话环境里运行；确认 `WAYLAND_DISPLAY`、`XDG_RUNTIME_DIR` 属于当前登录会话，且是通过桌面会话启动 user systemd，而不是从 SSH 或没有图形环境的地方手工启动服务。先 `systemctl --user stop wetype-paste`，在图形终端的桌面会话里运行 `~/.local/bin/wetype-paste run --poll-interval 1 --log-file /tmp/wetype-paste.log` 验证；若前台正常通常是服务环境问题。X11 同样需要可访问当前 `DISPLAY`。

**手机打不开网页，或 Windows 上无法连接**

1. 确认 `wetype-paste status` 或 `wetype-paste phone` 显示桥接已启动，地址中的 IP 是电脑的局域网 IP，不是 `127.0.0.1` 或 `0.0.0.0`。
2. 手机和电脑连接同一 Wi-Fi；用手机浏览器访问 `http://<电脑IP>:17321/health`（启用 TLS 时是 `https://`）做连通性测试。注意 `--no-tls` 时用 `http://`，HTTPS 时不要用 `http://`。
3. Windows 检查防火墙：管理员 PowerShell 执行 `Get-NetFirewallRule -DisplayName 'WeType Paste (LAN bridge)'`；不存在或端口改了可重新运行 `install.ps1`，或手动添加 TCP 17321 专用网络入站规则。安装时用了 `-SkipFirewall` 的话不会自动添加。
4. 确认路由器/热点没有开启客户端隔离或访客网络隔离；部分企业 Wi-Fi 禁止设备互访。
5. 如果是证书提示：自签 HTTPS 首次访问需手动选择高级并继续前往；也可以临时用 `--no-tls` 验证，但长期使用建议保留 HTTPS。

**提示端口 17321 已被占用，或桥接启动失败**

换一个端口：运行 `wetype-paste stop`，编辑状态目录的 `bridge.json` 把 `port` 改成其他值（或先设置 `enabled=false`），再启动服务。Linux/macOS 上也可以查看占用者：`ss -ltnp 'sport = :17321'`；Windows 用 `netstat -ano | findstr :17321`。如果改端口，记得同步检查防火墙规则。

**提示 `IdentityInUse` / 身份被另一进程占用**

同一状态目录的设备身份只允许一个本地实例独占。通常是后台服务正在运行，或另有手工运行的 `wetype-paste run`。模式 A 的 `code`、`pair`、`unbind` 以及 `devices`、`status` 在服务运行时会自动走控制通道，不需要停服务；重复启动 `run` 前请先停止旧实例。停止旧实例即可：

- Linux：`systemctl --user stop wetype-paste`
- macOS：`launchctl bootout gui/$(id -u)/com.wentlwr.wetype-paste`
- Windows：`taskkill /IM wetype-paste-daemon.exe /F`（或 `taskkill /IM wetype-paste.exe /F`）

**配对码过期或手机收不到/配对失败**

配对码一般只有约 60 秒有效，过期后请重新运行 `wetype-paste code` 或让手机重新生成。确认手机已登录同一微信账号并开启微信输入法的跨设备剪贴板，网络正常；如仍失败，可退出所有桌面客户端后重试。模式 A 的同步依赖微信输入法协议及官方服务，网络受限时会表现为同步延迟。

**在手机上执行操作却说桥接被禁用**

安装时使用了 `install.sh --no-bridge`，或启动了 `run --no-bridge`。重新运行 `install.sh`（不带 `--no-bridge`）并重启服务，或在配置中把 `enabled` 设为 `true` 后重启；若当前进程带 `--no-bridge`，必须去掉该参数。`phone` 报错时不会修改 `bridge.json`。

**Linux 没有 systemd**

安装脚本仍会复制二进制并打印说明，但无法注册服务。可在图形终端手动运行 `~/.local/bin/wetype-paste run --poll-interval 1`（需要配对/常驻时请用终端复用器或自行编写启动脚本），或安装并启用 systemd 用户会话后重新运行 `install.sh`。

**macOS 提示未验证的开发者 / 无法打开**

发布包未做 Apple 公证，安装脚本会尝试移除扩展属性中的 quarantine 标记；若仍被 Gatekeeper 拦截，可执行 `xattr -dr com.apple.quarantine <解压目录>` 后重新运行 `install.sh`，或在 Finder 中右键打开。只从本项目的 Releases 下载。

**同步内容为空或跳过**

只同步纯文本。模式 A 协议单条上限约 1 MiB（超过 256 KiB 走 COS 通道），模式 B 网页单条上限 2 MiB；复制的是图片、文件或 HTML 富文本时不会同步。空剪贴板或与上次相同的内容也不会产生新事件。

## 开发与测试

- 单元测试：`cargo test --locked --all-targets`。没有系统 OpenSSL 开发包时加 `--features vendored-openssl`。
- CI：推送 `main`、Pull Request 或手动触发时，`.github/workflows/ci.yml` 在 Linux（x86_64）、macOS（aarch64）、Windows（x86_64）上安装 protoc/OpenSSL 依赖、校验安装脚本语法并执行测试与 release 构建。Linux 使用系统 OpenSSL 开发包，macOS/Windows 使用 `vendored-openssl`。
- 发布：推送 `v*` 标签（或在 Actions 手动触发 `release.yml`）构建五个目标（Linux x86_64/aarch64、macOS x86_64/aarch64、Windows x86_64），由 `packaging/build-release.sh` 生成压缩包并发布到 GitHub Release，附带 `SHA256SUMS.txt`。发布 tag 的版本号必须与 `Cargo.toml` 一致。
- 协议和 API 细节见 [docs/protocol.md](docs/protocol.md)；架构、构建、发布、测试和风险设计见 [docs/cross-platform-design.md](docs/cross-platform-design.md)；完整用户操作说明见 [docs/USER-GUIDE.md](docs/USER-GUIDE.md)；文档索引见 [docs/README.md](docs/README.md)。
- 许可证见 [LICENSE](LICENSE)，第三方组件声明见 [THIRD_PARTY.md](THIRD_PARTY.md)。本项目与腾讯、微信输入法无关联。

### 工作原理简介

模式 A 实现的是微信输入法跨设备剪贴板的公开协议：设备通过微信账号身份完成配对，订阅对方剪贴板更新，并把本地复制事件同步出去。协议对文本有大小限制，大文本使用 COS 通道，且包含回显/确认和断线重连等可靠性处理；协议实现和抓包分析见 `docs/protocol.md`。本工具保留自己的持久化设备身份（保存在状态目录），因此同一状态目录只能由一个运行实例使用。

模式 B 是 v0.3 新增的独立局域网桥接：内置 HTTP/WebSocket 服务，默认用自签 TLS 加密，手机端只需要浏览器；一次性令牌用于首次加入，长期设备令牌用于重连，所有手机状态保存在本地状态目录，不经过任何云端服务。
