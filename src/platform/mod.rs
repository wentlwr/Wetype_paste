//! Per-OS glue: state directory, device name defaults, session setup, daemon
//! restart commands and user-facing install hints.

use anyhow::{bail, Context, Result};
use std::path::PathBuf;

pub mod clipboard;

pub use clipboard::Backend;

/// Fill in session environment variables missing from a daemon's environment.
pub fn prepare_session() {
    #[cfg(target_os = "linux")]
    crate::session_env::prepare();
}

/// Default state directory for this platform. `WETYPE_PASTE_STATE` overrides it.
pub fn default_state_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("WETYPE_PASTE_STATE") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    registered_state_dir()
}

/// Launchers operate on the default state, not a CLI --state override.
pub fn registered_state_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            if !local.is_empty() {
                return PathBuf::from(local).join("wetype-paste");
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join("Library")
                    .join("Application Support")
                    .join("wetype-paste");
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(xdg) = std::env::var_os("XDG_STATE_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("wetype-paste");
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            if !home.is_empty() {
                return PathBuf::from(home)
                    .join(".local")
                    .join("state")
                    .join("wetype-paste");
            }
        }
    }
    PathBuf::from(".wetype-paste")
}

/// Host name used to build the default device name advertised in the group.
pub fn hostname() -> String {
    let raw = if cfg!(target_os = "windows") {
        std::env::var("COMPUTERNAME").ok()
    } else {
        std::env::var("HOSTNAME")
            .ok()
            .filter(|value| !value.is_empty())
    }
    .or_else(|| {
        std::fs::read_to_string("/etc/hostname")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
    .unwrap_or_else(|| "computer".to_string());
    raw.trim().to_string()
}

pub fn os_label() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}

pub fn default_device_name() -> String {
    format!("{}（{} 桌面）", hostname(), os_label())
}

/// `state/logs/daemon.log` (used by the macOS/Windows background launchers).
pub fn daemon_log_path(state: &std::path::Path) -> PathBuf {
    state.join("logs").join("daemon.log")
}

/// Instructions that turn the installed CLI into a login-started background service.
pub fn service_hint() -> &'static str {
    if cfg!(target_os = "windows") {
        "powershell -ExecutionPolicy Bypass -File install.ps1"
    } else {
        "bash install.sh"
    }
}

pub fn install_hint() -> String {
    format!("安装并启动后台服务：在解压目录运行 `{}`", service_hint())
}

/// What to do when the identity is held by the running service and a command
/// (such as `code`) needs exclusive access to it.
pub fn identity_in_use_hint() -> &'static str {
    if cfg!(target_os = "windows") {
        "提示：先结束正在运行的 wetype-paste-daemon.exe（任务管理器，或 `taskkill /IM wetype-paste-daemon.exe /F`），执行完再运行 `wetype-paste-daemon.exe run` 或重新运行安装脚本。"
    } else if cfg!(target_os = "macos") {
        "提示：先 `launchctl bootout gui/$(id -u)/com.wentlwr.wetype-paste` 停止服务，执行完再运行 `launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/com.wentlwr.wetype-paste.plist`。"
    } else {
        "提示：先 `systemctl --user stop wetype-paste`，执行完再 `systemctl --user start wetype-paste`。"
    }
}

/// Ask the installed background service to restart so it reloads the identity.
pub fn restart_daemon() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        let status = std::process::Command::new("systemctl")
            .args(["--user", "restart", "wetype-paste"])
            .status()
            .context("执行 systemctl 失败")?;
        if !status.success() {
            bail!("systemctl --user restart wetype-paste 失败（{status}）；请确认已运行 packaging/install.sh");
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let uid = String::from_utf8(
            std::process::Command::new("id")
                .arg("-u")
                .output()
                .context("执行 id -u 失败")?
                .stdout,
        )
        .context("id -u 输出不是 UTF-8")?;
        let uid = uid.trim();
        let status = std::process::Command::new("launchctl")
            .args([
                "kickstart",
                "-k",
                &format!("gui/{uid}/com.wentlwr.wetype-paste"),
            ])
            .status()
            .context("执行 launchctl 失败")?;
        if !status.success() {
            bail!("launchctl kickstart -k 失败（{status}）；请确认已运行 install.sh");
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let exe = std::env::current_exe().context("无法获取当前可执行文件路径")?;
        let daemon = exe
            .parent()
            .map(|dir| dir.join("wetype-paste-daemon.exe"))
            .context("无法获取安装目录")?;
        if !daemon.is_file() {
            bail!("未找到 {}；请先运行 install.ps1", daemon.display());
        }
        use std::os::windows::process::CommandExt;
        std::process::Command::new(&daemon)
            .arg("run")
            .arg("--state")
            .arg(registered_state_dir())
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .with_context(|| format!("启动 {} 失败", daemon.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_dir_override_wins() {
        let previous = std::env::var_os("WETYPE_PASTE_STATE");
        std::env::set_var("WETYPE_PASTE_STATE", "/tmp/wetype-paste-test-state");
        assert_eq!(
            default_state_dir(),
            PathBuf::from("/tmp/wetype-paste-test-state")
        );
        match previous {
            Some(value) => std::env::set_var("WETYPE_PASTE_STATE", value),
            None => std::env::remove_var("WETYPE_PASTE_STATE"),
        }
    }

    #[test]
    fn default_device_name_mentions_os() {
        let name = default_device_name();
        assert!(name.contains(os_label()), "{name}");
    }
}
