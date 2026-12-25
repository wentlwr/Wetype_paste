//! Linux clipboard backends: Wayland (`wl-clipboard`) and X11 (`xclip`).

use super::command::{run_capture, write_input};
use super::{Backend, Content, MAX_IMAGE_BYTES, MAX_TEXT_CAPTURE};
use anyhow::{bail, ensure, Context, Result};
use std::process::Stdio;
use tokio::process::Command;

const MAX_TYPE_LIST: usize = 8 * 1024;
const PNG: &str = "image/png";

pub(super) async fn read(backend: Backend, images: bool) -> Result<Option<Content>> {
    read_with(backend, images, || match backend {
        Backend::Wayland => Command::new("wl-paste"),
        Backend::X11 => Command::new("xclip"),
    })
    .await
}

async fn read_with(
    backend: Backend,
    images: bool,
    command: impl Fn() -> Command,
) -> Result<Option<Content>> {
    let list_args: &[&str] = match backend {
        Backend::Wayland => &["--list-types"],
        Backend::X11 => &["-selection", "clipboard", "-o", "-t", "TARGETS"],
    };
    let Some(types) = capture(backend, command(), list_args, MAX_TYPE_LIST).await? else {
        return Ok(None);
    };
    let types = String::from_utf8_lossy(&types);
    let Some(target) = select_target(backend, &types, images) else {
        return Ok(None);
    };
    let args: &[&str] = match backend {
        Backend::Wayland => &["--no-newline", "--type", target],
        Backend::X11 => &["-selection", "clipboard", "-o", "-t", target],
    };
    let image = is_image(target);
    let limit = if image {
        MAX_IMAGE_BYTES
    } else {
        MAX_TEXT_CAPTURE
    };
    let Some(bytes) = capture(backend, command(), args, limit).await? else {
        return Ok(None);
    };
    if image {
        return Ok(Some(Content::Image(bytes.into())));
    }
    let text = String::from_utf8(bytes).context("剪贴板文本不是有效的 UTF-8")?;
    Ok(Some(text.into()))
}

async fn capture(
    backend: Backend,
    command: Command,
    args: &[&str],
    limit: usize,
) -> Result<Option<Vec<u8>>> {
    let Some(output) = run_capture(command, args, limit).await? else {
        return Ok(None);
    };
    if output.status.success() {
        return Ok((!output.stdout.is_empty()).then_some(output.stdout));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    // No owner, or the selection changed between listing and reading its types.
    let empty = match backend {
        Backend::Wayland => {
            stderr.contains("Nothing is copied")
                || stderr.contains("is not available as requested type")
        }
        Backend::X11 => stderr.contains("not available") || stderr.contains("no selection"),
    };
    if empty {
        return Ok(None);
    }
    bail!(
        "读取 {} 剪贴板失败（{}）：{}",
        backend.describe(),
        output.status,
        stderr.trim()
    )
}

fn is_image(target: &str) -> bool {
    target
        .get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case("image/"))
}

fn select_target(backend: Backend, types: &str, images: bool) -> Option<&str> {
    let mut offered = types.lines().map(str::trim);
    // Browsers often advertise the source URL alongside a copied image. Never
    // substitute the URL, even if the image is unsupported or sync is text-only.
    let preferred: &[&str] = if offered.clone().any(is_image) {
        if !images {
            return None;
        }
        &[
            PNG,
            "image/x-png",
            "image/jpeg",
            "image/jpg",
            "image/webp",
            "image/bmp",
            "image/x-bmp",
            "image/x-ms-bmp",
            "image/tiff",
            "image/gif",
        ]
    } else {
        match backend {
            Backend::Wayland => &[
                "text/plain;charset=utf-8",
                "text/plain",
                "UTF8_STRING",
                "TEXT",
            ],
            Backend::X11 => &[
                "UTF8_STRING",
                "text/plain;charset=utf-8",
                "text/plain",
                "TEXT",
                "STRING",
            ],
        }
    };
    // Target names can be case-sensitive, so request the exact spelling offered.
    for name in preferred {
        if let Some(target) = offered
            .clone()
            .find(|target| target.eq_ignore_ascii_case(name))
        {
            return Some(target);
        }
    }
    if backend == Backend::Wayland && !offered.clone().any(is_image) {
        return offered.find(|target| target.starts_with("text/"));
    }
    None
}

pub(super) async fn write_text(backend: Backend, text: &str) -> Result<()> {
    ensure!(
        text.len() <= MAX_TEXT_CAPTURE,
        "剪贴板文本超过上限（{} 字节，最大 {} 字节）",
        text.len(),
        MAX_TEXT_CAPTURE
    );
    let target = match backend {
        Backend::Wayland => "text/plain",
        Backend::X11 => "UTF8_STRING",
    };
    write(backend, target, text.as_bytes()).await
}

pub(super) async fn write_image(backend: Backend, png: &[u8]) -> Result<()> {
    ensure!(
        !png.is_empty() && png.len() <= MAX_IMAGE_BYTES,
        "剪贴板图片为空或超过大小上限"
    );
    write(backend, PNG, png).await
}

async fn write(backend: Backend, target: &str, bytes: &[u8]) -> Result<()> {
    let (program, args): (&str, &[&str]) = match backend {
        Backend::Wayland => ("wl-copy", &["--type", target]),
        Backend::X11 => ("xclip", &["-selection", "clipboard", "-i", "-t", target]),
    };
    // These tools fork a clipboard owner which may retain its descriptors.
    // Do not wait for EOF from that background process.
    write_input(program, args, bytes, Stdio::null()).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn mock_read(backend: Backend, images: bool, script: &str) -> Result<Option<Content>> {
        read_with(backend, images, || {
            let mut command = Command::new("/bin/sh");
            command.args(["-c", script, "fake-clipboard"]);
            command
        })
        .await
    }

    #[tokio::test]
    async fn wayland_no_selection_is_empty_at_either_step_but_connection_errors_propagate() {
        for prefix in [
            "",
            "if [ \"$1\" = --list-types ]; then echo text/plain; exit 0; fi\n",
        ] {
            let empty = mock_read(
                Backend::Wayland,
                true,
                &format!("{prefix}echo 'Nothing is copied' >&2; exit 1"),
            )
            .await;
            assert!(empty.unwrap().is_none());
            let failure = mock_read(
                Backend::Wayland,
                true,
                &format!("{prefix}echo 'Failed to connect to Wayland' >&2; exit 1"),
            )
            .await;
            assert!(failure
                .err()
                .unwrap()
                .to_string()
                .contains("Failed to connect"));
        }
    }

    #[tokio::test]
    async fn wayland_never_returns_a_truncated_prefix() {
        for length in [MAX_TEXT_CAPTURE, MAX_TEXT_CAPTURE + 1] {
            let text = mock_read(Backend::Wayland, true, &format!(
                "if [ \"$1\" = --list-types ]; then echo text/plain; else exec head -c {length} /dev/zero; fi"
            )).await.unwrap();
            assert_eq!(
                text.map(|t| match t {
                    Content::Text(text) => text.len(),
                    _ => panic!("expected text"),
                }),
                (length <= MAX_TEXT_CAPTURE).then_some(length)
            );
        }
    }

    #[tokio::test]
    async fn image_wins_over_text_without_exposing_either_to_text_only_mode() {
        let script = r#"
case "$*" in
    --list-types|'-selection clipboard -o -t TARGETS')
        printf 'text/plain\nUTF8_STRING\nimage/jpeg\nimage/PNG\n' ;;
    '--no-newline --type image/PNG'|'-selection clipboard -o -t image/PNG')
        printf '\211PNG\000\377\n' ;;
    *) exit 2 ;;
esac"#;
        for backend in [Backend::Wayland, Backend::X11] {
            let copy = mock_read(backend, true, script).await.unwrap();
            assert!(matches!(copy, Some(Content::Image(bytes)) if &*bytes == b"\x89PNG\x00\xff\n"));
            assert!(mock_read(backend, false, script).await.unwrap().is_none());
            assert_eq!(
                select_target(backend, "image/svg+xml\ntext/plain", true),
                None
            );
        }
    }

    #[tokio::test]
    async fn x11_empty_and_connection_failure_are_distinct_and_text_still_works() {
        let x11 = Backend::X11;
        assert!(mock_read(
            x11,
            true,
            "echo Error: target TARGETS not available >&2; exit 1"
        )
        .await
        .unwrap()
        .is_none());
        assert!(mock_read(x11, true, "echo Cannot open display >&2; exit 1")
            .await
            .is_err());
        let script = r#"case "$5" in
            TARGETS) printf 'TARGETS\nSTRING\nUTF8_STRING\n' ;;
            UTF8_STRING) printf '文字 😀\n' ;;
            *) exit 2 ;;
        esac"#;
        for images in [false, true] {
            let copy = mock_read(x11, images, script).await.unwrap();
            assert!(matches!(copy, Some(Content::Text(text)) if &*text == "文字 😀\n"));
        }
    }

    #[tokio::test]
    async fn image_limit_is_independent_of_text_limit_and_never_truncates() {
        for length in [MAX_IMAGE_BYTES, MAX_IMAGE_BYTES + 1] {
            let copy = mock_read(Backend::X11, true, &format!(
                "if [ \"$5\" = TARGETS ]; then echo image/jpeg; else exec head -c {length} /dev/zero; fi"
            )).await.unwrap();
            if length == MAX_IMAGE_BYTES {
                assert!(matches!(copy, Some(Content::Image(bytes)) if bytes.len() == length));
            } else {
                assert!(copy.is_none());
            }
        }
    }
}
