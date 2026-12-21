# wetype-paste 跨平台化与手机无微信输入法共享 · 开发设计文档

- 状态：**待确认**（确认后再进入编码）
- 适用版本：`0.2.0` → `0.3.0`（跨平台版）
- 相关代码：`src/`、`packaging/`、`vendor/wx-ime-sdk/`

---

## 0. 结论摘要

1. **一个 Rust 代码库覆盖 Linux / macOS / Windows**，通过平台抽象层隔离差异：
   剪贴板后端、后台自启动、IPC 控制通道、状态目录、日志与信号处理。
2. **保留现有模式 A（云端剪贴板组）**：手机装有微信输入法时，本工具作为独立设备加入微信输入法剪贴板组（已实现并做过模拟双设备 E2E）。
3. **新增模式 B（局域网网页桥接）**：电脑装本工具并开启桥接，手机**无需微信输入法、无需安装 App**，用浏览器扫二维码打开一个本地网页，即可与电脑共享文本剪贴板。
   - 电脑 → 手机：电脑复制的内容实时推到手机页面；页面处于前台且浏览器允许时自动写入手机剪贴板，否则提供"一键复制"按钮。
   - 手机 → 电脑：在手机网页上点一次"读取剪贴板并发送"（或手动粘贴发送），电脑收到后立即写入系统剪贴板。
   - 该模式与**电脑上装有官方微信输入法**完全兼容：本工具只读写系统剪贴板，不加入官方云组，不与电脑输入法争抢配对身份。若电脑官方输入法原本已与别的官方设备同步，内容写入系统剪贴板后也会被本工具转发给无微信输入法的手机，相当于把官方同步"延伸"到了这台手机。
4. **安装方式：三平台各一条安装脚本**，从 GitHub Releases 下载预编译二进制、注册开机自启动并启动服务；另支持源码安装（`--from-source`）。CI 用 GitHub Actions 构建 Linux x64/arm64、macOS universal（x64+arm64）、Windows x64 产物。
5. **手机没有微信输入法时，"全自动"在手机系统层面做不到**（详见 1.3），网页桥接是零安装前提下最接近"直接粘贴"的方案：接收侧体验接近自动，发送侧需要一次点按；若要手机端完全后台自动，只能做原生 App/输入法（列入后续展望，不在本期）。
6. **当前目录不是 git 仓库**（没有 `.git`，`Cargo.toml` 也没有 `repository` 字段）：安装脚本要从 GitHub Releases 下载预编译包，发布前需要 `git init`、建 GitHub 仓库并推送，再把占位 `OWNER/wetype-paste` 换成真实地址。

### 0.1 范围分级（需要你确认）

| 级别 | 内容 | 对应里程碑 | 说明 |
|---|---|---|---|
| 核心（本次明确需求） | Linux / macOS / Windows 三平台运行 + 一条安装脚本 + 开机自启 + 现有模式 A 云端同步 | M1、M2、M3、M5 | 不含模式 B 也能独立交付 |
| 扩展（可选） | 模式 B 手机网页桥接（手机未装微信输入法时使用） | M4 | 约占总工作量四成，不与核心冲突；可同批做，也可放到二期 |

---

## 1. 需求拆解与关键约束

### 1.1 需求拆解

| # | 需求 | 本期处理 |
|---|---|---|
| R1 | Linux / macOS / Windows 都能用 | 平台抽象 + 各平台剪贴板后端 + 各平台自启动与安装脚本 |
| R2 | 在对应系统上执行一个脚本或装一个软件就能用 | 每平台一条安装脚本：下载预编译包、安装、开机自启、启动、打印下一步 |
| R3 | 电脑上是微信输入法、手机上不是，两台设备也能共享剪贴板 | 模式 B：电脑端本工具做"系统剪贴板 ↔ 手机网页"桥接；与电脑官方微信输入法共存 |
| R4 | 保留现有能力（手机有微信输入法时的云端同步） | 模式 A 原样保留，CLI 与后台状态机复用 |
| R5 | 最终代码可提交 GitHub | 补齐 CI/发布工作流、README、许可证与第三方依赖说明；不产生私密文件 |

### 1.2 场景矩阵

| 电脑端 | 手机端 | 采用方案 | 手机端自动程度 | 说明 |
|---|---|---|---|---|
| 本工具（Linux） | 微信输入法 | 模式 A（云端组） | 完全自动（官方输入法拉取时机决定展示快慢） | 已有功能，已做模拟 E2E |
| 本工具（Win/mac） | 微信输入法 | 模式 A（云端组） | 同上 | 协议层与系统无关，新增剪贴板后端即可 |
| 本工具（任意系统） | 无微信输入法，浏览器 | 模式 B（局域网网页） | 电脑→手机接近自动；手机→电脑需点一次 | 本期新增重点 |
| **官方微信输入法** | 无微信输入法，浏览器 | 本工具以模式 B 运行在电脑上 | 同模式 B | 本工具不加入官方云组；电脑官方输入法产生的剪贴板变化（本地复制或远端同步写入）都会经系统剪贴板被转发到手机 |

补充说明：

- **不要**让本工具与电脑上的官方微信输入法加入同一个云端剪贴板组：两者都会把同一份系统剪贴板变化当成本机新复制并发送，同一内容会以两个不同 `from_uin` 重复投递，接收端出现重复消息；而且两个"电脑端设备"同时写系统剪贴板会产生互相覆盖。模式 B 不需要加入云组。
- 模式 A 与模式 B 可以同时启用，但仅在"手机 A 用微信输入法 + 手机 B 用网页"这种多手机场景下有意义；同一台手机只走一种即可。

### 1.3 手机系统限制：为什么"无微信输入法时手机端无法全自动"

- **Android 10+**：只有当前获得焦点的应用或默认输入法可以读取系统剪贴板；后台服务、网页后台标签页都读不到剪贴板。写剪贴板同样限制在前台/默认输入法内。
- **iOS**：不提供任何后台剪贴板监听；读取剪贴板会弹"允许粘贴"提示；只有输入法扩展（键盘）或用户主动触发的分享/快捷指令能稳定访问剪贴板。这也是微信输入法能在 iOS/Android 上做跨设备剪贴板的原因——它本身就是输入法。
- **浏览器网页**：`navigator.clipboard.readText()` / `writeText()` 需要安全上下文（HTTPS）且需要用户手势/焦点；后台标签页会被挂起，WebSocket 也可能被冻结。

因此不带输入法、不装原生 App 的手机端，现实方案就是"网页 + 用户点一次"：电脑→手机在页面可见时自动写剪贴板（失败则显示复制按钮），手机→电脑由用户在网页内点"读取并发送"或手动粘贴后发送。

若要手机端完全自动，后续可选（不在本期）：

- Android：原生 App / 自建输入法 / 无障碍服务；
- iOS：自定义键盘扩展（等于做一个输入法）或快捷指令（用户点一下，但可从分享菜单/小组件触发）。

### 1.4 范围边界（本期不做）

- 图片/文件同步（现有协议只同步文本；桥接也只做文本）。
- 手机原生 App、自有输入法。
- 广域网中继服务（模式 B 仅局域网；跨网使用模式 A，或用户自建 VPN/Tailscale 后仍可走局域网地址）。
- 自动更新、托盘 GUI、Windows MSI / Homebrew / AUR 打包（脚本安装为主，可后续补）。
- 代码签名与 macOS 公证（可选扩展，不影响命令行脚本安装）。

---

## 2. 现有代码评估

### 2.1 现有结构与职责

| 文件 | 行数（约） | 职责 | 平台相关点 |
|---|---|---|---|
| `src/main.rs` | 696 | CLI 解析、配对/设备/解绑/状态、控制通道客户端、默认状态目录与设备名 | `tokio::net::UnixStream`（`control_call` 约 432 行）、`/etc/hostname`、systemctl 提示文案（约 104 行）、`~/.local/state` |
| `src/sync.rs` | 883 | 同步主循环（本地轮询 + 远端轮询 + 推送唤醒 + 控制套接字服务）、待发送/待确认状态机 | `tokio::signal::unix`（SIGUSR1/SIGTERM，约 22、252 行）、`UnixListener` 控制套接字（`spawn_control` 约 678 行）、Unix 权限 0600 |
| `src/clipboard.rs` | 388 | 剪贴板读写：Wayland（`wl-paste`/`wl-copy`）与 X11（`xclip`）子进程；有上限读取与超时 | 全部 Linux 专用 |
| `src/session_env.rs` | 88 | systemd 用户服务缺少 `WAYLAND_DISPLAY` 时从 `/proc/net/unix` 找会话 socket | Linux 专用 |
| `examples/sim_peer.rs` | 214 | 模拟另一台设备的 E2E 工具 | 不直接依赖 Unix API（已确认未使用 UnixStream/socket） |
| `vendor/wx-ime-sdk/` | — | 协议与异步客户端：身份、配对、剪贴板收发、WebSocket 推送、文件传输 | 见 2.3 |

现有同步语义（跨平台必须保留）：

- 远端文本只有成功写入本机剪贴板后才确认消费；写失败保留重试。
- 本机复制在服务端不可达时进入待发送队列，指数退避重试；`OutcomeUnknown` 不自动重试，避免重复发送。
- 拉取远端期间本机出现新复制时以本机为准，丢弃并确认旧远端消息。
- 用最近一次同步/写入内容做回声抑制，远端写入不会被当成本机新复制再发回去。
- 本地轮询 400 ms，远端轮询 1 s，WebSocket 推送只当唤醒信号。

### 2.2 平台相关点清单（需要改的地方）

| 位置 | 现状 | 处理方向 |
|---|---|---|
| `src/clipboard.rs` | `Backend::{Wayland, X11}`，子进程实现 | 拆为 `platform::clipboard`，新增 Windows 原生实现、macOS 实现；Linux 代码迁移保留 |
| `src/main.rs:432` `control_call` / `:446` `sync_now` | `tokio::net::UnixStream` | 抽象为 `ipc::client_call`；Unix 用 Unix socket，Windows 用命名管道 |
| `src/sync.rs:678` `spawn_control` | `UnixListener` + 0600 | 抽象为 `ipc::serve`，按平台实现 |
| `src/sync.rs:22`、`:252` 附近 | `tokio::signal::unix` 的 USR1/TERM | `platform::signals()` 抽象；Windows 用 Ctrl-C + IPC `shutdown` |
| `src/main.rs:501` `default_state_dir` | XDG / `~/.local/state` | 各平台默认目录 + `WETYPE_PASTE_STATE` 覆盖 |
| `src/main.rs:467` `resolve_name` | 读 `/etc/hostname`，后缀 `-linux` | 跨平台主机名获取（env/API）+ 平台后缀 |
| `src/main.rs:104` 错误提示 | 硬编码 `systemctl --user` | 平台提示（systemd / launchctl / PowerShell） |
| `src/main.rs` `code`/`pair` | 生成配对码需先停服务 | 扩展控制通道，让运行中的守护进程代管 `code`/`pair`，三平台统一体验 |
| `packaging/install.sh`、`wetype-paste.service` | Linux + systemd 专用 | 拆分/扩展为三平台安装脚本与自启动模板 |
| 守护进程日志 | 全部走 stdout（Linux 进 journald） | Windows/macOS 的隐藏守护进程写日志文件；Linux 保持 journald 可选文件 |

### 2.3 `wx-ime-sdk` 跨平台可行性评估

结论：**协议层与异步客户端本身是跨平台的**，上游项目（[`wx-ime-sdk`](https://github.com/mkdir700/wx-ime-sdk)）已声明支持 Linux / macOS arm64+x64 / Windows x64，其 npm 预编译包内置 OpenSSL。本仓库 fork 的改动（新增 `Unbind`、`group_with_version`、推送订阅）只用到 tokio / tungstenite / rustls，均跨平台。

需要处理的构建与运行细节：

| 项 | 情况 | 方案 |
|---|---|---|
| `openssl`（secp128r1 ECDH） | 依赖系统 OpenSSL；Windows/macOS 默认没有 OpenSSL 开发库 | 发布构建启用 `wx-ime-sdk/vendored-openssl`（已有 feature，见 `vendor/wx-ime-sdk/crates/wx-ime-sdk/Cargo.toml:9`），从源码编 OpenSSL；Windows 构建机需 Perl/NASM，CI 安装 |
| `protoc` | `wx-ime-protocol/build.rs` 用 `prost_build` 编译 3 个 proto，需要 `protoc` | CI 用 `arduino/setup-protoc` 固定版本；源码安装文档写明依赖 |
| `fs2` 文件锁 | 身份锁（同一状态目录单实例） | 跨平台可用；Windows 上是句柄级锁，确保守护进程持有锁 |
| `#[cfg(unix)]` 权限逻辑 | `storage.rs`、剪贴板接收、文件下载里有条件编译 | 已按平台守卫，编译即可；Windows 上跳过 chmod，靠用户目录 ACL |
| `reqwest`/`tonic`/`tokio-tungstenite` | 均使用 rustls + ring | 跨平台；不依赖系统 TLS |
| `tempfile`、`blake3`、`prost` | 纯 Rust | 无问题 |
| 文件传输（lan 文件） | 非本期功能，但会一起编译 | 需在 CI 验证 Windows/macOS 编译通过；不启用其运行路径 |

已核对根 `Cargo.lock`（226 个包，即本机已有缓存）：`axum 0.8.9`、`tokio-rustls 0.26.6`、`tower-http 0.6.11`、`windows-sys 0.52.0`、`rand 0.8.8`、`uuid 1.29.3` 已间接存在，可直接复用同版本；`rcgen`、`qrcode`、`openssl-src` 不在锁文件里，加入依赖/启用 `vendored-openssl` 时需要联网更新 `Cargo.lock`。因此开发期先不用 `--locked`，锁文件更新并提交后再恢复 `--locked`。另：`pair` 的 `PairingSession` 由 `Client` 级租约互斥（`vendor/wx-ime-sdk/crates/wx-ime-sdk/src/pairing.rs:55` 起），与同步循环的拉取/发送不是同一把锁，所以"守护进程内直接 `code`/`pair`"在 SDK 层可行，仍需按 4.2 用 `sim_peer` 实测确认。

### 2.4 当前验证范围与差距

- 已验证：Linux（CachyOS / KDE Plasma Wayland）下单元测试 11 项；`sim_peer` 模拟双设备经官方服务的 6 项 E2E（小文本、300 KB 双向、本机空/3 MB 超限时远端写入）。
- 未验证：真实手机配对；X11 后端；Windows/macOS 任何运行行为。
- 本开发机只有 Linux 工具链（Rust 1.92、x86_64 Linux 目标），无法在本机执行 Windows/macOS 二进制；这两平台以 **CI 交叉/原生编译 + 真实机器验收清单** 保障（见第 9 节）。

---

## 3. 目标架构

### 3.1 总览

```
                     ┌──────────────────────── 电脑（Linux / macOS / Windows）────────────────────────┐
                     │                                                                              │
  CLI 进程           │   后台守护进程 wetype-paste-daemon（同一二进制，Windows 上为无窗口子系统）        │
  wetype-paste ──IPC──▶  ┌──────────────────────────┐      ┌────────────────────────────┐          │
  (pair/code/status/ │    │ SyncEngine（同步主循环）   │◀────▶│ 剪贴板后端 ClipboardBackend │◀──▶ 系统剪贴板
   devices/phone…)   │    │  · 本地变化检测/回声抑制    │      │ Linux Wayland/X11          │      ▲
                     │    │  · 远端拉取/确认/重试队列   │      │ Windows Win32              │      │
                     │    │  · 多通道分发（来源标记）   │      │ macOS pbcopy/pbpaste       │      │
                     │    └───────┬───────────┬──────┘      └────────────────────────────┘      │
                     │            │           │                                                │
                     │   ┌────────▼──────┐  ┌─▼──────────────────────────┐                     │
                     │   │ Transport A   │  │ Transport B: 局域网桥接       │                     │
                     │   │ 微信云剪贴板组  │  │ HTTPS/WSS + 内嵌手机网页       │                     │
                     │   │ (wx-ime-sdk)  │  │ token/QR、手机配对、限流        │                     │
                     │   └────────┬──────┘  └───────────┬────────────────┘                     │
                     └────────────┼────────────────────┼──────────────────────────────────────┘
                                  │                    │ 同一局域网
                          wetype.weixin.qq.com      ┌───▼─────────────────────┐
                                                     │ 手机浏览器（无需装 App）   │
                                                     │  · 手机有微信输入法时 →   │
                                                     │    模式 A 直接云端同步    │
                                                     └─────────────────────────┘
```

- 模式 A 与模式 B 在 `SyncEngine` 内是并列的"传输通道"：
  - 本机剪贴板出现新文本 → 分发给所有启用的通道（A 已配对则发云组；B 已启用则推给在线手机）。
  - 任一通道收到远端文本 → 统一走"写入本机剪贴板 → 成功后再确认/回执"的流程，并更新回声抑制基准。
- 两台手机场景（A 一台、B 一台）也能共存。

### 3.2 模块划分（建议布局）

```
src/
  lib.rs                      # 供 CLI 与 daemon 复用（可选：把 main.rs 逻辑移入 lib，两 bin 共用）
  main.rs                     # 控制台 CLI（wetype-paste）
  bin/wetype-paste-daemon.rs  # 守护进程入口；Windows 上加 #![windows_subsystem = "windows"]
  sync.rs                     # SyncEngine：保留现有状态机，扩展 Bridge 通道与 IPC v2
  ipc.rs                      # 控制通道抽象（JSON 行协议）
  platform/
    mod.rs                    # state_dir / default_name / signals / console 初始化 / 进程生命周期
    clipboard/
      mod.rs                  # ClipboardBackend 抽象与 detect()
      linux.rs                # 原 clipboard.rs（Wayland/X11）
      windows.rs              # Win32 剪贴板
      macos.rs                # pbcopy/pbpaste
  bridge/
    mod.rs                    # 桥接生命周期、配置、token 管理、手机设备表
    server.rs                 # HTTPS/WSS 服务（axum + tokio-rustls）、静态页、API、WS
    tls.rs                    # 自签证书生成/加载（rcgen）
    qr.rs                     # 终端二维码 + URL 文本
    assets/                   # 内嵌手机页面（index.html / app.js / app.css）
  session_env.rs              # 仅 Linux：恢复 WAYLAND_DISPLAY（保持）
packaging/
  install.sh                  # Linux/macOS 安装（自动识别系统；支持 --from-source / --repo）
  uninstall.sh
  install.ps1 / uninstall.ps1 # Windows
  wetype-paste.service        # Linux systemd 用户单元
  wetype-paste.launchd.plist  # macOS LaunchAgent 模板
examples/sim_peer.rs          # 适配新 IPC
.github/workflows/ci.yml
.github/workflows/release.yml
docs/cross-platform-design.md # 本文档
```

依赖新增（尽量克制，能复用的不新增）：

| 依赖 | 用途 | 备注 |
|---|---|---|
| `windows-sys`（仅 `cfg(windows)`） | Win32 剪贴板 API、控制台 UTF-8、获取主机名可用环境变量替代 | 项目 `Cargo.lock` 已间接包含，无新第三方版本跳跃 |
| `axum`（含 `ws`）笔记：`Cargo.lock` 已含 axum（SDK 文件接收用到） | 桥接 HTTP/WS | 直接依赖同一版本 |
| `tokio-rustls` + `rustls` + `rcgen` | 局域网 HTTPS 与自签证书 | `tokio-rustls` 已在 lock；`rcgen` 新增（纯 Rust） |
| `qrcode` | 终端二维码 | 纯 Rust，小依赖 |
| `rand` 或复用 `getrandom` | token 生成 | 可用 `getrandom`/`uuid` 已有能力 |
| `hostname`（可选）或直接读环境变量/API | 默认设备名 | 可不用新依赖：Linux 读 `/etc/hostname`，macOS 用 `HOSTNAME` 或 `hostname` 命令，Windows 用 `COMPUTERNAME` |

### 3.3 同步语义扩展（多通道）

- `SyncEngine` 保留现有本地/云端两方状态机，新增：
  - `BridgeHub`：在线手机连接集合、每连接发送队列、手机发送来的文本的写入与回执。
  - 本机变化分发：`observe_local()` 得到新文本后，除维持原"待发送"队列外，同时投递给 `BridgeHub`（短语义：手机在线才推，离线不排队；PC 端不保存历史）。
  - 手机 → PC：桥接层收到文本后调用与云端相同的"写入本机剪贴板"逻辑（串行化，避免并发写剪贴板）；成功回复"已写入电脑剪贴板"，失败回复错误（手机页面显示失败，可重试）。
  - 回声抑制：写本机剪贴板前记录 `last_known`（规范化后）；手机回传同样文本若等于 `last_known` 不重复触发分发。桥接消息带 `origin`（手机设备 id + 单调序号），防止页面重连重发导致重复。
  - 并发限制：同一时刻只允许一个剪贴板写入者（用 `tokio::sync::Mutex` 串行化云端写入、桥接写入、本机读取），避免两个远端同时覆盖。
- 传输层句柄：桥接在 `run` 循环中以 mpsc 事件（`BridgeEvent::PhoneText`、`BridgeEvent::PhoneConnected…`）接入 `tokio::select!`，不改写现有主循环结构。

---

## 4. 平台适配详细设计

### 4.1 剪贴板后端

统一接口（保留现有调用形态，内部按平台实现）：

```rust
// platform/clipboard/mod.rs
pub enum Backend { Wayland, X11, Windows, MacOs }   // 各平台仅编译自己的变体
impl Backend {
    pub fn detect() -> Result<Self>;
    pub fn describe(&self) -> &'static str;
}
pub async fn read_text(backend: Backend) -> Result<Option<String>>;
pub async fn write_text(backend: Backend, text: &str) -> Result<()>;
```

语义约定（与现有 `src/clipboard.rs:62` 的注释一致）：

- `Ok(Some(text))`：可同步的文本（非空、长度在读取上限内）。
- `Ok(None)`：当前剪贴板不是可同步文本（空、纯图片/文件、超过读取上限 2 MiB）。不得把它当成"读取失败"。
- `Err(_)`：临时失败（剪贴板被占用、命令超时、系统错误）。调用方保留待写入的远端消息并重试，不把它当空剪贴板覆盖。

| 平台 | 实现 | 变更检测 | 写入 | 备注 |
|---|---|---|---|---|
| Linux Wayland | 现实现：`wl-paste --list-types`/`wl-paste`、`wl-copy`；上限 2 MiB；超时 5s/10s | 每 400 ms 读一次（同现状） | `wl-copy` 子进程 | 已实测，原样迁移 |
| Linux X11 | 现实现：`xclip` | 同上 | `xclip -i` | 本机未实测；保留 |
| Windows | 原生 Win32 API（`windows-sys`） | `GetClipboardSequenceNumber()` 变化时才读（廉价、避免无变化时空读 400 ms/次） | `OpenClipboard` + `EmptyClipboard` + `SetClipboardData(CF_UNICODETEXT)` | 见下方细节 |
| macOS | 系统自带 `/usr/bin/pbpaste -Prefer txt`、`/usr/bin/pbcopy` 子进程（复用受限读取/超时框架） | 无原生变更号，每 400 ms 读一次（进程开销约几毫秒，可接受）；可选后续换原生 | `pbcopy` | 见下方细节 |

**Windows 后端细节**

- 读取：
  1. 先看 `GetClipboardSequenceNumber()`，与上次一致直接返回"未变化"（由轮询层跳过读取；接口可加 `poll_token()`，或由 Windows 模块内部缓存上一次文本/序号）。
  2. `OpenClipboard(None)` 失败（其他程序占用剪贴板）→ 短重试（如 50 ms × 20 次 ≈ 1 s），仍失败返回 `Err`（临时失败）。
  3. `IsClipboardFormatAvailable(CF_UNICODETEXT)` 为假 → 返回 `Ok(None)`（图片/文件等非文本）。
  4. `GetClipboardData(CF_UNICODETEXT)` → `GlobalLock` → 用 `GlobalSize` 检查大小（> 2 MiB 返回 `Ok(None)`）→ 按 UTF-16 读取到 `Vec<u16>`，去掉结尾 NUL，`String::from_utf16_lossy`（或严格转换失败按临时错误）→ `GlobalUnlock` → `CloseClipboard`（RAII 守卫确保关闭）。
- 写入：
  1. `OpenClipboard(None)` 带同样重试。
  2. `EmptyClipboard()`；把文本编码为 UTF-16 + 结尾 NUL；`GlobalAlloc(GMEM_MOVEABLE, bytes)`、写入内存。
  3. `SetClipboardData(CF_UNICODETEXT, handle)`；成功后内存所有权移交系统，失败则 `GlobalFree`。最后 `CloseClipboard`。
  4. 不引入额外格式（HTML 等），与 Linux 的纯文本行为一致。
- 行尾：Windows 剪贴板惯例是 CRLF。约定**传输/内部统一用 LF**：
  - Windows 读取后把 `\r\n` 归一为 `\n`；写入前把 `\n` 转为 `\r\n`（对已有 `\r\n` 不重复转换）。
  - Linux/macOS 不做转换。回声抑制比较的是归一化后的 LF 文本，因此写入后读回不会触发回发。
  - 文档需明确告知：跨平台同步以 LF 为规范；Windows 本地复制的内容到 Linux 仍是 LF（保留内容与空行）。
- 并发/线程：剪贴板 API 在 tokio 工作线程调用即可，但用 `spawn_blocking` 包裹重试等待，避免阻塞运行时；或短重试直接用 `tokio::time::sleep`。实现时统一走 `spawn_blocking` + 同步重试逻辑，测试更简单。
- 测试（CI Windows runner）：写入中文/多行/emoji → 读回一致；非文本（打开剪贴板后 `EmptyClipboard` 不放文本）→ `Ok(None)`；超过 2 MiB → `Ok(None)`；被测进程需串行执行（`--test-threads=1`），以免污染/被污染。

**macOS 后端细节**

- 读取：运行 `/usr/bin/pbpaste -Prefer txt`，沿用现有 `run_capture` 的限长（2 MiB）与超时（5 s）机制；stderr/退出码异常视为 `Err`，输出为空视为 `Ok(None)`。若剪贴板只有图片，`pbpaste` 输出空 → `Ok(None)`，符合语义。
- 写入：运行 `/usr/bin/pbcopy`，把文本（UTF-8）写 stdin；超时 10 s；非零退出视为 `Err`。
- 为什么先用子进程：零 unsafe、零 ObjC 运行时依赖、macOS 自带；LaunchAgent 在 Aqua 登录会话内运行，`pbcopy/pbpaste` 可正常访问通用剪贴板。缺点是无 `changeCount`、每次轮询起子进程。若后续实测 CPU/延迟不满意，可加原生 NSPasteboard + `changeCount` 后端（用 `objc2-app-kit`，并验证后台线程访问是否安全），接口不变。
- 行尾：macOS 剪贴板为 LF，无需转换。
- 测试：同上（macOS runner 上验证 `pbpaste/pbcopy` 是否能在 CI 会话工作；若 CI 会话无剪贴板服务则把该测试标为手动验收，不阻塞 CI）。

**Linux 后端**：保留现有 `clipboard.rs` 全部逻辑（含 3 MB 场景修复：stderr 重定向到匿名临时文件避免管道 EOF 卡死），移动到 `platform/clipboard/linux.rs`。`session_env::prepare()` 保留仅 Linux 编译。

### 4.2 IPC 控制通道

现状问题：`src/main.rs:432` 与 `src/sync.rs:678` 直接使用 Unix 域套接字；Windows 没有该机制。另外 `code` 配对码生成目前要求"先停止服务"。

新设计：

- **传输层**：`src/ipc.rs` 提供 `serve(state_dir, handler)`、`call(state_dir, request)`。
  - Unix：保留 `state/control.sock`（权限 0600），`UnixListener`/`UnixStream`，与原行为一致。
  - Windows：命名管道 `\\.\pipe\wetype-paste-<hash>`（`hash` 取规范化状态目录路径的哈希，避免不同 `--state` 冲突），用 `tokio::net::windows::named_pipe`（`ServerOptions::new().first_pipe_instance(true)`，逐连接创建实例）；管道默认仅本机、按当前用户 ACL 访问；拒绝远程客户端（不做远程管道）。
  - 两者共用同一套上层读写（NDJSON：每行一个 JSON 对象）。
- **协议升级为 JSON 行（双向流式）**：
  - 请求：`{"cmd":"status"}`、`{"cmd":"devices"}`、`{"cmd":"sync"}`、`{"cmd":"pair","code":"123456"}`、`{"cmd":"unbind","uin":123}`、`{"cmd":"code"}`、`{"cmd":"confirm","yes":true}`、`{"cmd":"cancel"}`、`{"cmd":"shutdown"}`、`{"cmd":"bridge","op":"enable|status|disable"}`、`{"cmd":"phones","op":"list|revoke","id":"..."}`。
  - 响应/事件：每行一个 JSON；简单命令一行结果后关闭；`code`/`pair` 支持多行事件（见下）。
- **`code` / `pair` 走守护进程**（不再需要停服务，三平台体验一致）：
  - `code`：CLI → `{"cmd":"code"}`；守护进程调用 `client.request_pairing_code()` → 发 `{"event":"code","code":"123456"}`；CLI 打印二维码/码；对端输入后 → 守护进程发 `{"event":"confirm","peer":"..."}`（除非 `--yes` 直接确认）→ CLI 终端询问并回 `{"cmd":"confirm","yes":true|false}` → 守护进程发 `{"event":"paired",...}` 并结束。
  - `pair <CODE>`：CLI → `{"cmd":"pair","code":"..."}`；守护进程 `client.join(code)` 并等待，成功后更新配对状态并立即触发一次同步；过程中收到对端进入确认阶段会发事件提示"等待对方确认"。
  - 配对期间同步循环继续运行（云客户端同一实例，需确认配对会话与拉取可并发；实现阶段用真实 `sim_peer` 验证；若 SDK 不允许并发，则在配对期间暂停同步拉取，配对结束恢复）。
- **关闭**：`{"cmd":"shutdown"}` 让守护进程优雅退出（移除控制套接字/IPC 资源）。Unix 上 SIGTERM/SIGINT 仍有效；Windows 上无 SIGTERM，安装/卸载/升级脚本通过 `wetype-paste stop`（即 IPC shutdown）或按进程路径终止。
- **CLI 回退**：守护进程未运行时，`pair`/`code`/`devices`/`status` 等仍可直接打开客户端执行（保留现有本地路径）；`run` 始终由守护进程/前台进程持有身份锁。
- 兼容性：当前无外部使用者依赖控制套接字文本协议；`sim_peer` 与 `main.rs` 同步更新即可，不保留旧文本协议。
- 依赖守护进程的命令（`phone`、`phones`、`stop`、`logs --follow`）：守护进程未运行时直接报错并给出当前平台的启动提示（Linux `systemctl --user start wetype-paste`；macOS `launchctl kickstart gui/$(id -u)/<label>`；Windows 重新运行 `wetype-paste-daemon.exe run` 或安装脚本）。带桥接的前台调试由 `run` 读 `config.json` 决定是否起桥接，不另设隐式开关。

### 4.3 状态目录、配置、设备名

| 项 | Linux | macOS | Windows |
|---|---|---|---|
| 状态目录默认 | `$XDG_STATE_HOME/wetype-paste`，否则 `~/.local/state/wetype-paste` | `~/Library/Application Support/wetype-paste` | `%LOCALAPPDATA%\wetype-paste` |
| 统一覆盖变量 | `WETYPE_PASTE_STATE` | 同左 | 同左 |
| 守护进程日志 | stdout → journald（systemd） | `状态目录/logs/daemon.log` | `状态目录/logs/daemon.log` |
| 自启动位置 | `~/.config/systemd/user/wetype-paste.service` | `~/Library/LaunchAgents/<label>.plist` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 值 `WeTypePaste` |
| 安装目录 | `~/.local/bin/wetype-paste` | `~/Library/Application Support/wetype-paste/bin/wetype-paste` + `~/.local/bin/wetype-paste` 符号链接 | `%LOCALAPPDATA%\Programs\wetype-paste\` |

- 目录权限：Unix 上状态目录 0700、敏感文件 0600（沿用 `storage.rs` 逻辑）；Windows 依赖用户目录 ACL。
- 配置文件：`状态目录/config.json`（非敏感）：`{ "bridge": { "enabled": false, "port": 17321, "bind": "0.0.0.0", "tls": true } }`。桥接的 token 哈希与已配对手机列表放 `状态目录/bridge.json`（权限 0600；token 只存哈希）；TLS 自签证书/私钥 `状态目录/bridge-cert.pem` / `bridge-key.pem`（私钥 0600）。
- 设备名默认：`<主机名>-<平台>`（`linux` / `macos` / `windows`）；`--name` 首次创建身份时指定；已有状态沿用 `identity.json` 中 `device_name`。主机名来源：Linux `/etc/hostname` 或 `HOSTNAME`；macOS `HOSTNAME`/`hostname` 命令；Windows `%COMPUTERNAME%`。

### 4.4 后台运行、信号与日志

- **进程模型**：一个守护进程 + 若干 CLI 调用。两个 bin 目标：
  - `wetype-paste`：控制台子系统，负责所有 CLI 命令与前台 `run`（调试用）。
  - `wetype-paste-daemon`：Windows 上设置 `#![windows_subsystem = "windows"]`（无控制台窗口），只接受 `run`（及内部参数）；Unix 上可编译为普通二进制或仅 Windows 构建该 bin（Cargo 条件编译 bin 较麻烦，可直接两平台都构建，Unix 下行为同 `wetype-paste run`）。
  - 两个 bin 共用 `src/lib.rs` 中的 `run_daemon()` 等逻辑。
- **Linux**：systemd 用户单元（`packaging/wetype-paste.service`），`ExecStart=%h/.local/bin/wetype-paste run --poll-interval 1`；`After/WantedBy=graphical-session.target`；`Restart=on-failure`；`session_env` 恢复 Wayland 环境变量。安装脚本 `systemctl --user enable --now wetype-paste`。
- **macOS**：LaunchAgent `~/Library/LaunchAgents/<label>.plist`：
  - `ProgramArguments = [<安装路径>/wetype-paste, run]`
  - `RunAtLoad = true`，`KeepAlive = true`（或按需 `SuccessfulExit=false` + 退出码约定），`ThrottleInterval = 5`
  - `LimitLoadToSessionType = Aqua`（只在图形登录会话加载，确保可访问剪贴板）
  - `StandardOutPath/StandardErrorPath` → `~/Library/Logs/wetype-paste/daemon.log`（或状态目录 logs）
  - 安装：`launchctl bootstrap gui/$(id -u) <plist>`；升级：`bootout` 后重新 `bootstrap`；卸载：`bootout` + 删除 plist。
- **Windows**：
  - 登录自启：`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下字符串值 `WeTypePaste = "\"%LOCALAPPDATA%\\Programs\\wetype-paste\\wetype-paste-daemon.exe\" run"`。使用当前用户交互式会话，剪贴板可用；**不使用 Windows 服务**（Session 0 服务无法访问用户桌面剪贴板）。
  - 启动后常驻无窗口；日志写 `%LOCALAPPDATA%\wetype-paste\logs\daemon.log`（简单轮转：启动时若 > 2 MiB 重命名为 `.1`）。
  - 控制台中文输出：CLI 启动时在 Windows 调用 `SetConsoleOutputCP(65001)`（或使用 UTF-16 控制台写入 API），避免旧版 cmd 乱码。
  - 单实例：守护进程持有身份锁；重复启动直接退出（exit code 0，避免启动项反复弹错）。安装脚本先通过 IPC `shutdown` 停止旧守护进程再替换二进制。
  - `wetype-paste logs`（可选新增）：打印日志文件路径，`--follow` 时 tail（Windows/macOS 直接读文件；Linux 提示用 `journalctl --user -u wetype-paste -f`）。
- **信号抽象**（`platform::shutdown_signal()` 或主循环里的 `platform::events()`）：
  - Unix：SIGINT/SIGTERM 退出；SIGUSR1 触发立即同步。
  - Windows：`tokio::signal::ctrl_c()`（前台调试用）；守护进程主要靠 IPC `shutdown` 退出；桥接/同步循环照常运行。
- **日志实现**：不引入重依赖。定义 `log_line(level, msg)` 写 stdout（Linux journald 捕获）或文件（Windows/macOS 守护进程）；CLI 原有 `println!` 保持不变。守护进程在 Windows/macOS 上把 stdout/stderr 也重定向/熄灭（无窗口时无 stdout），主要日志走文件。

---

## 5. 模式 B：手机无微信输入法时的共享方案（局域网网页桥接）

### 5.1 工作方式

1. 电脑（任意三平台）运行守护进程；用户执行 `wetype-paste phone` 开启桥接（首次会写配置并启动监听，之后随守护进程自启；守护进程未运行时会提示先启动服务）。
2. 守护进程监听局域网端口（默认 `0.0.0.0:17321`），打印一个**一次性加入二维码 + URL**（如 `https://192.168.1.23:17321/join?token=<一次性token>`）。
3. 手机扫码（或手输 URL）→ 浏览器提示自签证书风险（首次，点"继续访问"）→ 页面用一次性 token 换取本手机长期凭证（存浏览器 `localStorage`/Cookie，服务端只存哈希），之后直接打开页面自动重连。
4. 建 WebSocket 长连接：
   - **电脑 → 手机**：电脑剪贴板出现新文本 → 推给所有在线手机；页面收到后：在前台/允许时自动 `navigator.clipboard.writeText()`，否则高亮显示新内容 + "复制"按钮。
   - **手机 → 电脑**：用户点"读取剪贴板并发送"（`navigator.clipboard.readText()`）或粘贴文本框后点发送 → 电脑写系统剪贴板 → 回复"已写入电脑剪贴板"。
5. 电脑复制的文本在手机网页里可见并可一键复制；手机发送的文本直接成为电脑剪贴板，直接 Ctrl+V 即可粘贴，满足"手机复制的东西能在电脑直接粘贴，电脑复制的东西能在手机直接粘贴"。

### 5.2 交互与页面功能

- 单页应用（内嵌进二进制，`include_str!`，无需前端构建链），响应式，适配手机竖屏。
- 页面区块：
  - 连接状态：已连接电脑 `<设备名>` / 重连中 / 未授权（显示重新扫码提示）。
  - "来自电脑"卡片：最新文本（等宽保留换行、可选截断显示 2000 字符并提供"查看全文"）+ 时间 + "复制到手机剪贴板"按钮；新消息到达时高亮/提示。
  - "发送到电脑"：按钮"读取手机剪贴板并发送"（主操作）+ 文本域（可手动粘贴/编辑后"发送"）+ 字符计数（≤ 1 MiB）。
  - 可选最近 5 条记录（仅页面内存，不落盘；刷新即清空）。
- 页面降级策略：
  - 安全上下文/API 不可用 → 隐藏"读取剪贴板"按钮，保留手动粘贴发送与复制按钮（复制用 `execCommand('copy')` 兜底，选中文本引导）。
  - 写剪贴板被拒 → 显示"已收到，点此复制"按钮。
  - WebSocket 断开 → 自动重连（1s/2s/5s 退避），恢复后请求最新一条电脑剪贴板（仅在线最新值）。
- 二维码与文本：`wetype-paste phone` 打印终端二维码 + URL；也写 `--json` 输出（便于脚本/自测）。终端宽度不足或编码不支持时仍打印 URL。

### 5.3 配对、token 与安全

- 一次性加入 token：128 bit 随机；有效期 5 分钟，成功加入即失效；每次 `wetype-paste phone` 可重新生成。
- 手机长期凭证：加入成功后生成 256 bit 随机 token，服务端存 SHA-256 哈希 + 手机标识（UA 摘要/自定义名，默认"手机-xxxx"）；浏览器存 `localStorage`（或 HttpOnly Cookie；WS 鉴权用首包 `hello` 携带 token，避免 Cookie 对 WS 的跨端口差异）。可多台手机（上限如 8，可配）。
- `wetype-paste phones`：列出已加入手机（id、加入时间、最后在线、UA 简写）；`wetype-paste phones revoke <id>`：吊销并断开连接。
- 传输：默认 TLS（自签，rcgen 生成 RSA/ECDSA 证书，含主机局域网 IP SAN；持久化到状态目录，重启不换证书）。自签证书浏览器会警告，文档给出"高级 → 继续前往"指引；也提供 `--no-tls` 明文模式（用于自签页面被浏览器限制剪贴板 API 的环境，此时页面自动走手动粘贴/复制）。支持 `--tls-cert/--tls-key` 使用用户自己的证书（例如 mkcert 本地 CA 已安装到手机）。
- 只监听局域网/用户指定的绑定地址；不提供公网中继。默认端口可配（`--port`，0 表示随机并写入配置）；打印 QR 时选择本机合适的私网 IPv4（过滤 loopback、link-local、docker/utun 等虚拟网卡），多候选时打印主候选 + 提示 `--host` 手选。
- 限流与上限：WS 消息 ≤ 1 MiB；每手机每秒最多如 5 条，超出拒绝并提示；连接总数上限；未鉴权连接 5 秒内无 `hello` 则断开。
- 剪贴板隐私：电脑→手机只推"当前最新"文本，不落盘历史；手机→电脑成功后不额外保存；日志不打印剪贴板内容（只打印长度/事件类型/设备 id）。`--state` 目录权限保护 token 哈希与 TLS 私钥。
- 电脑防火墙：Windows 首次监听会弹"Windows 安全中心警报（专用网络）"需允许，或 `install.ps1` 可选创建入站规则（需管理员）；macOS 首次弹"是否允许传入连接"；Linux 视发行版防火墙放行 17321/tcp。文档写清。

### 5.4 协议草案（JSON，v1）

WS 建连后首包（客户端 → 服务端）：

```json
{"type":"hello","v":1,"token":"<长期token或一次性join token>","device":{"name":"Pixel 8","ua":"..."}}
```

服务端 →：

```json
{"type":"welcome","v":1,"device_id":"ph_ab12cd","pc_name":"MyPC","latest":{"id":"...","text":"...","ts":1730000000000}}
```

电脑 → 手机（新剪贴板）：

```json
{"type":"clip","id":"c_42","text":"你好\n世界","ts":1730000000123,"origin":"pc"}
```

手机 → 电脑（发送）：

```json
{"type":"send","req_id":"r_7","text":"来自手机的文本"}
```

电脑回执：

```json
{"type":"ack","req_id":"r_7","ok":true}
```

错误：`{"type":"error","code":"too_large|rate_limited|unauthorized|write_failed","message":"..."}`；心跳：WS ping/pong 或应用层 `{"type":"ping"}`（每 25 s）。

HTTP 端点：

- `GET /`：手机页面（需 token 或页面内输入）；
- `GET /join?token=...`：加入页（一次性 token；返回页面并由页面调用 `/api/join` 换长期 token，避免 token 出现在后续请求）；
- `POST /api/join`：`{join_token, device}` → `{device_token, device_id}`；
- `GET /health`：仅返回 `{"ok":true,"version":"0.3.0"}`（不泄露状态）；
- `GET /qrcode` 不必需（终端输出即可）。

内嵌前端文件（`bridge/assets/`）：`index.html`、`app.js`、`app.css`，无外部 CDN 依赖（局域网手机可能无外网也能工作）。

### 5.5 与现有云端模式（模式 A）及 PC 官方微信输入法的关系

- 模式 B 启用 `bridge.enabled=true` 后，守护进程在 `SyncEngine` 中注册桥接通道；**不要求也不自动加入云端剪贴板组**。未配对时也能用模式 B。
- 模式 A 已配对时：云组远端文本 → 写系统剪贴板 → 桥接分发到手机网页；手机网页发来的文本 → 写系统剪贴板 → 云组发送（若已配对）。两端都能用，回声抑制保证不循环。
- 电脑上已装官方微信输入法：它自己读写系统剪贴板；
  - 用户复制 → 官方输入法若已加入云组会同步给它的设备；本工具同时看到系统剪贴板变化，推给手机网页。
  - 手机网页发送 → 写系统剪贴板；官方输入法若监听本机剪贴板变化会把它当本机复制同步到其云组（行为等同用户在电脑上复制了一段文本）。
  - 若官方输入法收到其云组远端内容并写入系统剪贴板 → 本工具检测到变化，推给手机网页。
  - 两边不共享任何身份/配对状态，无冲突；唯一注意：不要让本工具也去配对同一个官方云组，避免重复发送。

### 5.6 手机端增强（可选，后续）

- Android Chrome：支持 `manifest` + `share_target`（需安装为 PWA 且证书受信任）把文字从其他 App 分享到本页；或用户用 HTTP Shortcuts/Tasker 等在局域网内自动读剪贴板（受 Android 10+ 限制，多数仍需键盘/无障碍）。
- iOS：提供"快捷指令"配方（获取剪贴板 → POST 到电脑 `/api/clip` 带 token；可用于分享表单/小组件/锁屏），能实现点一下发送；系统不允许后台自动读剪贴板。
- 原生 App（Android 前台服务/输入法；iOS 键盘扩展）：真正后台自动，属于独立产品，不在本期。

---

## 6. 安装、分发与 CI/CD

### 6.1 用户安装流程

**Linux（systemd 用户会话）**

```sh
curl -fsSL https://raw.githubusercontent.com/OWNER/wetype-paste/main/packaging/install.sh | sh
```

- 识别 `uname -s`/`uname -m`，从 GitHub Releases 下载对应 `tar.gz`，校验 `SHA256SUMS`，解压到 `~/.local/bin/wetype-paste`，安装 systemd 单元，`daemon-reload`，`enable --now`，启动守护进程。
- 若在源码仓库内运行 `./packaging/install.sh` 且带了 `--from-source`：`cargo build --release --locked`（自动加 `--features wx-ime-sdk/vendored-openssl` 或使用系统 OpenSSL？源码构建默认系统 OpenSSL 以减小编译时间，文档说明要求；CI 发布产物统一 vendored）。

**macOS**

```sh
curl -fsSL https://raw.githubusercontent.com/OWNER/wetype-paste/main/packaging/install.sh | sh
```

- 同一脚本识别 Darwin，下载 `macos-universal.tar.gz`（lipo 合并 x86_64+arm64），安装到 `~/Library/Application Support/wetype-paste/bin/`，建 `~/.local/bin/wetype-paste` 软链接（`~/.local/bin` 不在 PATH 时提示）；写 LaunchAgent plist 并 `launchctl bootstrap gui/$UID`；首次可能弹防火墙/证书提示。
- 不请求 sudo。

**Windows（PowerShell）**

```powershell
irm https://raw.githubusercontent.com/OWNER/wetype-paste/main/packaging/install.ps1 | iex
```

- 下载 `windows-x64.zip`，`Unblock-File`，解压到 `%LOCALAPPDATA%\Programs\wetype-paste\`（含 `wetype-paste.exe`、`wetype-paste-daemon.exe`）。
- 把目录加入用户 PATH（`HKCU\Environment`，并广播 `WM_SETTINGCHANGE`）；写 `HKCU\...\Run` 自启项；通过 IPC 停止旧守护进程后启动新的隐藏守护进程；打印下一步（新开终端后 `wetype-paste --help`）。
- 可选参数 `-NoStart`、`-Source`（需 Rust 工具链）、`-Firewall`（添加专用网络入站规则，需管理员）。
- 若脚本经 `irm` 下载：GitHub 原始文件无 MOTW 时可直接执行；下载的 zip 中 exe 调 `Unblock-File` 解除阻断（SmartScreen 仍可能对未签名 exe 首次联网提示，文档说明可选代码签名）。

**验证安装**

```sh
wetype-paste --version
wetype-paste status          # 各平台输出本机设备名、是否配对、桥接是否启用
```

**配对/使用（各平台一致）**

- 手机有微信输入法：`wetype-paste pair 123456`（手机显示码）或 `wetype-paste code`（电脑显示码，守护进程运行时也可用）。
- 手机无微信输入法：`wetype-paste phone` 打印二维码/URL；手机扫码打开网页即可。

### 6.2 安装脚本行为清单

| 项 | Linux | macOS | Windows |
|---|---|---|---|
| 下载与校验 | tar.gz + SHA256 | tar.gz + SHA256 | zip + SHA256 |
| 安装位置 | `~/.local/bin` | `~/Library/Application Support/wetype-paste/bin` + 链接 | `%LOCALAPPDATA%\Programs\wetype-paste` |
| 自启动 | systemd user unit | LaunchAgent | HKCU Run 值 |
| 启动/重启 | `systemctl --user enable --now` / `restart` | `launchctl bootout` + `bootstrap` + `kickstart` | IPC `shutdown` → `Start-Process -WindowStyle Hidden` |
| 卸载 | `uninstall.sh`：`disable --now`、删 unit、删二进制、可选 `--purge` 删状态 | `uninstall.sh`：`bootout`、删 plist、删程序与链接、可选 `--purge` | `uninstall.ps1`：停守护进程、删 Run 值、清 PATH、删程序目录、可选 `-Purge` 删状态 |
| 依赖检查 | Wayland/X11 工具提示 | pbcopy/pbpaste 系统自带 | 无（原生 Win32） |
| 幂等/升级 | 重复运行即升级，保留状态目录 | 同左 | 同左 |
| 非交互 | 支持 `--yes`；root 运行时警告（不装系统级） | 同左 | 支持 `-Yes` |

### 6.3 GitHub Actions 构建矩阵与产物

- **CI（`.github/workflows/ci.yml`）**：push/PR 触发
  - `fmt`（cargo fmt --check，Linux）
  - `clippy`（三平台，`-D warnings`）
  - `test` 矩阵：`ubuntu-22.04`、`macos-14`、`windows-2022` 上 `cargo test --release --locked`（不依赖剪贴板/外网的测试；涉及剪贴板或官方服务的标 `#[ignore]` 或 CI 条件跳过）
  - 编译检查：`cargo check --locked --all-targets`（三平台）
  - `protoc`: `arduino/setup-protoc@v3`（固定版本，如 25.x）
  - OpenSSL：Linux CI 用系统包（`libssl-dev`）；Windows/macOS 用 `--features vendored-openssl`（Windows runner 确认 perl/nasm，若缺则 `choco install nasm strawberry-perl`）
- **发布（`.github/workflows/release.yml`）**：推 tag `v*` 触发
  - 构建矩阵（均为原生 runner，避免交叉编译工具链麻烦）：
    | 目标 | runner | 产物 |
    |---|---|---|
    | `x86_64-unknown-linux-gnu` | `ubuntu-22.04` | `wetype-paste-<ver>-linux-x86_64.tar.gz`（glibc ≥ 2.35 基线） |
    | `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm`（公开仓库可用）或交叉编译 | `...-linux-aarch64.tar.gz` |
    | `aarch64-apple-darwin` + `x86_64-apple-darwin` | `macos-14`（Xcode 可同时编两架构；或两 runner 后 `lipo` 合并） | `...-macos-universal.tar.gz` |
    | `x86_64-pc-windows-msvc` | `windows-2022` | `...-windows-x86_64.zip`（两个 exe） |
  - 全部启用 `--features vendored-openssl`（根 Cargo.toml 增加转发 feature），`--locked`。
  - 生成 `SHA256SUMS`，用 `softprops/action-gh-release` 或 `gh release create` 上传；tag 即版本号（`Cargo.toml` version 保持一致）。
  - 可选：macOS ad-hoc `codesign --force --sign -`；正式 Developer ID + 公证需 Apple 凭证（后续）。
  - Linux glibc 兼容性：`ubuntu-22.04` 构建依赖 glibc 2.35；如需更老基线用 `ubuntu-20.04`（若 runner 尚可用）或 zigbuild/musl；文档写明支持基线。
- 产物内容：二进制、`README.md`、`LICENSE`、`THIRD_PARTY.md`（更新新增依赖）。

### 6.4 仓库发布准备

- 安装脚本中的仓库路径：用变量 `WETYPE_PASTE_REPO="${WETYPE_PASTE_REPO:-OWNER/wetype-paste}"` 与 `RELEASES_URL`（实现时填入真实 `OWNER/REPO` 或由发布流程替换；先在文档留占位）。另留 `WETYPE_PASTE_DOWNLOAD_BASE` 环境变量覆盖下载基址，便于镜像源。
- 现状核对：当前目录不是 git 仓库，发布前需 `git init`、在 GitHub 建仓库并推送；`.github/workflows/*` 只有在推送后才能实际跑 CI。
- `.gitignore` 保持排除 `target/`、状态目录等；`Cargo.lock` 提交（bin 项目）。
- `THIRD_PARTY.md` 增补：`axum`、`rcgen`、`qrcode`、`windows-sys`（MIT/Apache-2.0 许可）等；根 `LICENSE` 保持 MIT，vendor 保持 Apache-2.0 + 其 LICENSE。
- README 重写为三平台说明（安装、配对、模式 A/B、常见问题、卸载）；保留协议/逆向文档索引。

---

## 7. CLI 变更汇总

| 命令 | 现状 | 变更 |
|---|---|---|
| `wetype-paste run` | Linux 前台/服务运行 | 三平台通用；增加 `--log-file`、`--quiet` 供自启动；保留 `--interval/--poll-interval/--send-current` |
| `wetype-paste pair <CODE>` | 服务运行时走控制通道 | 跨平台 IPC；不变 |
| `wetype-paste code [--yes]` | 需先停服务 | 改为优先经运行中守护进程生成（不需停服务）；守护进程未运行时本地回退 |
| `wetype-paste devices` / `status` / `sync-now` / `unbind` | 控制通道/本地 | 跨平台 IPC；`status` 增加桥接状态与手机数量 |
| `wetype-paste phone` | 新增 | 开启/查询桥接并打印 URL + 二维码（`--json`、`--no-tls`、`--host`、`--port`、`--rotate-token`） |
| `wetype-paste phones` | 新增 | 列出已加入手机；`phones revoke <ID>` 吊销 |
| `wetype-paste stop` / `restart` | 新增（可选） | 通过 IPC `shutdown` 停止守护进程（Windows 脚本需要；Unix 也可用） |
| `wetype-paste logs` | 新增（可选） | macOS/Windows 输出日志路径，`--follow` 跟踪；Linux 提示 journalctl |
| `wetype-paste --version` | 未明确 | 新增，打印版本与平台 |
| `--state DIR` / `--name NAME` | 有 | 跨平台默认值；`--name` 默认 `<hostname>-<os>` |

帮助文本与错误提示去除 Linux 专用文案，按当前平台显示（systemd / launchctl / PowerShell）。

---

## 8. 代码改动清单

| 文件 | 操作 | 内容 |
|---|---|---|
| `Cargo.toml` | 改 | 描述改为跨平台；新增 `[[bin]] wetype-paste-daemon`；target 依赖（windows-sys）；bridge 依赖（axum、tokio-rustls、rcgen、qrcode 等）；feature `vendored-openssl` 转发 |
| `src/lib.rs` | 新增 | 导出模块、`run_daemon()` 入口，供两个 bin 复用 |
| `src/main.rs` | 改 | 保留 CLI；控制调用改用 `ipc`；状态目录/设备名改用 `platform`；新增 phone/phones/stop/logs/version；平台化提示 |
| `src/bin/wetype-paste-daemon.rs` | 新增 | Windows `#![windows_subsystem = "windows"]`；调用 `wetype_paste::run_daemon()` |
| `src/ipc.rs` | 新增 | NDJSON 双向协议；Unix socket / Windows named pipe；`serve`/`call`；命令处理接线（可放在 sync.rs 中） |
| `src/platform/mod.rs` | 新增 | 状态目录、配置路径、默认设备名、信号/退出、控制台编码初始化、日志文件 |
| `src/platform/clipboard/mod.rs` | 新增 | `Backend`/`read_text`/`write_text` 抽象与 detect |
| `src/platform/clipboard/linux.rs` | 新增（迁移） | 原 `src/clipboard.rs` 内容（Wayland/X11、受限捕获、stderr 临时文件修复） |
| `src/clipboard.rs` | 删除/转接 | 改为 `pub use platform::clipboard::*` 或移除并更新引用 |
| `src/platform/clipboard/windows.rs` | 新增 | Win32 剪贴板读写、序列号缓存、UTF-16、重试、CRLF↔LF |
| `src/platform/clipboard/macos.rs` | 新增 | pbpaste/pbcopy 子进程读写 |
| `src/sync.rs` | 改 | IPC v2（含 `code`/`shutdown`/bridge 命令）；`run()` 接入桥接事件与 `BridgeHub`；信号平台抽象；串行化剪贴板写入 |
| `src/bridge/mod.rs`、`server.rs`、`tls.rs`、`qr.rs`、`assets/*` | 新增 | 局域网桥接（HTTPS/WSS、加入/长期 token、手机页、限流、UUID、二维码） |
| `src/session_env.rs` | 保持（Linux cfg） | 确认在非 Linux 上不编译 |
| `examples/sim_peer.rs` | 改 | 适配新的 IPC（不再依赖 Unix socket 细节）；三平台可编译；保持现有 E2E 脚本语义 |
| `packaging/install.sh`、`uninstall.sh` | 改/新增 | Linux+macOS 一体化安装/卸载（下载 Release 或 `--from-source`）、自启动注册、幂等升级 |
| `packaging/install.ps1`、`uninstall.ps1` | 新增 | Windows 安装/卸载（下载 zip、PATH、HKCU Run、启动隐藏守护进程） |
| `packaging/wetype-paste.service` | 改 | 说明文字、ExecStart 兼容 |
| `packaging/wetype-paste.launchd.plist` | 新增 | LaunchAgent 模板（安装脚本替换路径/标签） |
| `.github/workflows/ci.yml`、`release.yml` | 新增 | 三平台 CI 与 tag 发布 |
| `README.md`、`docs/README.md`、`THIRD_PARTY.md` | 改 | 跨平台安装/使用、模式 A/B、验证范围、新依赖许可 |

---

## 9. 测试与验证计划

### 9.1 自动化（CI，三平台）

- 现有 11 项单元测试保持通过；新增：
  - 剪贴板纯逻辑单测：Windows UTF-16 编解码/CRLF 归一化（不依赖真实剪贴板，可在 Linux 上测试纯函数）；macOS/Linux 命令构造；`Backend::detect` 的平台分支（测试可注入环境变量）。
  - IPC：协议解析/序列化单测；Unix 上真实 socket 往返测试；Windows 上 named pipe 往返测试（CI）。
  - 状态目录/配置/设备名解析（各平台环境变量单测）。
  - 桥接：token 生成与校验、一次性 token 过期、加入流程、消息大小/限流、`origin`/回声去重、HTTP 路由（用本地回环 + 自签证书测试客户端，或仅测无 TLS 层）；不依赖真实手机。
  - 二维码不测图像，只测 URL 构造。
- 剪贴板真实读写测试：Linux（headless CI 无 Wayland/X11 时跳过）；Windows/macOS 视 runner 能力启用或标记为手动验收（避免 CI 不稳定）。
- E2E：Linux 上继续用 `sim_peer` + 真实系统剪贴板跑现有 6 项；三平台 CI 至少编译 `sim_peer` 并跑不依赖剪贴板+官方服务的部分（或全部手动）。官方服务相关 E2E 保持手动/本地执行，避免 CI 频繁请求外部服务。

### 9.2 手动验收清单（每个平台）

| # | 项目 | 预期 |
|---|---|---|
| 1 | 安装脚本干净系统执行 | 自动安装、自启、`status` 可查；重启登录后守护进程仍在 |
| 2 | 本机复制→读取 | 中文、英文、多行、空行、emoji、300 KB、>1 MiB 跳过、纯图片（不覆盖） |
| 3 | 模式 A 配对 | `pair`（手机显示码）与 `code`（电脑显示码，服务不停）均可完成；`devices`/`unbind` 正常 |
| 4 | 模式 B 配对 | `phone` 出二维码；手机扫码加入；`phones` 可见；`revoke` 后页面断开 |
| 5 | 模式 B 双端 | 电脑复制→手机页面显示并可复制；手机"读取并发送"→电脑剪贴板 ⌘V/Ctrl+V 得原文；手动粘贴发送也正常 |
| 6 | 与电脑官方微信输入法共存 | 官方输入法开启跨设备剪贴板（或关闭）时，本工具与手机网页照常工作，无循环重复 |
| 7 | 并发/边界 | 远端写入瞬间本机新复制 → 保留本机内容；剪贴板被其他程序占用时写入重试/失败提示 |
| 8 | 卸载 | 停止、自启移除、文件清理；`--purge` 清状态 |
| 9 | 升级 | 重跑安装脚本替换二进制并重启；状态与配对保留 |
| 10 | Windows 专项 | 无控制台窗口弹出；中文输出正常；PATH 新终端生效；防火墙提示；命名管道单实例 |
| 11 | macOS 专项 | LaunchAgent 登录自启、无 Gatekeeper 拦截（curl 安装）、pbcopy/pbpaste 正常、证书警告流程 |

### 9.3 本环境可验证范围（诚实说明）

- 本机为 Linux x86_64，具备 Rust 1.92 与 `protoc`：可在 Linux 上完成全部编码、单测、E2E、真实剪贴板验证。
- 无法在本机运行 Windows/macOS 二进制；它们的编译正确性由 CI（或用户机器）验证，运行行为由对应真机验收清单确认。实现阶段会尽量减少不可在本机验证的代码面积（把纯逻辑抽出来在本机测，平台 API 薄封装）。

---

## 10. 里程碑与并行分工（确认后执行）

粗估工作量：M1 约 2–3 人日，M2 约 1–2 人日，M3 约 1–2 人日，M4 约 3–5 人日，M5 约 1–2 人日。建议核心优先：M1 → M2/M3 并行 → M5，先发布跨平台核心 0.3.0；M4 可同批做，也可作为 0.4.0 二期。

| 阶段 | 内容 | 验证 | 并行建议 |
|---|---|---|---|
| M1 基础抽象 | `lib.rs` 拆分；`platform`（状态/名称/信号/日志）；`ipc`（Unix+Windows 管道、JSON 协议）；`sync` 接入新 IPC 与 `code/pair` 走守护进程 | Linux 全部测试 + `sim_peer` E2E；CI 三平台编译 | 主线（负责人）先做，后续平台与桥接依赖它 |
| M2 Windows 支线 | `windows.rs` 剪贴板；daemon bin；PS 安装/卸载脚本；CI Windows | Windows CI 编译 + 单测；真机清单 | 与 M3、M4 并行（写不相交文件） |
| M3 macOS 支线 | `macos.rs`；LaunchAgent 模板；安装脚本 Darwin 分支；universal 构建 | macOS CI + 真机清单 | 与 M2、M4 并行 |
| M4 手机网页桥接（可选扩展） | `bridge/`：HTTPS/WSS、token、页面、二维码、CLI `phone/phones`、与 SyncEngine 集成 | Linux 本地 curl/WS 测试、自签 TLS；真机浏览器验收 | 与 M2、M3 并行 |
| M5 发布与文档 | install/uninstall 完善、GitHub Actions release、README/THIRD_PARTY/验证范围 | 干跑 release 包（Linux）、CI 全绿 | 最后合流；负责人集成审查 |

> 并发实现时按文件边界切分（如 Windows 只改 `platform/clipboard/windows.rs`、`packaging/*.ps1`；macOS 只改 `macos.rs`、plist、脚本 Darwin 段；桥接只改 `bridge/`），避免写冲突；集成与最终测试由主线统一执行。

---

## 11. 风险与待确认决策

### 11.1 主要风险

1. **手机浏览器能力差异**：自签证书下部分浏览器可能限制 `navigator.clipboard`/PWA/Service Worker；页面必须有无剪贴板 API 的降级路径（已在 5.2 设计）。需要在真实 Android 与 iOS 上验证并微调文案/交互。
2. **Windows 剪贴板 API 细节**：剪贴板被占用、非文本格式、`OpenClipboard` 竞争、Windows 会话（锁屏/RDP）行为；已设计重试与错误语义，但只能真机/CI Windows 验证。
3. **Windows 防火墙/自启动**：专用网络放行提示、企业策略限制 HKCU Run；脚本需给出清晰日志与手动步骤。
4. **官方协议变动**：模式 A 依赖第三方服务行为，可能失效；模式 B 是自有局域网协议，不受官方变化影响，是更稳的通用兜底。
5. **局域网 IP 变动**：手机长期 token 绑定在 `https://IP:端口` 源上；DHCP 换 IP 后需重新扫码（建议路由器固定 IP）；文档写明。
6. **OpenSSL vendored 编译时间与工具链**：CI 三平台首次构建较慢；缓存 cargo；必要时检查 runner 是否带 Perl/NASM。
7. **iOS 体验上限**：iOS 浏览器无法后台读剪贴板，手机→电脑至少一次点按；如必须全自动，只能走 iOS 输入法/键盘扩展（超范围）。
8. **Windows 守护进程崩溃后不自拉起**：`HKCU\...\Run` 只在登录时启动，不像 systemd/LaunchAgent 会自动重启。若要求崩溃自愈，可改用任务计划程序（登录触发 + 失败重启）或加一个轻量看护进程；本期先用 Run，真机验收后按需要补。
9. **下载源可达性**：安装脚本从 GitHub Releases 取包，网络不通时安装失败；已预留 `WETYPE_PASTE_DOWNLOAD_BASE` 覆盖下载源，文档给出镜像用法。

### 11.2 需要你确认的决策（默认按推荐执行）

1. **是否本期包含模式 B（手机无微信输入法方案）**：采用"电脑跑局域网网页桥接、手机浏览器扫码即用（无需装 App）"，接受手机发送时点一次按钮、接收在页面打开时自动/可一键复制？（推荐：做，但排在跨平台核心 M1–M3+M5 之后；不需要该场景可整段去掉 M4。若要求全自动，需要另立原生 App/输入法项目。）
2. **电脑已有官方微信输入法时**：本工具不加入官方云端剪贴板组，只做系统剪贴板 ↔ 手机网页桥接；保留已配对时模式 A 独立工作。（推荐：是）
3. **安装方式**：三平台均用安装脚本从 GitHub Releases 下载预编译包并配置自启动；暂不做 MSI/Homebrew/AUR。（推荐：是）
4. **Windows 自启动**：当前用户 `HKCU\...\Run` + 无窗口 `wetype-paste-daemon.exe`（不使用系统服务）。（推荐：是）
5. **macOS 剪贴板实现**：先 `pbcopy`/`pbpaste`（简单稳妥），原生 NSPasteboard 作为后续优化；LaunchAgent 登录自启、无需 sudo。（推荐：是）
6. **桥接传输**：默认自签 HTTPS（页面带证书警告确认 + 剪贴板 API 可用），同时提供 `--no-tls` 降级与手动粘贴/复制回退；桥接默认关闭，由 `wetype-paste phone` 首次开启后持久化。（推荐：是）
7. **行尾规范**：跨平台内部/传输统一 LF，Windows 读写时 CRLF↔LF 转换。（推荐：是）
8. **GitHub 仓库名**：安装脚本下载地址需要 `OWNER/REPO`；请告知最终仓库名（默认先用 `OWNER/wetype-paste` 占位，你推送后可改）。

---

## 附：参考

- 当前协议与命令表：`docs/protocol.md`、`docs/cmd-table.md`、`docs/reverse-notes.md`
- 当前 README（验证范围/安装/配对）：`README.md`
- SDK 上游说明：`vendor/wx-ime-sdk/README.md`、`vendor/wx-ime-sdk/VENDORED.md`
