//! Minimal process logger shared by the CLI and daemon.
//!
//! Linux daemons log to stdout (journald). On macOS and Windows the daemon
//! writes to `state/logs/daemon.log`, keeping one backup and rotating
//! before a new line would take the file over 2 MiB.

use anyhow::{Context, Result};
use std::fmt::Arguments;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const ROTATE_AT: u64 = 2 * 1024 * 1024;

enum Target {
    Stdout { quiet: bool },
    File { file: Mutex<LogFile>, quiet: bool },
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
    let file =
        LogFile::open(path).with_context(|| format!("打开日志文件 {} 失败", path.display()))?;
    let _ = TARGET.set(Target::File {
        file: Mutex::new(file),
        quiet,
    });
    Ok(())
}

struct LogFile {
    path: PathBuf,
    file: Option<File>,
    bytes: u64,
}

impl LogFile {
    fn open(path: &Path) -> io::Result<Self> {
        let mut log = Self {
            path: path.to_owned(),
            file: None,
            bytes: 0,
        };
        log.ensure_capacity(0)?;
        Ok(log)
    }

    fn ensure_capacity(&mut self, incoming: u64) -> io::Result<&mut File> {
        if self.file.is_none() {
            self.bytes = match self.path.metadata() {
                Ok(meta) => meta.len(),
                Err(err) if err.kind() == io::ErrorKind::NotFound => 0,
                Err(err) => return Err(err),
            };
        }
        if self.bytes.saturating_add(incoming) > ROTATE_AT {
            // A user-specified log path can be a device such as /dev/null.
            // Never rotate a device or replace a symlink with a regular file.
            if self.path.symlink_metadata()?.is_file() {
                // Close before renaming on Windows. On failure the next write
                // rechecks the path, so we never append to an old backup.
                self.file.take();
                std::fs::rename(&self.path, self.path.with_added_extension("1"))?;
            }
            self.bytes = 0;
        }
        if self.file.is_none() {
            let mut options = OpenOptions::new();
            options.create(true).append(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            self.file = Some(options.open(&self.path)?);
        }
        Ok(self.file.as_mut().unwrap())
    }

    fn append(&mut self, line: &str) -> io::Result<()> {
        let bytes = line.len() as u64;
        if let Err(err) = self.ensure_capacity(bytes)?.write_all(line.as_bytes()) {
            // A partial write invalidates the byte count.
            self.file = None;
            return Err(err);
        }
        self.bytes += bytes;
        Ok(())
    }
}

fn write_line(file: &Mutex<LogFile>, args: Arguments<'_>) {
    let mut buffer = String::new();
    let _ = std::fmt::write(&mut buffer, args);
    if !buffer.ends_with('\n') {
        buffer.push('\n');
    }
    if buffer.len() as u64 > ROTATE_AT {
        const SUFFIX: &str = "…[截断]\n";
        buffer.truncate(buffer.floor_char_boundary(ROTATE_AT as usize - SUFFIX.len()));
        buffer.push_str(SUFFIX);
    }
    if let Ok(mut file) = file.lock() {
        let _ = file.append(&buffer);
    }
}

pub fn info(args: Arguments<'_>) {
    match TARGET.get() {
        Some(Target::Stdout { quiet: false }) => println!("{args}"),
        Some(Target::File { file, quiet: false }) => write_line(file, args),
        // 守护进程在 Windows 上无控制台；未显式初始化日志时静默丢弃。
        _ => {}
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn retries_after_a_failed_rotation_without_overrunning_the_limit() {
        let dir = std::env::temp_dir().join(format!("wetype-logs-{}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("daemon.log");
        let backup = dir.join("daemon.log.1");
        File::create(&path).unwrap().set_len(ROTATE_AT).unwrap();
        fs::create_dir(&backup).unwrap();
        let mut log = LogFile::open(&path).unwrap();
        assert!(log.append("first\n").is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), ROTATE_AT);
        fs::remove_dir(&backup).unwrap();
        log.append("next\n").unwrap();
        assert_eq!(fs::metadata(&backup).unwrap().len(), ROTATE_AT);
        assert_eq!(fs::read_to_string(&path).unwrap(), "next\n");
        drop(log);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rotates_live_log_and_replaces_only_one_backup() {
        let dir = std::env::temp_dir().join(format!("wetype-logs-{}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("daemon.log");
        let backup = dir.join("daemon.log.1");
        fs::write(&path, "start\n").unwrap();
        let log = Mutex::new(LogFile::open(&path).unwrap());
        write_line(&log, format_args!("{}", "x".repeat(ROTATE_AT as usize - 7)));
        assert_eq!(fs::metadata(&path).unwrap().len(), ROTATE_AT);
        assert!(!backup.exists());
        write_line(&log, format_args!("next"));
        assert_eq!(fs::metadata(&backup).unwrap().len(), ROTATE_AT);
        assert_eq!(fs::read_to_string(&path).unwrap(), "next\n");
        write_line(
            &log,
            format_args!("{}", "字".repeat(ROTATE_AT as usize / 3 + 1)),
        );
        let last = fs::read_to_string(&path).unwrap();
        assert!(last.ends_with("…[截断]\n"));
        assert!(last.len() as u64 <= ROTATE_AT);
        assert_eq!(fs::read_to_string(&backup).unwrap(), "next\n");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        drop(log);
        fs::remove_dir_all(dir).unwrap();
    }
}
