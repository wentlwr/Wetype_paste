#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use std::path::PathBuf;
use std::time::Duration;
use wetype_paste::daemon::{self, DaemonOptions};
use wetype_paste::logging;
use wetype_paste::platform;
use wetype_paste::sync::SyncOptions;

fn main() {
    platform::prepare_session();
    let state = parse_state_arg();
    if let Err(error) = logging::init_file(&platform::daemon_log_path(&state), false) {
        eprintln!("无法初始化日志: {error:#}");
    }
    let options = DaemonOptions {
        state: state.clone(),
        name: None,
        sync: SyncOptions {
            local_interval: Duration::from_millis(400),
            poll_interval: Duration::from_secs(1),
            send_current: false,
            bridge: true,
            lan_only: false,
        },
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            wetype_paste::log_error!("[wetype-paste] 创建 tokio 运行时失败: {error:#}");
            #[cfg(not(target_os = "windows"))]
            eprintln!("wetype-paste 守护进程退出: 创建 tokio 运行时失败: {error:#}");
            std::process::exit(1);
        }
    };
    if let Err(error) = runtime.block_on(daemon::run(options)) {
        wetype_paste::log_error!("[wetype-paste] 守护进程退出: {error:#}");
        #[cfg(not(target_os = "windows"))]
        eprintln!("wetype-paste 守护进程退出: {error:#}");
        std::process::exit(1);
    }
}

fn parse_state_arg() -> PathBuf {
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--state" => {
                if let Some(value) = it.next() {
                    return PathBuf::from(value);
                }
            }
            other if other.starts_with("--state=") => {
                return PathBuf::from(&other["--state=".len()..]);
            }
            _ => {}
        }
    }
    platform::default_state_dir()
}
