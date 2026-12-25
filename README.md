# WeType Paste

在电脑上复制一张截图，到手机的聊天窗口直接粘贴。再在手机上复制一段文字，回到电脑也能粘贴。

**设备组支持纯文字和单张图片**。Windows、macOS、Linux 和 Android 设备可以加入同一组，不必安装微信输入法。只想临时收发文字，也可以用手机浏览器连接电脑上的局域网网页。

![四种设备、两种连接方式总览](assets/overview.svg)

> 请只配对可信设备。组内所有设备都可能收到你复制的截图、密码、验证码等私密内容。复制敏感信息前请先暂停同步。

---

## 1. 先选一种玩法

| 方式 | 你需要什么 | 怎么连 | 适合谁 |
| --- | --- | --- | --- |
| **模式 A：设备组配对** | 电脑装 `wetype-paste`；手机装 Android 应用，**或**手机用微信输入法（二选一即可） | 输入 6 位配对码，之后自动同步文字和图片 | 想长期使用、希望离开家也能同步（两端都需要联网） |
| **模式 B：手机网页桥接** | 只装电脑端；手机用自带浏览器 | 手机扫二维码打开电脑开的网页，同一 Wi-Fi 下收发文字 | 不想在手机装应用、不想弄 LSPosed，或临时用一下 |

两种方式可同时开启。电脑上新复制的文字会发给两边，**图片只发给设备组**。网页发来的文字只写入电脑剪贴板并通知其他已授权网页，设备组发来的内容也不会自动转发到网页。手动重新复制或用 `--send-current` 发送当前内容时，请先核对剪贴板。

按你的情况这样选：

- **电脑 + Android 手机，两边都没装微信输入法**：电脑端 + Android 应用，用模式 A。已经整合进本项目的 Android 应用会自行处理收发，不需要额外装微信输入法。
- **电脑装本项目，手机用微信输入法**：用模式 A，和微信输入法的跨设备剪贴板互通。
- **电脑用微信输入法，手机用 Android 应用**：同样用模式 A。
- **不想装 Android 应用，或手机不是 Android**：用模式 B，手机浏览器打开局域网网页即可。
- **Android 手机需要后台同步**：选择 Android 应用和模式 A，需要 LSPosed。重启后自动启动，首次解锁后，熄屏和锁屏时也能收发文字和图片。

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
- Linux：64 位或 ARM64，图形桌面环境（X11 或 Wayland）；命令行的剪贴板读写需要 `wl-clipboard`（Wayland）或 `xclip`（X11）。
- Android 应用：Android 10 及以上、ARM 手机（近年的 64 位手机用 `...-android-arm64-v8a.apk`，不确定或 32 位老设备用 `...-android-universal.apk`），且安装了可用的 [LSPosed](https://github.com/LSPosed/LSPosed)。从旧版调试签名包迁移前，请先看[更新说明](#更新)。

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
- 模式 A 需要联网，文字和图片都会经过微信输入法对应的服务，图片会上传到云端对象存储。如果只接受局域网传输，可以用模式 B 收发文字。

### 方式 B：手机浏览器网页桥接（不装 App）

手机和电脑连**同一个 Wi-Fi / 局域网**，电脑端保持运行。即使设备组暂时离线，网页桥接也能工作。

如果只用局域网且不想连接设备组服务，先停止同一身份下的后台服务，再在前台运行 `wetype-paste run --lan-only`。保持此终端打开，在另一个终端执行下面的命令。该选项只对本次运行有效。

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
wetype-paste phone --stop # 停止网页桥接，关闭下次自动启动，保留已授权手机
```

小提示：

- 一次性加入链接最多有效 5 分钟。链接已使用或过期时，再执行 `wetype-paste phone` 会生成新链接。已经加入的手机可以直接打开原网页地址。请勿分享链接、二维码或 `phone --json` 的输出。
- 如果手机打不开，先确认手机和电脑在同一个 Wi-Fi，且没有开启“访客网络 / AP 隔离”；再看电脑防火墙是否允许 TCP `17321`（Windows 安装脚本会自动尝试添加）。
- 默认使用自签 HTTPS。不要把端口映射到公网。仅在隔离环境调试时使用 `wetype-paste phone --no-tls`，此时凭证和文字均为明文，重启后恢复 HTTPS。
- 修改协议、监听地址或端口前，先用 `wetype-paste phone --stop` 停止桥接，再运行 `wetype-paste phone --port 17322` 等命令。地址、端口会保存。浏览器按协议、地址和端口保存凭证，变更后可能需要重新扫码。
- 吊销授权后，该手机会立即断开。若提示未能保存，服务会自动重试。请先排除磁盘或权限问题并确认撤销已保存，再重启服务，以免旧授权恢复。

---

## 5. 日常使用

### 在设备组里复制图片和文字

以六台设备为例，先让各端使用支持图片同步的版本，联网并开启同步。可以在电脑上运行 `wetype-paste devices`，确认六台设备都在同一组。

1. 在设备 A 截图并选“复制”，或在浏览器里对一张图片选“复制图片”。
2. 等待几秒，在其余五台设备上打开支持粘贴图片的聊天窗口、文档或图片编辑器，按 `Ctrl+V`（macOS 用 `⌘V`），手机上长按选择“粘贴”。无需逐台发送或另存图片。
3. 在任一设备上复制一段文字，其他设备随后就能粘贴这段文字。

设备组只同步最新一条内容。图片上传期间，如果检测到本机或组内其他设备复制了更新的内容，就会跳过旧图片的发布。需要先后粘贴图片和文字时，先粘贴图片，再复制文字。

**Android 重启后不需要再点“开始同步”。** 开机时服务会读取已保存的开关，首次解锁后才能读取配对凭据并连接设备组。此后熄屏、锁屏仍会收发文字和图片，其他设备复制的内容也可能覆盖手机剪贴板。手机上标为敏感的内容仍会跳过。

点 **停止同步** 会同时关闭开机自启，再次打开应用、升级或重启都保持关闭。点 **开始同步** 可重新开启。常驻通知表示服务正在运行，实际连接和配对状态请在应用中查看。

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
| `wetype-paste restart` / `stop` | 重启默认注册服务或停止选中实例。自定义目录请用同一 `--state DIR` 分别执行 `stop` 和 `run` |
| `wetype-paste version` | 查看版本 |

更多选项可以用 `wetype-paste --help` 查看。常用的小调整：

| 场景 | 做法 |
| --- | --- |
| 换了网络，想换一个设备显示名称 | 在首次配对前运行 `wetype-paste --name "我的电脑" ...`，名称只在首次创建身份时生效 |
| 修改轮询速度 | `wetype-paste run --interval 400 --poll-interval 1` 前台运行测试；后台参数修改请编辑自启动配置 |
| 启动时把当前剪贴板也发出去 | 前台运行：`wetype-paste run --send-current` |
| 完全不想开手机网页桥接 | 执行 `wetype-paste phone --stop`，或在 `run` 中使用 `--no-bridge` 禁止开启。macOS 和 Linux 安装脚本也接受 `--no-bridge` |
| 只想临时试一下，不注册自启动 | 在解压目录直接运行 `./wetype-paste run` 或 Windows 下的 `.\wetype-paste.exe run` |
| 注册登录自启，但这次先不启动 | `bash install.sh --no-start` 或 Windows 下的 `.\install.ps1 -NoStart` |

---

## 6. 数据放在哪、怎么更新和卸载

### 文件位置

| 内容 | Windows | Linux | macOS |
| --- | --- | --- | --- |
| 程序 | `%LOCALAPPDATA%\Programs\wetype-paste` | `~/.local/bin` | `~/.local/bin` |
| 身份、配对、日志等状态 | `%LOCALAPPDATA%\wetype-paste` | `~/.local/state/wetype-paste` | `~/Library/Application Support/wetype-paste` |
| 开机自启 | 注册表 `HKCU\...\Run` | systemd 用户服务 | LaunchAgent |

电脑端接收图片时，会先把图片写入状态目录下的 `cache/`，确认处理后清理。Android 应用的身份和配对信息保存在应用私有存储里。为让目标应用能读取剪贴板里的图片，Android 还会在应用缓存中保留最近收到的两张图片。清除应用缓存可能导致当前图片无法粘贴。

### 更新

**Android 签名迁移**　旧版 v0.4.1 的调试签名与正式签名不同，Android 无法直接覆盖安装。先确认仍能在其他设备上管理设备组，移除旧手机身份并记录需要恢复的设置。卸载会清除应用本地数据。确认可以重新配对后，再卸载旧应用、安装正式包，重新启用 LSPosed 模块并配对。此后同包名且沿用相同签名的新版可以覆盖安装。

**电脑端**

1. 下载新版本压缩包并解压。
2. 重新运行 `install.ps1` / `bash install.sh`。
3. 程序会原地替换，**原有的身份、配对、日志和网页桥接数据不会被删除**。

### 卸载

- **Windows**：解压目录里执行 `powershell -ExecutionPolicy Bypass -File .\uninstall.ps1`。
- **macOS / Linux**：解压目录里执行 `bash uninstall.sh`。

脚本默认停止服务、移除登录自启，保留程序和状态。加 `--remove-bin`（Windows 用 `-RemoveBin`）可删除两个可执行文件。加 `--purge`（Windows 用 `-Purge`）会删除已知的身份、授权、缓存和日志文件，需要重新配对。两个选项可以同时使用。请事先确认 `WETYPE_PASTE_STATE` 指向的目录。自定义目录缺少可识别的身份文件或锁文件时，脚本会拒绝清理。Android 在系统里正常卸载即可。

---

## 7. 常见问题

**需要安装微信输入法吗？**  
不需要。只要电脑端 + Android 应用就能用模式 A；完全不想装手机应用就用模式 B。

**一定要 LSPosed 吗？**  
只有 Android 应用走模式 A 需要。LSPosed 用来让应用在后台读取系统剪贴板，安装步骤见下节。不装 LSPosed 也能用模式 B。

**设备组支持哪些格式？大小有限制吗？**

- **图片**建议用 PNG 截图。Windows 可读 PNG 和常见剪贴板位图（DIB）。macOS、Linux 和 Android 可读 PNG、JPEG、WebP、BMP、GIF，macOS 和 Linux 还可读 TIFF。电脑端统一转换为 PNG，动图可能只保留一帧。
- 单张图片传输上限为 `16 MiB`，每边不超过 `16,384` 像素，总像素不超过 `33,554,432`。转换成 PNG 后也要满足大小限制，服务端还可能有更低的上传上限。
- **纯文字**按 UTF-8 字节数计算，电脑端每条最多 `1 MiB`，Android 端最多 `256 KiB`。富文本排版和文件不随内容传输。

**文字能同步，图片粘贴不出来怎么办？**

1. 确认使用模式 A，并且收发端都支持图片同步。模式 B 的网页只收发文字。使用微信输入法时，图片互通还取决于对应客户端的支持情况。
2. 先复制一张小截图，换到支持粘贴图片的编辑器试试。文件管理器的“复制文件”和浏览器的“复制图片地址”都可能只提供路径或链接。大图可以先裁剪再复制。
3. 如果 Android 手机刚重启，请先解锁一次。来源应用必须允许读取图片，标为敏感的内容会被跳过。可在手机应用中查看最近的同步状态，电脑端用 `wetype-paste logs` 找到日志。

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

**Android 重启后没恢复，或长时间锁屏后同步有延迟？**

开机后先解锁一次。若应用显示“已关闭同步和开机自启”，点一次 **开始同步**。升级会沿用旧版保存的开关。若显示“同步启动失败”，请允许应用自启动和后台运行，再点 **重试启动**。被系统强行停止后，请重新打开应用。

系统深度休眠或厂商省电策略可能延迟联网。需要及时同步时，可在系统设置中允许 WeType Paste 后台联网，并将电池用量设为“不受限制”。若手机只能接收、无法发送，请确认 LSPosed 作用域包含“系统框架”，修改后重启手机。

**我担心隐私。**  
模式 B 通过局域网传输，启用 HTTPS 时内容加密。模式 A 通过微信输入法对应服务中转。已授权的网页可以看到电脑当前可同步的文字。清空电脑剪贴板后，网页会在下一次检测时清屏，但已经复制到其他设备的内容无法远程收回。只希望通过局域网收发时使用 `run --lan-only`。

---

## 8. Android 应用怎么装、怎么启用

面向准备使用模式 A 的 Android 用户。首次打开应用后，按提示配对即可。

![Android 应用界面示意](assets/android-app.svg)

**前置操作：在 LSPosed 里启用模块**

1. 手机已安装并正常工作着 LSPosed。用文件管理器或 `adb install -r wetype-paste-x.y.z-android-arm64-v8a.apk`（32 位设备或不确认架构时改用 `...-android-universal.apk`）安装 APK。
2. 打开 LSPosed 管理器 → 模块 → 找到 **WeType Paste** → 启用模块。
3. 在作用域中勾选 **系统框架 / System Framework**，保存。
4. 重启手机。

**打开应用**

1. 打开 **WeType Paste**，按提示允许通知，以便查看服务状态。全新安装首次打开会自动启动同步。升级安装会保留原开关，若已关闭，请点 **开始同步**。
2. 看到“尚未配对”后，按“方式 A”和电脑配对。已经配对的设备无需再次配对。
3. 看到“已配对 · 同步中”后，可以直接复制粘贴。下次开机只需正常解锁一次。

**系统要求与说明**

- Android 10 及以上、ARM 手机；64 位手机用 `arm64-v8a` 包，32 位或不确定时用 `universal` 包（同时包含 `arm64-v8a` 与 `armeabi-v7a` 原生库）。
- 需要支持 libxposed API 101 的 LSPosed 环境。系统剪贴板的实现因系统版本和厂商而异，无法获取临时读取权限时会跳过图片。
- 每次同步一段文字（最大 `256 KiB`）或一张图片（最大 `16 MiB`）。手机复制图片时，来源应用需要声明图片类型并提供可读取的 `content://` 地址。
- 确认配对前核对设备名称。解除配对时选择一台设备并核对其 ID，确认后只对所选设备发出移除请求。
- 不想装 LSPosed 时，直接用上面“方式 B：手机浏览器网页桥接”即可。

---

## 9. 从源码构建（开发与测试）

本仓库包含桌面端、Android 应用及其 Rust core，以及桌面 Rust 源码和打包脚本。构建桌面端需要：

- Rust `1.92.0`（仓库里有 `rust-toolchain.toml`）；
- `protoc`（Protobuf 编译器）；
- C 编译器与 OpenSSL 开发库（Linux 需要 `libssl-dev`、`pkg-config`；Windows 推荐 PowerShell 安装 Build Tools，并使用仓库的 `--features vendored-openssl` 构建选项）。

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

Android 端需要 JDK 17、`protoc`、Android SDK 平台 36、Build Tools 36.0.0 和 NDK 27.2.12479018。构建脚本支持 Linux x86_64 和 macOS。用 `ANDROID_HOME` 或 `ANDROID_SDK_ROOT` 指定 SDK，也可以在 `android/local.properties` 设置 `sdk.dir`。若另装了 NDK，请设置 `ANDROID_NDK_HOME` 或 `ANDROID_NDK_ROOT`，它们优先于 SDK 下的 `ndk/27.2.12479018`。

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi
bash android/scripts/test-sync.sh
bash android/scripts/build-rust-android.sh
(cd android && ./gradlew :app:testDebugUnitTest :app:assembleDebug :app:assembleRelease)
```

`test-sync.sh` 用纯 Java 测试同步顺序和临时授权。`:app:testDebugUnitTest` 用 Robolectric 验证开机恢复、开关迁移、锁屏采集、图片解码和粘贴时的文件读取，首次运行需要下载测试依赖和 Android 运行库。

在 `android/app/build/outputs/apk/` 下，`debug/` 提供可安装的开发包，`release/` 提供三种未签名包（ARM64、ARMv7 和通用包）。常规 CI 只用临时密钥测试签名，不持有正式密钥。

#### Android 正式发布

维护者应在仓库外妥善保管并备份同一份发布密钥库。首次发布前用 `keytool -list -v` 核对发布证书的 SHA-256 指纹，后续版本沿用已确认的指纹。请勿在每次构建时重新生成密钥或从本次 APK 自动更新预期指纹。

- GitHub Actions 的 Secrets 需要配置 `ANDROID_KEYSTORE_BASE64`（密钥库文件的 Base64）、`ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS` 和 `ANDROID_KEY_PASSWORD`。在 Variables 中设置 `ANDROID_SIGNING_SHA256`，接受带冒号或不带冒号的十六进制指纹。
- 本地签名时用 `ANDROID_KEYSTORE_PATH` 指向密钥库文件，导出上述两项密码、别名、指纹和 `ANDROID_HOME`，再执行 `bash android/scripts/sign-release.sh`。签名和验签全部通过后，三个 APK 才会写入 `signed/`。发布工作流只上传已验证的 ARM64 包和通用包。未配置密钥、使用调试证书或签名指纹不匹配会阻止发布。
- 仅测试流程时，在生成未签名包后设置 `ANDROID_HOME`，执行 `bash android/scripts/test-sign-release.sh`。测试会自动清理临时密钥和签名包。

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
