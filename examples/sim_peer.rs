//! 本地模拟第二台设备，用于在没有手机的情况下验证双向同步。
//!
//! 用法：
//!   cargo run --release --example sim_peer -- pair A_STATE B_STATE
//!   cargo run --release --example sim_peer -- devices B_STATE
//!   cargo run --release --example sim_peer -- send B_STATE '文字'
//!   cargo run --release --example sim_peer -- recv B_STATE [超时秒数]
//!
//! A_STATE 之后交给 `wetype-paste run --state A_STATE` 使用；B_STATE 代表手机端。
//! 两台模拟设备使用独立的匿名身份，不会影响真实设备组。

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};
use wx_ime_sdk::{Client, ClientOptions, ClipboardContent, PairingCode, PairingUpdate};

const HELP: &str = "\
sim_peer - WeType Paste 本地模拟设备

用法:
  sim_peer pair A_STATE B_STATE [NAME_A] [NAME_B]
  sim_peer devices STATE
  sim_peer send STATE TEXT | --stdin
  sim_peer recv STATE [TIMEOUT_SECONDS]
";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("pair") => pair(&args).await,
        Some("devices") => devices(&args).await,
        Some("send") => send(&args).await,
        Some("recv") => recv(&args).await,
        _ => {
            print!("{HELP}");
            Ok(())
        }
    }
}

fn stored_name(state: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(state.join("identity.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value
        .get("device_name")
        .and_then(|name| name.as_str())
        .map(str::to_string)
}

async fn open_or_create(state: &str, fallback_name: &str) -> Result<Client> {
    let name = stored_name(Path::new(state)).unwrap_or_else(|| fallback_name.to_string());
    Ok(Client::open(ClientOptions::new(state, name)).await?)
}

async fn pair(args: &[String]) -> Result<()> {
    let a_state = args.get(1).context("缺少 A_STATE")?;
    let b_state = args.get(2).context("缺少 B_STATE")?;
    let a_name = args
        .get(3)
        .cloned()
        .unwrap_or_else(|| "WeType-Paste-Sim-A".to_string());
    let b_name = args
        .get(4)
        .cloned()
        .unwrap_or_else(|| "WeType-Paste-Sim-B".to_string());

    let a = open_or_create(a_state, &a_name).await?;
    let b = open_or_create(b_state, &b_name).await?;
    let local_a = a.local_device().await?;
    let local_b = b.local_device().await?;
    println!("A: {} (Uin {})", local_a.name, local_a.uin);
    println!("B: {} (Uin {})", local_b.name, local_b.uin);

    {
        let mut issuer = a.request_pairing_code().await?;
        let code = issuer
            .code()
            .context("出码方没有拿到配对码")?
            .expose()
            .to_string();
        println!("配对码: {code}");

        let mut joiner = b.join(PairingCode::parse(code)?).await?;
        loop {
            match issuer.next_update().await? {
                PairingUpdate::AwaitingPeer => {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                }
                PairingUpdate::ConfirmationRequired { peer_name, .. } => {
                    println!("确认加入设备: {peer_name}");
                    let (group, peer) = issuer.confirm().await?;
                    println!(
                        "A 已配对: {}，组内 {} 台设备",
                        peer.name,
                        group.devices.len()
                    );
                    break;
                }
                PairingUpdate::Paired { .. } => break,
                PairingUpdate::CodeUnavailable => bail!("配对码不可用"),
                PairingUpdate::Expired => bail!("配对码已过期"),
                PairingUpdate::Cancelled => bail!("配对已取消"),
            }
        }
        loop {
            match joiner.next_update().await? {
                PairingUpdate::AwaitingPeer => {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                }
                PairingUpdate::Paired { peer, group } => {
                    println!(
                        "B 已配对: {}，组内 {} 台设备",
                        peer.name,
                        group.devices.len()
                    );
                    break;
                }
                PairingUpdate::ConfirmationRequired { .. } => {
                    bail!("加入方不应承担确认角色")
                }
                PairingUpdate::CodeUnavailable => bail!("配对码不可用"),
                PairingUpdate::Expired => bail!("配对超时"),
                PairingUpdate::Cancelled => bail!("配对已取消"),
            }
        }
    }
    a.shutdown().await?;
    b.shutdown().await?;
    Ok(())
}

async fn devices(args: &[String]) -> Result<()> {
    let state = args.get(1).context("缺少 STATE")?;
    let client = open_or_create(state, "WeType-Paste-Sim").await?;
    let local = client.local_device().await?;
    println!("本机: {} (Uin {})", local.name, local.uin);
    let mut peers = 0;
    for device in client.devices().await? {
        if device.uin == local.uin {
            continue;
        }
        peers += 1;
        println!("已绑定: {} (Uin {})", device.name, device.uin);
    }
    if peers == 0 {
        println!("尚未配对");
    }
    client.shutdown().await?;
    Ok(())
}

async fn send(args: &[String]) -> Result<()> {
    let state = args.get(1).context("缺少 STATE")?;
    let arg = args.get(2).context("缺少 TEXT（或用 --stdin 从标准输入读取）")?;
    let text = if arg == "--stdin" {
        let mut buffer = String::new();
        std::io::stdin()
            .read_to_string(&mut buffer)
            .context("从标准输入读取文本失败")?;
        buffer
    } else {
        arg.clone()
    };
    let text = text.as_str();
    let client = open_or_create(state, "WeType-Paste-Sim").await?;
    let receipt = client.send_text(text).await?;
    println!(
        "sent {} bytes: group {} version {}",
        text.len(),
        receipt.group,
        receipt.version
    );
    client.shutdown().await?;
    Ok(())
}

async fn recv(args: &[String]) -> Result<()> {
    let state = args.get(1).context("缺少 STATE")?;
    let timeout = args
        .get(2)
        .map(|value| value.parse::<u64>())
        .transpose()
        .context("TIMEOUT_SECONDS 必须是整数")?
        .unwrap_or(30);
    let client = open_or_create(state, "WeType-Paste-Sim").await?;
    let deadline = Instant::now() + Duration::from_secs(timeout);
    loop {
        match client.poll_clipboard_once().await? {
            Some(received) => match received.content {
                ClipboardContent::Text(text) => {
                    let mut stdout = std::io::stdout().lock();
                    stdout.write_all(text.as_bytes())?;
                    stdout.flush()?;
                    drop(stdout);
                    client.acknowledge(received.id).await?;
                    client.shutdown().await?;
                    return Ok(());
                }
                ClipboardContent::Image(image) => {
                    println!("[跳过图片 {} 字节]", image.bytes);
                    client.acknowledge(received.id).await?;
                }
            },
            None => {}
        }
        if Instant::now() >= deadline {
            let _ = client.shutdown().await;
            bail!("超时 {timeout} 秒仍未收到剪贴板");
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}
