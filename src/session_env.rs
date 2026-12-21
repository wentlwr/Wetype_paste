//! Fill in the desktop session environment that user services sometimes miss.
//!
//! A systemd user unit can start without `WAYLAND_DISPLAY` even while the
//! compositor is running. `wl-copy`/`wl-paste` need it (plus `XDG_RUNTIME_DIR`),
//! so probe the runtime directory once before the async runtime starts.

#![cfg(target_os = "linux")]

use std::path::Path;

pub fn prepare() {
    if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
        let fallback = current_uid().map(|uid| format!("/run/user/{uid}"));
        if let Some(fallback) = fallback {
            if Path::new(&fallback).is_dir() {
                std::env::set_var("XDG_RUNTIME_DIR", fallback);
            }
        }
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR") {
            if let Some(display) = find_wayland_display(Path::new(&runtime_dir)) {
                std::env::set_var("WAYLAND_DISPLAY", display);
            }
        }
    }
}

fn current_uid() -> Option<u32> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|line| {
        let rest = line.strip_prefix("Uid:")?;
        rest.split_whitespace().next()?.parse().ok()
    })
}

fn find_wayland_display(runtime_dir: &Path) -> Option<String> {
    use std::os::unix::fs::FileTypeExt;
    use std::os::unix::net::UnixStream;

    let mut candidates: Vec<String> = std::fs::read_dir(runtime_dir)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_socket() {
                return None;
            }
            let name = entry.file_name().into_string().ok()?;
            if !name.starts_with("wayland-") {
                return None;
            }
            Some(name)
        })
        .collect();
    candidates.sort();
    candidates
        .into_iter()
        .find(|name| UnixStream::connect(runtime_dir.join(name)).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn finds_a_connectable_wayland_socket() {
        let dir = std::env::temp_dir().join(format!(
            "wetype-paste-session-env-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        std::fs::write(dir.join("wayland-0.lock"), b"").expect("write lock decoy");
        let listener = UnixListener::bind(dir.join("wayland-1")).expect("bind fake wayland socket");
        assert_eq!(find_wayland_display(&dir).as_deref(), Some("wayland-1"));
        drop(listener);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_directories_that_do_not_exist() {
        let missing = std::env::temp_dir().join(format!(
            "wetype-paste-missing-session-dir-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&missing);
        assert!(find_wayland_display(&missing).is_none());
    }
}
