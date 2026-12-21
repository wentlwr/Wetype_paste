# wetype-paste 用户手册

本文面向使用者，按操作顺序说明安装、两种同步模式、自启动、状态与日志、更新卸载和故障排查。命令、默认路径和限制以当前 `src/main.rs` 及 `packaging/` 脚本为准；命令帮助可用 `wetype-paste --help` 查看。

> 本项目与腾讯、微信输入法没有关联。剪贴板可能包含密码、验证码、聊天内容等敏感信息，请只在自己的设备上使用，并定期检查已配对设备和已加入的手机。

## 一、安装

### 1. 下载与校验

到 [Releases](https://github.com/wentlwr/Wetype_paste/releases) 下载对应平台的压缩包。发布包是平铺目录，包含：

- `wetype-paste`（Linux/macOS）或 `wetype-paste.exe`、`wetype-paste-daemon` 或 `.exe`；
- `install.sh` / `uninstall.sh`（Linux、macOS），`install.ps1` / `uninstall.ps1`（Windows）；
- 当前平台的 `README.md`、`LICENSE`、`THIRD_PARTY.md`。

`SHA256SUMS.txt` 列出本次发布所有压缩包的校验值。Linux 执行 `sha256sum -c SHA256SUMS.txt`，macOS 执行 `shasum -a 256 -c SHA256SUMS.txt`；Windows 可用 PowerShell：

```powershell
Get-FileHash .\wetype-paste-0.3.0-windows-x86_64.zip -Algorithm SHA256
```

把输出哈希与 `SHA256SUMS.txt` 中对应行比较。

### 2. 自动安装

Linux / macOS：

```bash
bash install.sh
```

Windows：

```powershell
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

Linux/macOS 的 `install.sh` 支持 `--bin-dir DIR`（从指定目录找二进制，默认脚本同目录、上级或 `target/release`）、`--no-start`（复制并注册，但不立即启动）、`--no-bridge`（让后台服务带 `--no-bridge` 启动，禁用模式 B）。安装目标目录由 `WETYPE_PASTE_INSTALL_DIR` 控制，默认 `~/.local/bin`。

Windows 的 `install.ps1` 支持 `-BinDir DIR`（二进制来源目录）、`-NoStart`、`-SkipFirewall`；安装目录固定为 `%LOCALAPPDATA%\Programs\wetype-paste`。脚本把安装目录追加到**用户** PATH，不改系统 PATH。

安装脚本不会修改状态目录，因此重复运行可用于升级。Linux 需要可用的 systemd 用户实例；macOS 需要在图形登录会话中运行（LaunchAgent 的 `LimitLoadToSessionType` 为 `Aqua`）。Windows 防火墙规则添加失败时脚本会警告并继续，可稍后手动添加。

### 3. 系统依赖

- **Linux**：Wayland 会话需 `wl-clipboard`（提供 `wl-paste` 和 `wl-copy`）；X11 会话需 `xclip`。安装脚本只检测并提示，不自动安装系统包。
- **macOS**：系统自带的 `pbcopy` / `pbpaste` 可用，无需额外剪贴板工具。
- **Windows**：直接使用 Win32 剪贴板 API，无需额外工具。

### 4. 手动安装与自启动（备用）

不想运行安装脚本时，可以把两个二进制复制到目标目录并自行配置自启动。手动配置的命令必须与下面一致，否则更新、停止或卸载可能找不到服务。

**Linux**：把二进制复制到 `~/.local/bin`，创建 `~/.config/systemd/user/wetype-paste.service`：

```ini
[Unit]
Description=WeType Paste clipboard sync
After=graphical-session.target

[Service]
Type=simple
ExecStart=%h/.local/bin/wetype-paste run --poll-interval 1
Restart=on-failure
RestartSec=3
Environment=RUST_BACKTRACE=1
Environment=PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin

[Install]
WantedBy=default.target
```

然后执行 `systemctl --user daemon-reload && systemctl --user enable --now wetype-paste.service`。不要把输出重定向到 `daemon.log`，journald 会捕获日志。

**macOS**：创建 `~/Library/LaunchAgents/com.wentlwr.wetype-paste.plist`，Label 为 `com.wentlwr.wetype-paste`，`ProgramArguments` 指向 `~/.local/bin/wetype-paste-daemon`，`RunAtLoad` 设为 true，`KeepAlive` 使用 `SuccessfulExit=false`，`LimitLoadToSessionType` 设为 `Aqua`，`StandardErrorPath` 指向 `<状态目录>/logs/daemon.err.log`。加载：`launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.wentlwr.wetype-paste.plist`；重启：`launchctl kickstart -k gui/$(id -u)/com.wentlwr.wetype-paste`。

**Windows**：把 `wetype-paste.exe` 和 `wetype-paste-daemon.exe` 放到 `%LOCALAPPDATA%\Programs\wetype-paste`，然后在注册表当前用户启动项添加值 `WeTypePaste`，数据为 `"%LOCALAPPDATA%\Programs\wetype-paste\wetype-paste-daemon.exe"`。需要局域网桥接时，以管理员 PowerShell 添加：

```powershell
New-NetFirewallRule -DisplayName "WeType Paste (LAN bridge)" -Direction Inbound -Action Allow -Protocol TCP -LocalPort 17321 -Profile Private
```

手动安装后需自行把安装目录加入 PATH，并运行一次守护进程或重新登录触发启动。

### 5. 安装位置、状态与日志

| 平台 | 安装目录 | 状态目录 | 自启动项 | 日志 |
| --- | --- | --- | --- | --- |
| Linux | `~/.local/bin` | `${XDG_STATE_HOME:-$HOME/.local/state}/wetype-paste` | systemd 用户单元 `wetype-paste.service` | journald：`journalctl --user -u wetype-paste -f` |
| macOS | `~/.local/bin` | `~/Library/Application Support/wetype-paste` | LaunchAgent `com.wentlwr.wetype-paste` | `logs/daemon.log`，stderr 在 `logs/daemon.err.log` |
| Windows | `%LOCALAPPDATA%\Programs\wetype-paste` | `%LOCALAPPDATA%\wetype-paste` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 值 `WeTypePaste` | `logs/daemon.log` |

状态目录保存 `identity.json` 等设备身份、配对信息、桥接配置 `bridge.json`、`bridge/phones.json`、自签证书 `bridge/tls/` 和日志 `logs/`。`--state DIR` 或环境变量 `WETYPE_PASTE_STATE` 可以覆盖状态目录，`--state` 优先；但自启动项是安装时按默认目录写入的，使用自定义状态目录时应自行调整启动命令。macOS/Windows 的 `daemon.log` 在启动时超过 2 MiB 会轮转为 `daemon.log.1`；Linux 默认写 journald，手动运行可用 `--log-file` 指定文件。

## 二、模式 A：微信输入法配对

### 1. 配对流程

前提：电脑和手机上的微信输入法均已启用跨设备剪贴板，且登录同一微信账号。安装脚本已启动后台服务后，打开新终端：

```bash
wetype-paste status        # 查看服务、配对和桥接状态
```

**电脑出码（`code`）**：

1. 运行 `wetype-paste code`，终端显示 6 位数字，有效期约 60 秒。
2. 在手机微信输入法的跨设备配对入口输入这 6 位数字。
3. 手机提交后，电脑终端显示对方设备名和平台，询问是否确认；输入 `y` 确认。加 `--yes` 可跳过这一步。
4. 终端提示配对成功并可能给出安装自启动的建议。若配对码过期，重新运行 `code` 生成新的。

**手机出码（`pair`）**：

1. 在手机上生成显示 6 位配对码。
2. 电脑运行 `wetype-paste pair 123456`（替换为实际数字）。
3. 成功后会显示手机设备名和 Uin。

后台服务运行时，这两个命令会通过本地控制通道交给守护进程处理，**不需要先停服务**，也不会触发“身份被占用”。只有没有服务运行时，命令才会打开独占的本机客户端。

### 2. 日常使用与解绑

配对成功后同步自动进行：本机复制文本会推送到手机；手机剪贴板变化在轮询周期内拉回电脑。默认本机轮询 400 毫秒、远端轮询 1 秒，可在 `wetype-paste run --interval <毫秒> --poll-interval <秒>` 调整。`wetype-paste sync-now` 需要服务运行，用于触发一次同步。

```bash
wetype-paste devices                           # 查看本机名、Uin 和已配对设备
wetype-paste unbind --peer 1234567890 --yes    # 按对方 Uin 解绑；不加 --yes 会交互确认
```

`unbind` 只移除指定对方，不会清除本机身份。用 `devices` 确认对方 Uin，避免解绑错误设备。`--name NAME` 是全局选项，用于设备在手机微信输入法中的显示名，仅在首次创建身份时生效。

### 3. 限制与前台模式

- 仅纯文本；图片、文件和 HTML 富文本不同步。
- 微信输入法协议单条文本上限约 1 MiB，超过时该条会被跳过并记录日志；其中超过 256 KiB 的文本走协议自带的 COS 大文本通道。本地剪贴板捕获支持到 2 MiB，但没有文本且不是文本类型的内容会被忽略。
- 内容与上次相同、空内容或本机自己产生的回显不会重复发送。
- 没有安装自启动时，可前台运行 `wetype-paste run --poll-interval 1`；同一状态目录只能有一个实例占用身份，否则报 `IdentityInUse`。`run` 还支持 `--send-current`、`--quiet`、`--no-bridge`、`--log-file PATH`。

## 三、模式 B：手机网页桥接

### 1. 开启与首次加入

确认后台服务运行后执行 `wetype-paste phone`。终端会输出：

- 监听地址与 URL，例如 `https://192.168.1.20:17321`；
- 含一次性令牌的加入链接；
- 用字符画出的二维码；
- 有效期（令牌 5 分钟）。

用同一局域网的手机扫描终端二维码，或把加入链接发送到手机浏览器打开。首次执行 `phone` 会把 `host`、`port`、`no_tls` 写入状态目录的 `bridge.json` 并设 `enabled=true`；此后守护进程启动时自动启动桥接。`phone --json` 可输出机器可读的当前状态。

网页首次打开显示“加入这台电脑”面板：一次性令牌可从链接自动填入，也可粘贴整条加入链接；可选填 1–24 字符的设备名，然后点击“加入这台电脑”。加入成功后浏览器在 `localStorage` 保存长期设备令牌，下次访问基础地址会自动重连；电脑端只在 `state/bridge/phones.json` 保存该令牌的 SHA-256 哈希。

如果 `install.sh --no-bridge` 被使用，或当前进程由 `run --no-bridge` 启动，`phone` 会报错并拒绝保存配置；需要去掉该参数并重启服务。若桥接正在运行，`phone` 只处理 `--rotate-token`，`--host`、`--port`、`--no-tls` 会被忽略且不写入配置。

### 2. 网页端操作

加入后页面提供：

- **发送到电脑**：输入文本，点击发送；电脑剪贴板会更新为该文本，其他已加入手机也会看到最新内容。单条最多 2 MiB，超出时页面提示并不发送。
- **电脑剪贴板**：显示电脑当前捕获到的最新文本，带来源说明（来自电脑或来自某台手机）和“复制”按钮。复制按钮受浏览器剪贴板权限限制；若失败，可长按选择文本手动复制。
- **退出本机**：只删除浏览器本地保存的设备令牌，不会在电脑端吊销设备。要让电脑端真正拒绝该手机，请在电脑执行 `phones revoke <ID>`。

页面通过 WebSocket 实时更新，连接中断后会尝试自动重连；若电脑端重启后地址、端口不变且设备未被吊销，手机会自动恢复。令牌失效、过期或被吊销时，页面会清除浏览器里的令牌并回到加入面板，需要新的加入链接。

### 3. 管理手机与加入令牌

```bash
wetype-paste phones                   # 查看已加入手机及在线/最近活动状态
wetype-paste phones revoke <手机ID>   # 立即断开并删除指定手机
wetype-paste phone --rotate-token     # 生成新的一次性加入链接，旧链接失效
wetype-paste phone --json             # JSON 查看桥接地址、运行状态等
```

- 最多保存 32 台手机；满 32 台后新手机加入失败，需要先吊销一台，不会自动淘汰旧设备。
- 一次性加入令牌 5 分钟内有效且只能使用一次；兑换失败也会消耗，过期或兑换后请用 `--rotate-token` 生成新链接。
- `phones` 在桥接未启动时显示未启动；`--no-bridge` 运行时不会启动监听。
- 被吊销的手机会被立即切断在线连接；该手机下次连接被拒后清除本地令牌，需要重新加入。

### 4. 监听、端口、TLS 与自定义证书

`state/bridge.json` 字段：

| 字段 | 含义 |
| --- | --- |
| `enabled` | 守护进程启动时是否自动开启桥接。默认关闭，首次 `phone` 成功启动后设为 true。 |
| `host` | 监听地址；省略或留空表示所有地址（`0.0.0.0`）。`--host 127.0.0.1` 只允许本机访问。 |
| `port` | TCP 端口，默认 17321；`0` 表示随机端口，实际端口看 `phone` / `phone --json` 输出。 |
| `no_tls` | 为 true 时使用明文 HTTP；默认自签 HTTPS。 |
| `tls_cert`、`tls_key` | 可选的自定义证书和私钥路径；相对路径相对于状态目录，必须成对提供。未设置时自动生成自签证书。 |

修改监听配置的推荐步骤：

1. `wetype-paste stop` 停止守护进程。
2. 编辑 `state/bridge.json` 的 `host`、`port`、`no_tls` 或证书字段；要停用自动桥接就在文件里设 `"enabled": false`。
3. `wetype-paste restart` 重新启动服务（或按平台服务管理器启动）。新配置在启动时读取；如果新端口被占用，桥接启动会失败并写日志，修正后再次重启。

默认证书位于 `state/bridge/tls/cert.pem` 和 `key.pem`，首次启动自动生成，SAN 包含本机局域网 IP、`localhost`、`127.0.0.1` 和主机名；默认证书损坏或不匹配时会自动重新生成。自定义证书必须是浏览器可解析的证书与对应私钥；自定义证书加载失败会让桥接启动报错。`no_tls=true` 时 URL 改为 `http://`。使用 `--port`/`--host` 修改端口后，Windows 需同步添加新端口防火墙规则。

### 5. 安全模型与限制

- **只在局域网内传输**：模式 B 的网页资源、信令和文本由电脑本地服务提供，不经过云端；无需微信输入法。前提是手机与电脑同一局域网，无线客户端隔离（AP isolation）或访客网络会阻断连接。
- **验证入口**：首次加入必须持有 5 分钟有效的一次性加入令牌，加入后使用长期设备令牌重连，令牌在电脑端以 SHA-256 哈希保存。加入链接、二维码和页面截图中都含令牌，不要发给不可信的人；泄露后立即 `--rotate-token` 并吊销不需要的手机。
- **TLS 的作用与边界**：默认自签证书加密浏览器与电脑之间的流量，但证书不是公共 CA 签发的，首次访问需要手动确认“继续前往”，这也意味着浏览器不会用 CA 身份验证服务器。自签证书不能防止能实时篡改并重放连接的本地攻击者；不要把端口转发到公网，不要在公共 Wi-Fi 或不可信局域网使用。`--no-tls` 会明文传输文本，只适合临时排障或隔离的实验网络。
- **内容与容量**：仅纯文本，网页单条上限 2 MiB；模式 B 不传输图片和文件。电脑端剪贴板中所有最新文本可能被已加入且在线的手机看到，加入前确认手机归属。
- **权限边界**：最多 32 台手机，设备名最多 24 字符；`phones revoke` 是服务端吊销，网页的“退出本机”只清除浏览器本地凭证。

## 四、更新与卸载

### 1. 更新

下载新版本并解压，在解压目录重新运行 `bash install.sh` 或 `powershell -ExecutionPolicy Bypass -File .\install.ps1`。脚本会停止旧后台进程、替换二进制、重新注册自启动，并保留状态目录（已配对设备、手机记录、证书等）。升级后执行 `wetype-paste status` 和 `wetype-paste version` 确认。升级前如修改过自启动配置或自定义状态路径，请先备份服务文件，安装脚本会按默认位置重写自启动项。

### 2. 卸载

Linux / macOS：

```bash
bash uninstall.sh                 # 停服务并移除自启动；保留二进制与状态目录
bash uninstall.sh --remove-bin    # 另外删除两个已安装二进制
bash uninstall.sh --purge         # 另外删除状态目录（不可恢复）
```

Windows：

```powershell
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1                # 移除自启动、防火墙规则和 PATH 项；保留二进制与状态
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -RemoveBin     # 另外删除安装目录（含二进制）
powershell -ExecutionPolicy Bypass -File .\uninstall.ps1 -Purge         # 另外删除状态目录（不可恢复）
```

`--purge` / `-Purge` 会直接删除设备身份、配对、桥接 token、自签证书和日志，请确认路径后再执行；脚本会拒绝明显的危险路径或意外的目录名。`--remove-bin` / `-RemoveBin` 只删除程序本身。Linux 上 `uninstall.sh --purge` 支持通过 `WETYPE_PASTE_STATE` 指定自定义状态路径，但只应指向确实属于 wetype-paste 的目录。Windows `install.ps1` / `uninstall.ps1` 使用固定的用户目录，不读取上述自定义状态环境变量。

## 五、故障排查

### 1. 剪贴板工具与图形会话

- **缺少 `wl-paste` / `wl-copy`**：Wayland 安装 `wl-clipboard`；缺少 `xclip`：X11 安装 `xclip`。用 `echo $XDG_SESSION_TYPE` 判断会话类型。安装脚本只提示不自动装包。
- **Wayland 下读不到剪贴板**：确认服务运行在图形登录会话的 systemd 用户实例中，`WAYLAND_DISPLAY`、`XDG_RUNTIME_DIR` 等变量可用；从 SSH 或纯终端启动可能缺环境。先在图形终端测试 `printf test | wl-copy && wl-paste`，再测试前台运行 `~/.local/bin/wetype-paste run --poll-interval 1 --log-file /tmp/wetype-paste.log`。如果前台正常、服务不正常，检查日志与服务环境。
- **X11 读不到剪贴板**：确认 `DISPLAY` 和 Xauthority 对服务可见，`xclip -selection clipboard -o` 可用。

### 2. 后台服务、身份与配对

- **`IdentityInUse` / 身份被占用**：同一状态目录已有另一个实例（通常是后台服务）。`code`、`pair`、`unbind` 在服务运行时会自动走控制通道，不应停止服务；不要同时运行两个 `run`。如需手工释放：Linux `systemctl --user stop wetype-paste`；macOS `launchctl bootout gui/$(id -u)/com.wentlwr.wetype-paste`；Windows `taskkill /IM wetype-paste-daemon.exe /F` 或结束 `wetype-paste.exe`。
- **`sync-now` / `stop` / `restart` / `phone` 提示服务未运行**：先用安装脚本注册并启动服务，或在图形终端前台运行 `wetype-paste run --poll-interval 1`。`restart` 只适用于已安装的自启动服务：Linux 调用 `systemctl --user restart`，macOS 调用 `launchctl kickstart -k`，Windows 重新启动守护进程。
- **配对码无效或过期**：配对码约 60 秒有效；重新运行 `wetype-paste code` 或让手机重新生成。确认微信输入法已登录同一账号并开启跨设备剪贴板。协议依赖微信输入法官方服务，网络受限时会表现为延迟或失败。
- **`code` 生成后手机不出现确认**：确认手机与电脑的微信输入法配对入口一致，且手机输入的是刚生成的 6 位码；过期后重新生成。

### 3. 手机网页桥接

- **手机打不开页面**：确认 `phone` 或 `status` 显示桥接已启动；使用电脑局域网 IP 而不是 `127.0.0.1`；手机与电脑同一 Wi-Fi；路由器未开启客户端隔离。HTTPS 时用 `https://`，`--no-tls` 时用 `http://`。可先用手机浏览器访问 `https://<电脑IP>:17321/health`（或 `http://`）测试连通性。
- **Windows 防火墙**：管理员 PowerShell 查 `Get-NetFirewallRule -DisplayName 'WeType Paste (LAN bridge)'`。规则缺失时重新运行 `install.ps1`（安装时用了 `-SkipFirewall` 则不会添加），或手动 `New-NetFirewallRule ... -LocalPort 17321 -Profile Private`。改了端口要改规则。macOS 弹出“是否允许传入网络连接”时选择允许。
- **端口 17321 被占用或桥接启动失败**：`wetype-paste stop`，编辑 `bridge.json` 换端口，再 `wetype-paste restart`。Linux/macOS 用 `ss -ltnp 'sport = :17321'`，Windows 用 `netstat -ano | findstr :17321` 查占用。
- **浏览器证书警告**：默认自签 HTTPS 首次访问会提示不安全；确认 URL/地址是电脑的局域网 IP 后，在浏览器“高级”中选择继续前往。若页面被强制跳转而打不开，先检查是否把 `https://` 写成 `http://`。排除证书问题可临时使用 `--no-tls`，但不要长期在不可信网络明文传输。
- **提示被 `--no-bridge` 禁用**：重新运行 `install.sh`（不带 `--no-bridge`）或修改自启动命令去掉 `--no-bridge` 后重启；`run --no-bridge` 需要重新以不带该选项的方式启动。若想永久停用自动桥接，在 `bridge.json` 设 `"enabled": false` 并重启。
- **页面提示加入令牌过期/无效**：一次性令牌 5 分钟有效且一次兑换后即作废；在电脑运行 `wetype-paste phone --rotate-token` 生成新链接，重新扫码或粘贴链接。
- **手机被拒绝连接**：可能已在电脑端被 `phones revoke` 吊销，或服务器端状态被清理；网页会清除本地令牌回到加入面板，用新的加入链接重新加入。达到 32 台上限时也需先吊销旧手机。

### 4. 系统与卸载问题

- **Linux 无 systemd**：安装脚本会复制二进制但无法注册服务。可手动在图形会话运行 `~/.local/bin/wetype-paste run --poll-interval 1`，或修复 systemd 用户会话后重新安装。
- **macOS Gatekeeper / 未验证开发者**：发布包未公证；脚本会尝试移除 quarantine 属性。仍被拦截时运行 `xattr -dr com.apple.quarantine <解压目录>` 后重试安装，或从 Finder 右键打开。只从本项目 Releases 下载。
- **卸载后状态还在**：默认卸载按设计保留状态目录；需要彻底清除时使用 `--purge` / `-Purge`（会删除身份、配对、桥接令牌、证书和日志）。
- **命令找不到**：Linux/macOS 检查 PATH 是否包含 `~/.local/bin`；Windows 新开终端让 PATH 生效，或直接运行 `%LOCALAPPDATA%\Programs\wetype-paste\wetype-paste.exe`。

## 六、开发与参考

- 完整命令帮助：`wetype-paste --help`；帮助列出了本文未逐项展开的全局选项和每个命令的参数。
- 构建与源码：`cargo build --release --locked`；缺少系统 OpenSSL 开发包时加 `--features vendored-openssl`（发布流程所有平台都使用该 feature；CI 的 Linux 任务使用系统 OpenSSL，macOS/Windows 使用该 feature）。
- 测试：`cargo test --locked --all-targets`；打包：`bash packaging/build-release.sh --version 0.3.0`。
- CI/发布流程：见 `.github/workflows/ci.yml`、`.github/workflows/release.yml`，以及 [docs/cross-platform-design.md](cross-platform-design.md)。
- 协议与抓包分析见 [docs/protocol.md](protocol.md)，文档索引见 [docs/README.md](README.md)。
- 许可证见 [LICENSE](../LICENSE)，第三方组件声明见 [THIRD_PARTY.md](../THIRD_PARTY.md)。
