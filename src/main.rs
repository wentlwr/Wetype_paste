use anyhow::{anyhow, bail, Context, Result};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;
use wetype_paste::ipc;
use wetype_paste::platform;
use wetype_paste::sync::{self, SyncOptions};
use wx_ime_sdk::{Client, ClientOptions, Error as SdkError, PairingCode, PairingUpdate};

const DEFAULT_INTERVAL_MS: u64 = 400;
const DEFAULT_POLL_SECS: u64 = 1;
const CONTROL_CONNECT_TIMEOUT: Duration = Duration::from_millis(300);

const HELP: &str = "\
wetype-paste - 在设备组内同步剪贴板文字和图片，或通过网页桥接收发文字

用法:
  wetype-paste [全局选项] <命令> [选项]

命令:
  code [--yes]                 本机出码，手机微信输入法输入配对码加入（运行中的服务可代为出码）
  pair <CODE>                  提交手机微信输入法显示的六位配对码
  devices                      列出本机与已绑定的设备
  unbind --peer <UIN> [--yes]  解绑指定设备
  status                       查看本机身份、配对状态、剪贴板状态与手机桥接
  sync-now                     让后台服务立即拉取一次远端剪贴板
  run [选项]                   前台运行同步服务（自启动脚本调用的就是它）
  phone [选项]                 开启/查看局域网手机网页桥接（无需手机安装微信输入法）
  phones [revoke <ID>]         列出已加入桥接的手机，或吊销指定手机
  stop                         通过控制通道停止后台服务
  restart                      重启后台服务（systemd / launchctl / 守护进程 exe）
  logs                         显示守护进程日志位置
  version                      显示版本号

全局选项:
  --state DIR                  身份与状态目录（默认 WETYPE_PASTE_STATE，否则各平台默认目录）
  --name NAME                  设备在手机微信输入法中显示的名字（仅首次创建身份时生效）

run 选项:
  --interval MS                本地剪贴板轮询间隔（毫秒，默认 400）
  --poll-interval S            远端轮询兜底间隔（秒，默认 1）
  --send-current               启动时把当前剪贴板内容发送一次
  --lan-only                   仅局域网，不连接设备组服务
  --no-bridge                  不自动启动手机桥接，也不允许 phone 开启
  --log-file PATH              把日志写入文件（Windows/macOS 服务用）
  --quiet                      不输出到终端（仅配合 --log-file / 服务使用）

phone 选项:
  --json                       输出 JSON（供脚本/自测）
  --no-tls                     仅本次进程使用明文 HTTP（默认 HTTPS）
  --stop                       停止网页桥接并禁用下次自动启动
  --host ADDR                  指定监听地址（默认 0.0.0.0）
  --port N                     指定监听端口（默认 17321，0 表示随机）
  --rotate-token               重新生成一次性加入令牌（旧的加入链接作废）

配对方式:
  1) 手机装了微信输入法：手机显示配对码时在电脑运行 `wetype-paste pair CODE`；
     或电脑运行 `wetype-paste code`，在手机微信输入法里输入显示的配对码。
  2) 手机没装微信输入法：运行 `wetype-paste phone`，用手机扫描二维码打开网页即可。
";

#[derive(Debug, PartialEq, Eq)]
struct Args {
    state: PathBuf,
    name: Option<String>,
    command: Command,
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Code {
        yes: bool,
    },
    Pair {
        code: String,
    },
    Devices,
    Unbind {
        peer: u64,
        yes: bool,
    },
    Status,
    SyncNow,
    Run {
        interval: Duration,
        poll_interval: Duration,
        send_current: bool,
        bridge: bool,
        lan_only: bool,
        log_file: Option<PathBuf>,
        quiet: bool,
    },
    Phone {
        json: bool,
        no_tls: bool,
        stop: bool,
        host: Option<String>,
        port: Option<u16>,
        rotate: bool,
    },
    Phones,
    PhonesRevoke {
        id: String,
    },
    Stop,
    Restart,
    Logs,
    Help,
    Version,
}

fn main() {
    platform::prepare_session();
    if let Err(error) = real_main() {
        eprintln!("错误: {error:#}");
        std::process::exit(1);
    }
}

fn real_main() -> Result<()> {
    let args = parse(std::env::args())?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("创建 tokio 运行时失败")?;
    runtime.block_on(dispatch(args))
}

async fn dispatch(args: Args) -> Result<()> {
    match args.command {
        Command::Help => {
            println!("{HELP}");
            Ok(())
        }
        Command::Version => {
            println!(
                "wetype-paste {} ({})",
                env!("CARGO_PKG_VERSION"),
                platform::os_label()
            );
            Ok(())
        }
        Command::Run {
            interval,
            poll_interval,
            send_current,
            bridge,
            lan_only,
            log_file,
            quiet,
        } => {
            if let Some(path) = log_file.as_deref() {
                wetype_paste::logging::init_file(path, quiet)?;
            } else {
                wetype_paste::logging::init_stdout(quiet);
            }
            let daemon = wetype_paste::daemon::DaemonOptions {
                state: args.state,
                name: args.name,
                sync: SyncOptions {
                    local_interval: interval,
                    poll_interval,
                    send_current,
                    bridge,
                    lan_only,
                },
            };
            wetype_paste::daemon::run(daemon).await
        }
        Command::Code { yes } => {
            let name = sync::resolve_name(&args.state, args.name)?;
            code_command(&args.state, &name, yes).await
        }
        Command::Pair { code } => {
            let code = PairingCode::parse(code).map_err(|_| anyhow!("配对码必须是六位数字"))?;
            let name = sync::resolve_name(&args.state, args.name)?;
            pair_command(&args.state, &name, code).await
        }
        Command::Devices => {
            if let Some(reply) = control_request(&args.state, "devices").await? {
                print_devices(&reply);
                return Ok(());
            }
            let name = sync::resolve_name(&args.state, args.name)?;
            let client = open_client(&args.state, &name).await?;
            let reply = devices_json(&client).await?;
            print_devices(&reply);
            Ok(())
        }
        Command::Unbind { peer, yes } => unbind_command(&args.state, args.name, peer, yes).await,
        Command::Status => {
            if let Some(reply) = control_request(&args.state, "status").await? {
                print_status(&reply);
                return Ok(());
            }
            println!("后台服务: 未运行或控制通道不可用");
            if let Some(name) = sync::stored_device_name(&args.state)? {
                println!("本机: {name}（本地记录，未查询设备组）");
            } else {
                println!("本机身份: 尚未创建");
            }
            Ok(())
        }
        Command::SyncNow => match control_request(&args.state, "sync").await? {
            Some(_) => {
                println!("已通知服务立即同步。");
                Ok(())
            }
            None => bail!("后台服务未运行。先启动服务：{}", platform::service_hint()),
        },
        Command::Phone {
            json,
            no_tls,
            stop,
            host,
            port,
            rotate,
        } => {
            let mut options = serde_json::Map::new();
            if stop {
                options.insert("stop".into(), true.into());
            }
            if no_tls {
                options.insert("no_tls".into(), true.into());
            }
            if let Some(host) = host {
                options.insert("host".into(), host.into());
            }
            if let Some(port) = port {
                options.insert("port".into(), port.into());
            }
            if rotate {
                options.insert("rotate".into(), true.into());
            }
            let command = if options.is_empty() {
                "phone".to_string()
            } else {
                format!("phone {}", serde_json::Value::Object(options))
            };
            match control_request(&args.state, &command).await? {
                Some(reply) => {
                    if stop && !json {
                        println!("手机桥接已停止，并已关闭自动启动。");
                    } else {
                        print_phone_snapshot(&reply, json);
                    }
                    Ok(())
                }
                None => bail!(
                    "后台服务未运行。先启动服务：{}，再运行 `wetype-paste phone`。",
                    platform::service_hint()
                ),
            }
        }
        Command::Phones => match control_request(&args.state, "phones").await? {
            Some(reply) => {
                print_phones(&reply);
                Ok(())
            }
            None => bail!("后台服务未运行。先启动服务：{}", platform::service_hint()),
        },
        Command::PhonesRevoke { id } => {
            match control_request(&args.state, &format!("phones revoke {id}")).await? {
                Some(_) => {
                    println!("已吊销手机 {id}。");
                    Ok(())
                }
                None => bail!("后台服务未运行。先启动服务：{}", platform::service_hint()),
            }
        }
        Command::Stop => match control_request(&args.state, "shutdown").await? {
            Some(_) => {
                println!("已通知后台服务退出。");
                Ok(())
            }
            None => bail!("后台服务未运行。"),
        },
        Command::Restart => {
            ensure_registered_state(&args.state)?;
            #[cfg(windows)]
            if control_request(&args.state, "shutdown").await?.is_some() {
                wait_for_service(&args.state, false).await?;
            }
            platform::restart_daemon().with_context(|| {
                format!("重启后台服务失败。请运行：{}", platform::service_hint())
            })?;
            wait_for_service(&args.state, true).await?;
            println!("已重启后台服务。");
            Ok(())
        }
        Command::Logs => {
            let path = platform::daemon_log_path(&args.state);
            println!("日志文件: {}", path.display());
            if cfg!(target_os = "linux") {
                println!("Linux 服务日志也可用：journalctl --user -u wetype-paste -f");
            }
            Ok(())
        }
    }
}

fn ensure_registered_state(state: &Path) -> Result<()> {
    if state != platform::registered_state_dir() {
        bail!("restart 仅支持默认注册服务，未停止任何实例。自定义目录请用相同的 --state 参数执行 stop 和 run");
    }
    Ok(())
}

async fn wait_for_service(state: &Path, running: bool) -> Result<()> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let ready = matches!(control_request(state, "ping").await, Ok(Some(_)));
            if ready == running {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("等待后台服务切换状态超时，请检查日志")
}

async fn open_client(state: &Path, name: &str) -> Result<Client> {
    match Client::open(ClientOptions::new(state, name.to_string())).await {
        Ok(client) => Ok(client),
        Err(SdkError::IdentityInUse) => bail!(
            "后台服务正在使用身份目录 {}。\n{}",
            state.display(),
            platform::identity_in_use_hint()
        ),
        Err(error) => Err(error).context("打开身份失败"),
    }
}

/// 经控制通道发一条命令。服务未运行时返回 `None`。
async fn control_request(state: &Path, command: &str) -> Result<Option<serde_json::Value>> {
    let endpoint = sync::control_socket_path(state);
    let mut stream = match ipc::connect(&endpoint, CONTROL_CONNECT_TIMEOUT).await {
        Ok(stream) => stream,
        Err(_) => return Ok(None),
    };
    ipc::write_all(&mut stream, format!("{command}\n").as_bytes()).await?;
    let line = ipc::read_reply(&mut stream).await?;
    let line = line.trim();
    if line == "ok" {
        return Ok(Some(serde_json::json!({ "ok": true })));
    }
    if let Some(message) = line.strip_prefix("err ") {
        bail!("{message}");
    }
    if line.is_empty() {
        bail!("服务返回了空回复");
    }
    let value: serde_json::Value =
        serde_json::from_str(line).with_context(|| format!("无法解析服务回复: {line}"))?;
    Ok(Some(value))
}

fn confirm(question: &str) -> Result<bool> {
    use std::io::Write;
    if !std::io::stdin().is_terminal() {
        bail!("需要交互确认；请加 --yes 跳过确认");
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(matches!(line.trim(), "y" | "Y" | "yes"))
}

async fn code_command(state: &Path, name: &str, yes: bool) -> Result<()> {
    let endpoint = sync::control_socket_path(state);
    if let Ok(mut stream) = ipc::connect(&endpoint, CONTROL_CONNECT_TIMEOUT).await {
        return code_via_control(&mut stream, yes).await;
    }
    let client = open_client(state, name).await?;
    let mut session = client
        .request_pairing_code()
        .await
        .context("生成配对码失败")?;
    let code = session
        .code()
        .map(|code| code.expose().to_string())
        .unwrap_or_default();
    print_pairing_code(&code);
    loop {
        match session.next_update().await? {
            PairingUpdate::AwaitingPeer => {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            PairingUpdate::ConfirmationRequired {
                peer_name,
                peer_platform,
            } => {
                if yes
                    || confirm(&format!(
                        "「{peer_name}」（平台 {peer_platform}）请求与这台电脑配对，确认吗？"
                    ))?
                {
                    session.confirm().await.context("确认配对失败")?;
                } else {
                    let _ = session.cancel().await;
                    println!("已取消配对。");
                    return Ok(());
                }
            }
            PairingUpdate::Paired { peer, .. } => {
                println!("配对成功：{}（Uin {}）", peer.name, peer.uin.unwrap_or(0));
                println!("{}", platform::install_hint());
                return Ok(());
            }
            PairingUpdate::Expired => {
                bail!("配对码已过期，请重新运行 `wetype-paste code`。")
            }
            PairingUpdate::CodeUnavailable => {
                bail!("配对码已失效，请重新运行 `wetype-paste code`。")
            }
            PairingUpdate::Cancelled => bail!("配对已取消。"),
        }
    }
}

async fn code_via_control(stream: &mut ipc::BoxStream, yes: bool) -> Result<()> {
    ipc::write_all(
        stream,
        format!("code {}\n", if yes { "yes" } else { "no" }).as_bytes(),
    )
    .await?;
    loop {
        let line = ipc::read_reply(stream).await?;
        let event: serde_json::Value = serde_json::from_str(line.trim())
            .with_context(|| format!("无法解析服务回复: {}", line.trim()))?;
        match event["event"].as_str().unwrap_or("") {
            "code" => {
                let code = event["code"].as_str().unwrap_or("");
                print_pairing_code(code);
            }
            "confirm" => {
                let name = event["peer_name"].as_str().unwrap_or("未知设备");
                let platform = event["peer_platform"].as_u64().unwrap_or(0);
                if yes
                    || confirm(&format!(
                        "「{name}」（平台 {platform}）请求与这台电脑配对，确认吗？"
                    ))?
                {
                    ipc::write_all(stream, b"yes\n").await?;
                } else {
                    ipc::write_all(stream, b"no\n").await?;
                    println!("已取消配对。");
                    return Ok(());
                }
            }
            "paired" => {
                let name = event["peer"]["name"].as_str().unwrap_or("未知设备");
                let uin = event["peer"]["uin"].as_u64().unwrap_or(0);
                println!("配对成功：{name}（Uin {uin}）");
                return Ok(());
            }
            "expired" => bail!("配对码已过期，请重新运行 `wetype-paste code`。"),
            "cancelled" => bail!("配对已取消。"),
            "code_unavailable" => bail!("配对码已失效，请重新运行 `wetype-paste code`。"),
            "error" => bail!("{}", event["message"].as_str().unwrap_or("生成配对码失败")),
            other => bail!("未知的配对事件: {other}"),
        }
    }
}

fn print_pairing_code(code: &str) {
    println!();
    println!("在手机微信输入法里加入这台电脑：打开 微信输入法 → 设备 → 添加设备，输入配对码：");
    println!();
    println!("    {code}");
    println!();
    println!("配对码约 60 秒内有效，等待手机确认…");
}

async fn pair_command(state: &Path, name: &str, code: PairingCode) -> Result<()> {
    let code_text = code.expose().to_string();
    if let Some(reply) = control_request(state, &format!("pair {code_text}")).await? {
        print_pair_result(&reply);
        return Ok(());
    }
    let client = open_client(state, name).await?;
    let mut session = client.join(code).await.context("提交配对码失败")?;
    let (_, peer) = session.wait().await.context("配对失败")?;
    println!("配对成功：{}（Uin {}）", peer.name, peer.uin.unwrap_or(0));
    drop(session);
    client.shutdown().await?;
    if ensure_registered_state(state).is_err() || platform::restart_daemon().is_err() {
        println!("{}", platform::install_hint());
    }
    Ok(())
}

fn print_pair_result(reply: &serde_json::Value) {
    let name = reply["peer"]["name"].as_str().unwrap_or("未知设备");
    let uin = reply["peer"]["uin"].as_u64().unwrap_or(0);
    println!("配对成功：{name}（Uin {uin}）");
}

async fn unbind_command(state: &Path, name: Option<String>, peer: u64, yes: bool) -> Result<()> {
    let endpoint = sync::control_socket_path(state);
    let control_available = ipc::connect(&endpoint, CONTROL_CONNECT_TIMEOUT)
        .await
        .is_ok();
    if control_available {
        if !yes
            && !confirm(&format!(
                "确认解绑 Uin {peer}？解绑后该设备不再与这台电脑同步。"
            ))?
        {
            println!("已取消。");
            return Ok(());
        }
        if control_request(state, &format!("unbind {peer}"))
            .await?
            .is_some()
        {
            println!("已解绑 Uin {peer}。");
            return Ok(());
        }
    }
    let name = sync::resolve_name(state, name)?;
    let client = open_client(state, &name).await?;
    let local = client.local_device().await.context("查询本机失败")?;
    let devices = client.devices().await.context("查询设备列表失败")?;
    let Some(target) = devices.iter().find(|device| device.uin == peer) else {
        bail!(
            "设备列表里没有 Uin {peer}（本机 Uin {}）。运行 wetype-paste devices 查看。",
            local.uin
        );
    };
    if !yes
        && !confirm(&format!(
            "确认解绑 {}（Uin {}）？解绑后该设备不再与这台电脑同步。",
            target.name, target.uin
        ))?
    {
        println!("已取消。");
        return Ok(());
    }
    client.unbind(peer).await.context("解绑失败")?;
    let remaining = client.devices().await.context("解绑后复核失败")?;
    if remaining.iter().any(|device| device.uin == peer) {
        bail!("服务端仍返回 Uin {peer}，解绑未生效。");
    }
    println!("已解绑 {}（Uin {peer}）。", target.name);
    client.shutdown().await?;
    if ensure_registered_state(state).is_err() || platform::restart_daemon().is_err() {
        println!("{}", platform::install_hint());
    }
    Ok(())
}

async fn devices_json(client: &Client) -> Result<serde_json::Value> {
    let local = client.local_device().await.context("查询本机失败")?;
    let devices = client.devices().await.context("查询设备列表失败")?;
    let peers: Vec<serde_json::Value> = devices
        .iter()
        .filter(|device| device.uin != local.uin)
        .map(|device| {
            serde_json::json!({
                "uin": device.uin,
                "name": device.name,
                "platform": device.platform,
                "supports_file_transfer": device.supports_file_transfer,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "local": { "uin": local.uin, "name": local.name },
        "devices": peers,
    }))
}

fn print_status(status: &serde_json::Value) {
    println!("后台服务: 运行中");
    let name = status["local"]["name"].as_str().unwrap_or("未知");
    let uin = status["local"]["uin"].as_u64().unwrap_or(0);
    println!("本机: {name}（Uin {uin}）");
    if status["lan_only"].as_bool().unwrap_or(false) {
        println!("设备组: 已关闭（纯局域网模式）");
    } else if !status["online"].as_bool().unwrap_or(true)
        || !status["checked"].as_bool().unwrap_or(true)
    {
        println!("设备组: 连接中或暂时离线，配对状态待确认");
    } else if status["paired"].as_bool().unwrap_or(false) {
        println!("配对: 已配对（微信输入法剪贴板云端同步）");
        if let Some(clipboard) = status.get("clipboard") {
            if !clipboard.is_null() {
                println!(
                    "服务端剪贴板: 版本 {}，来自 Uin {}，消息类型 {}，有消息: {}，已消费: {}，已过期: {}",
                    clipboard["version"].as_u64().unwrap_or(0),
                    clipboard["from_uin"].as_u64().unwrap_or(0),
                    clipboard["kind"].as_u64().unwrap_or(0),
                    clipboard["has_message"].as_bool().unwrap_or(false),
                    clipboard["already_consumed"].as_bool().unwrap_or(false),
                    clipboard["expired"].as_bool().unwrap_or(false),
                );
            }
        }
    } else {
        println!("配对: 尚未配对");
    }
    if let Some(bridge) = status.get("bridge") {
        if bridge["running"].as_bool().unwrap_or(false) {
            println!(
                "手机桥接: 运行中 {}（已加入 {} 台手机）",
                bridge["url"].as_str().unwrap_or(""),
                bridge["phones"].as_u64().unwrap_or(0)
            );
        } else {
            println!("手机桥接: 未启动（在服务运行时执行 `wetype-paste phone` 开启）");
        }
    }
}

fn print_devices(reply: &serde_json::Value) {
    let name = reply["local"]["name"].as_str().unwrap_or("未知");
    let uin = reply["local"]["uin"].as_u64().unwrap_or(0);
    println!("本机: {name}（Uin {uin}）");
    let devices = reply["devices"].as_array().cloned().unwrap_or_default();
    if devices.is_empty() {
        println!("未绑定其他设备。");
        return;
    }
    println!("已绑定设备:");
    for device in devices {
        println!(
            "  - {}（Uin {}，平台 {}，文件传输: {}）",
            device["name"].as_str().unwrap_or("未知"),
            device["uin"].as_u64().unwrap_or(0),
            device["platform"].as_u64().unwrap_or(0),
            if device["supports_file_transfer"].as_bool().unwrap_or(false) {
                "支持"
            } else {
                "不支持"
            }
        );
    }
}

fn print_phone_snapshot(snapshot: &serde_json::Value, json: bool) {
    if json {
        match serde_json::to_string_pretty(snapshot) {
            Ok(pretty) => println!("{pretty}"),
            Err(_) => println!("{snapshot}"),
        }
        return;
    }
    let url = snapshot["url"].as_str().unwrap_or("");
    let join = snapshot["join_url"].as_str().unwrap_or("");
    let qr = snapshot["qr"].as_str().unwrap_or("");
    let tls = snapshot["tls"].as_bool().unwrap_or(true);
    println!(
        "手机桥接已启动（{}）",
        if tls { "自签 HTTPS" } else { "明文 HTTP" }
    );
    println!("在手机浏览器打开: {url}");
    let ttl = snapshot["token_expires_in"].as_u64().unwrap_or_default();
    println!("首次加入（一次性链接，剩余 {ttl} 秒）: {join}");
    if !qr.is_empty() {
        println!("\n{qr}\n");
    }
    if tls {
        println!("首次访问自签证书时，在浏览器警告页选择「高级 → 继续前往」。");
    }
    let phones = snapshot["phones"].as_array().cloned().unwrap_or_default();
    if phones.is_empty() {
        println!("尚未有手机加入；加入后运行 `wetype-paste phones` 查看。");
    } else {
        println!(
            "已加入的手机: {} 台（`wetype-paste phones` 查看）",
            phones.len()
        );
    }
}

fn print_phones(reply: &serde_json::Value) {
    if !reply["running"].as_bool().unwrap_or(false) {
        println!("手机桥接未启动。先运行 `wetype-paste phone`。");
        return;
    }
    let phones = reply["phones"].as_array().cloned().unwrap_or_default();
    if phones.is_empty() {
        println!("还没有手机加入。运行 `wetype-paste phone` 获取加入二维码。");
        return;
    }
    for phone in phones {
        println!(
            "  - {}（{}，{}，最后在线 {}）",
            phone["name"].as_str().unwrap_or("手机"),
            phone["id"].as_str().unwrap_or("?"),
            if phone["online"].as_bool().unwrap_or(false) {
                "在线"
            } else {
                "离线"
            },
            phone["last_seen"].as_u64().unwrap_or(0)
        );
    }
}

fn parse<I>(args: I) -> Result<Args>
where
    I: IntoIterator<Item = String>,
{
    let mut it = args.into_iter().skip(1);
    let mut positionals: Vec<String> = Vec::new();
    let mut state: Option<PathBuf> = None;
    let mut name: Option<String> = None;
    let mut yes = false;
    let mut peer: Option<u64> = None;
    let mut interval_ms: Option<u64> = None;
    let mut poll_secs: Option<u64> = None;
    let mut send_current = false;
    let mut no_bridge = false;
    let mut lan_only = false;
    let mut stop = false;
    let mut log_file: Option<PathBuf> = None;
    let mut quiet = false;
    let mut json = false;
    let mut no_tls = false;
    let mut host: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut rotate = false;

    while let Some(token) = it.next() {
        match token.as_str() {
            "--state" | "--name" | "--peer" | "--interval" | "--poll-interval" | "--log-file"
            | "--host" | "--port" => {
                let value = it.next().ok_or_else(|| anyhow!("选项 {token} 缺少参数"))?;
                match token.as_str() {
                    "--state" => state = Some(PathBuf::from(value)),
                    "--name" => name = Some(value),
                    "--peer" => {
                        peer = Some(
                            value
                                .parse::<u64>()
                                .with_context(|| format!("--peer 需要是数字 Uin: {value}"))?,
                        )
                    }
                    "--interval" => {
                        let ms: u64 = value
                            .parse()
                            .with_context(|| format!("--interval 需要是毫秒数: {value}"))?;
                        if ms == 0 {
                            bail!("--interval 必须大于 0");
                        }
                        interval_ms = Some(ms);
                    }
                    "--poll-interval" => {
                        let secs: u64 = value
                            .parse()
                            .with_context(|| format!("--poll-interval 需要是秒数: {value}"))?;
                        if secs == 0 {
                            bail!("--poll-interval 必须大于 0");
                        }
                        poll_secs = Some(secs);
                    }
                    "--log-file" => log_file = Some(PathBuf::from(value)),
                    "--host" => host = Some(value),
                    "--port" => {
                        port =
                            Some(value.parse::<u16>().with_context(|| {
                                format!("--port 需要是 0-65535 的数字: {value}")
                            })?)
                    }
                    _ => unreachable!(),
                }
            }
            "--yes" | "-y" => yes = true,
            "--send-current" => send_current = true,
            "--no-bridge" => no_bridge = true,
            "--lan-only" => lan_only = true,
            "--stop" => stop = true,
            "--quiet" | "-q" => quiet = true,
            "--json" => json = true,
            "--no-tls" => no_tls = true,
            "--rotate-token" => rotate = true,
            "--help" | "-h" => {
                positionals = vec!["help".to_string()];
                break;
            }
            "--version" | "-V" => {
                positionals = vec!["version".to_string()];
                break;
            }
            other if other.starts_with('-') => bail!("未知选项: {other}"),
            other => positionals.push(other.to_string()),
        }
    }

    let state = state.unwrap_or_else(platform::default_state_dir);
    let (command_word, rest) = positionals
        .split_first()
        .ok_or_else(|| anyhow!("缺少命令。运行 `wetype-paste --help` 查看用法。"))?;
    let rest: Vec<String> = rest.to_vec();
    if lan_only && (command_word != "run" || no_bridge || send_current) {
        bail!("--lan-only 仅用于 run，不能与 --send-current 或 --no-bridge 同时使用");
    }
    if stop && (command_word != "phone" || rotate || no_tls || host.is_some() || port.is_some()) {
        bail!("用法: wetype-paste phone --stop [--json]");
    }
    let command = match command_word.as_str() {
        "help" => Command::Help,
        "version" => Command::Version,
        "code" => {
            if !rest.is_empty() {
                bail!("code 不接受额外参数");
            }
            Command::Code { yes }
        }
        "pair" => {
            if rest.len() != 1 {
                bail!("用法: wetype-paste pair <六位配对码>");
            }
            Command::Pair {
                code: rest[0].clone(),
            }
        }
        "devices" => {
            if !rest.is_empty() {
                bail!("devices 不接受额外参数");
            }
            Command::Devices
        }
        "unbind" => {
            if !rest.is_empty() {
                bail!("unbind 不接受额外位置参数，使用 --peer <UIN> 指定设备");
            }
            let peer = peer.ok_or_else(|| anyhow!("unbind 需要 --peer <UIN>"))?;
            Command::Unbind { peer, yes }
        }
        "status" => {
            if !rest.is_empty() {
                bail!("status 不接受额外参数");
            }
            Command::Status
        }
        "sync-now" => {
            if !rest.is_empty() {
                bail!("sync-now 不接受额外参数");
            }
            Command::SyncNow
        }
        "run" => {
            if !rest.is_empty() {
                bail!("run 不接受额外位置参数");
            }
            Command::Run {
                interval: Duration::from_millis(interval_ms.unwrap_or(DEFAULT_INTERVAL_MS)),
                poll_interval: Duration::from_secs(poll_secs.unwrap_or(DEFAULT_POLL_SECS)),
                send_current,
                bridge: !no_bridge,
                lan_only,
                log_file,
                quiet,
            }
        }
        "phone" => {
            if !rest.is_empty() {
                bail!("phone 不接受额外位置参数");
            }
            Command::Phone {
                json,
                no_tls,
                stop,
                host,
                port,
                rotate,
            }
        }
        "phones" => match rest.as_slice() {
            [] => Command::Phones,
            [verb, id] if verb == "revoke" => Command::PhonesRevoke { id: id.clone() },
            _ => bail!("用法: wetype-paste phones [revoke <ID>]"),
        },
        "stop" => {
            if !rest.is_empty() {
                bail!("stop 不接受额外参数");
            }
            Command::Stop
        }
        "restart" => {
            if !rest.is_empty() {
                bail!("restart 不接受额外参数");
            }
            Command::Restart
        }
        "logs" => {
            if !rest.is_empty() {
                bail!("logs 不接受额外参数");
            }
            Command::Logs
        }
        other => bail!("未知命令: {other}"),
    };
    Ok(Args {
        state,
        name,
        command,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Args> {
        let mut all = vec!["wetype-paste".to_string()];
        all.extend(args.iter().map(|arg| arg.to_string()));
        parse(all)
    }

    #[test]
    fn run_defaults_to_fast_polling() {
        let args = parse_strs(&["run"]).unwrap();
        match args.command {
            Command::Run {
                interval,
                poll_interval,
                bridge,
                send_current,
                ..
            } => {
                assert_eq!(interval, Duration::from_millis(400));
                assert_eq!(poll_interval, Duration::from_secs(1));
                assert!(bridge);
                assert!(!send_current);
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn run_accepts_custom_poll_interval() {
        let args = parse_strs(&["run", "--poll-interval", "3", "--interval", "250"]).unwrap();
        match args.command {
            Command::Run {
                interval,
                poll_interval,
                ..
            } => {
                assert_eq!(interval, Duration::from_millis(250));
                assert_eq!(poll_interval, Duration::from_secs(3));
            }
            other => panic!("unexpected command: {other:?}"),
        }
    }

    #[test]
    fn pair_takes_one_code() {
        let args = parse_strs(&["pair", "123456"]).unwrap();
        assert_eq!(
            args.command,
            Command::Pair {
                code: "123456".to_string()
            }
        );
        assert!(parse_strs(&["pair"]).is_err());
        assert!(parse_strs(&["pair", "123456", "extra"]).is_err());
    }

    #[test]
    fn zero_intervals_are_rejected() {
        assert!(parse_strs(&["run", "--interval", "0"]).is_err());
        assert!(parse_strs(&["run", "--poll-interval", "0"]).is_err());
    }

    #[test]
    fn privacy_options_are_not_silently_dropped() {
        assert!(matches!(
            parse_strs(&["run", "--lan-only"]).unwrap().command,
            Command::Run { lan_only: true, .. }
        ));
        assert!(parse_strs(&["run", "--lan-only", "--send-current"]).is_err());
        assert!(parse_strs(&["phone", "--stop", "--no-tls"]).is_err());
        assert!(
            ensure_registered_state(&tempfile::tempdir().unwrap().path().join("custom")).is_err()
        );
    }

    #[test]
    fn code_passes_yes_flag() {
        let args = parse_strs(&["code", "--yes"]).unwrap();
        assert_eq!(args.command, Command::Code { yes: true });
        let args = parse_strs(&["code"]).unwrap();
        assert_eq!(args.command, Command::Code { yes: false });
    }

    #[test]
    fn unknown_flag_is_rejected() {
        assert!(parse_strs(&["--bogus"]).is_err());
        assert!(parse_strs(&["run", "--bogus"]).is_err());
    }
}
