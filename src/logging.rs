//! Minimal process logger shared by the CLI and daemon.
//!
//! Linux daemons log to stdout (journald). On macOS and Windows the daemon
//! writes to `state/logs/daemon.log`, rotating once at startup when the file
//! grows past 2 MiB.

use anyhow::{Context, Result};
use std::fmt::Arguments;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const ROTATE_AT: u64 = 2 * 1024 * 1024;

enum Target {
    Stdout {
        quiet: bool,
    },
    File {
        file: Mutex<File>,
        quiet: bool,
    },
}

static TARGET: OnceLock<Target> = OnceLock::new();

pub fn init_stdout(quiet: bool) {
    let _ = TARGET.set(Target::Stdout { quiet });
}

pub fn init_file(path: &Path, quiet: bool) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("创建日志目录 {} 失败", parent.display()))?;
    }
    rotate_if_large(path);
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("打开日志文件 {} 失败", path.display()))?;
    let _ = TARGET.set(Target::File {
        file: Mutex::new(file),
        quiet,
    });
    Ok(())
}

fn rotate_if_large(path: &Path) {
    let Ok(metadata) = std::fs::metadata(path) else {
        return;
    };
    if metadata.len() <= ROTATE_AT {
        return;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let rotated = path.with_file_name(format!("{name}.1"));
    let _ = std::fs::remove_file(&rotated);
    let _ = std::fs::rename(path, rotated);
}

fn write_line(file: &Mutex<File>, args: Arguments<'_>) {
    let mut buffer = String::new();
    let _ = std::fmt::write(&mut buffer, args);
    if !buffer.ends_with('\n') {
        buffer.push('\n');
    }
    if let Ok(mut file) = file.lock() {
        let _ = file.write_all(buffer.as_bytes());
        let _ = file.flush();
    }
}

pub fn info(args: Arguments<'_>) {
    match TARGET.get() {
        Some(Target::Stdout { quiet }) => {
            if !*quiet {
                println!("{args}");
            }
        }
        Some(Target::File { file, quiet }) => {
            if !*quiet {
                write_line(file, args);
            }
        }
        // 守护进程在 Windows 上无控制台；未显式初始化日志时静默丢弃。
        None => {}
    }
}

pub fn error(args: Arguments<'_>) {
    match TARGET.get() {
        Some(Target::Stdout { .. }) => eprintln!("{args}"),
        Some(Target::File { file, .. }) => write_line(file, args),
        None => {}
    }
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::logging::info(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::logging::error(format_args!($($arg)*))
    };
}
