#!/usr/bin/env bash
# Uninstall wetype-paste for the current user (Linux / macOS).
#
# Default behaviour (conservative):
#   1. stop the running daemon and remove its autostart registration
#   2. keep the installed binaries
#   3. keep the state directory (identity.json, pairings, bridge tokens, logs)
#
# --remove-bin and --purge delete only known files. Never remove a tree.
# Written for bash 3.2 (the stock bash on macOS); avoid bash 4+ features.
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: bash uninstall.sh [--purge] [--remove-bin]

  --purge         Also delete known state files (identity, pairings, bridge
                  tokens, logs and cached images). This cannot be undone.
                  Other files and custom directories are preserved. Custom
                  state requires a WeType identity.json and identity.lock.
  --remove-bin    Also delete the installed wetype-paste and wetype-paste-daemon
                  binaries from the install directory.
  -h, --help      Show this help.

Defaults: stop the daemon, remove autostart (systemd --user unit / LaunchAgent),
keep the binaries, keep the state directory.

Environment:
  WETYPE_PASTE_INSTALL_DIR   Install directory (default: $HOME/.local/bin).
  WETYPE_PASTE_STATE         State directory override (same variable the app uses).
EOF
}

info() { printf '%s\n' "$*"; }
die() { printf '错误：%s\n' "$*" >&2; exit 1; }

PURGE=0
REMOVE_BIN=0

while [ $# -gt 0 ]; do
    case "$1" in
        --purge)
            PURGE=1
            shift
            ;;
        --remove-bin)
            REMOVE_BIN=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            usage >&2
            die "未知参数：$1"
            ;;
    esac
done

install_dir="${WETYPE_PASTE_INSTALL_DIR:-$HOME/.local/bin}"
case "$install_dir" in
    /*) ;;
    *) install_dir="$(pwd)/$install_dir" ;;
esac
install_dir="${install_dir%/}"
[ -n "$install_dir" ] || die "安装目录无效：${WETYPE_PASTE_INSTALL_DIR:-}"

os="$(uname -s)"
state_explicit=0
if [ -n "${WETYPE_PASTE_STATE:-}" ]; then
    state_dir="$WETYPE_PASTE_STATE"
    state_explicit=1
else
    case "$os" in
        Linux)
            state_dir="${XDG_STATE_HOME:-$HOME/.local/state}/wetype-paste"
            ;;
        Darwin)
            state_dir="$HOME/Library/Application Support/wetype-paste"
            ;;
        *)
            die "不支持的系统：$os（仅支持 Linux 与 macOS；Windows 请用 packaging/uninstall.ps1）"
            ;;
    esac
fi
case "$state_dir" in
    /*) ;;
    *) state_dir="$(pwd)/$state_dir" ;;
esac
state_dir="${state_dir%/}"

# Reject symlinks in every component, including paths ending in '/.' or '/'.
# Do not depend on realpath or readlink -f, which older macOS lacks.
check_directory() {
    local path="$1"
    case "/$path/" in
        */../*|*$'\n'*) die "拒绝清理含 .. 或换行的路径：$path" ;;
    esac
    while [ -n "$path" ]; do
        [ ! -L "$path" ] || die "拒绝沿符号链接清理：$path"
        path="${path%/*}"
    done
}

check_state() {
    [ -n "$state_dir" ] || die "拒绝清理空路径或根目录"
    check_directory "$state_dir"
    [ -e "$state_dir" ] || return 0
    [ -d "$state_dir" ] || die "状态路径不是目录：$state_dir"
    if [ "$state_dir" -ef / ] || [ "$state_dir" -ef "$HOME" ]; then
        die "拒绝清理根目录或用户主目录：$state_dir"
    fi
    local item
    for item in identity.json identity.lock bridge bridge/tls logs cache; do
        [ ! -L "$state_dir/$item" ] || die "状态路径包含符号链接：$state_dir/$item"
    done
    # No marker existed in older releases. The SDK writes this device code
    # alongside its lock. A generic identity.json alone is not evidence.
    if [ "$state_explicit" = 1 ]; then
        if [ ! -f "$state_dir/identity.lock" ] || [ ! -f "$state_dir/identity.json" ] ||
            ! LC_ALL=C grep -Eq '"device_code"[[:space:]]*:[[:space:]]*"ANDUniClipboard;rese[[:xdigit:]]{44}"' "$state_dir/identity.json"; then
            die "无法确认自定义目录属于 WeType Paste，已保留：$state_dir"
        fi
    fi
}

purge_state_files() (
    # Pin the working directory and use only relative, allowlisted paths.
    cd -P -- "$state_dir" || die "无法进入状态目录：$state_dir"
    local item pattern='^cache/[0-9]+-[0-9]+-[[:xdigit:]]{64}\.image$'
    for item in bridge.json bridge/phones.json bridge/tls/cert.pem bridge/tls/key.pem \
                logs/daemon.log logs/daemon.log.1 logs/daemon.err.log cache/*.image \
                control.sock identity.lock identity.json; do
        case "$item" in
            cache/*) [[ "$item" =~ $pattern ]] || continue ;;
            control.sock) [ -S "$item" ] || continue ;;
        esac
        if [ -L "$item" ]; then
            info "保留符号链接：$state_dir/$item"
        elif [ -f "$item" ] || [ "$item" = control.sock ]; then
            rm -f "./$item"
        fi
    done
    if [ "$state_explicit" = 0 ]; then
        for item in bridge/tls bridge logs cache; do
            rmdir "$item" 2>/dev/null || true
        done
    fi
)

if [ "$PURGE" = 1 ]; then check_state; fi
if [ "$REMOVE_BIN" = 1 ]; then check_directory "$install_dir"; fi

stop_via_cli() {
    if [ ! -L "$install_dir/wetype-paste" ] && [ -x "$install_dir/wetype-paste" ]; then
        "$install_dir/wetype-paste" stop >/dev/null 2>&1 || true
    fi
}

uninstall_linux() {
    unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    unit_path="$unit_dir/wetype-paste.service"

    stop_via_cli
    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user disable --now wetype-paste.service >/dev/null 2>&1 || true
        systemctl --user stop wetype-paste.service >/dev/null 2>&1 || true
        systemctl --user disable wetype-paste.service >/dev/null 2>&1 || true
    fi

    if [ -f "$unit_path" ]; then
        rm -f "$unit_path"
        info "已删除 systemd 用户单元：$unit_path"
    else
        info "未找到 systemd 用户单元（可能已移除）：$unit_path"
    fi

    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user daemon-reload >/dev/null 2>&1 || true
        systemctl --user reset-failed wetype-paste.service >/dev/null 2>&1 || true
    fi
}

uninstall_macos() {
    label="com.wentlwr.wetype-paste"
    uid="$(id -u)"
    plist="$HOME/Library/LaunchAgents/$label.plist"

    launchctl bootout "gui/$uid/$label" >/dev/null 2>&1 || true
    stop_via_cli
    if [ -f "$plist" ]; then
        launchctl bootout "gui/$uid" "$plist" >/dev/null 2>&1 || true
        rm -f "$plist"
        info "已删除 LaunchAgent：$plist"
    else
        info "未找到 LaunchAgent（可能已移除）：$plist"
    fi
}

case "$os" in
    Linux)
        uninstall_linux
        ;;
    Darwin)
        uninstall_macos
        ;;
    *)
        die "不支持的系统：$os（仅支持 Linux 与 macOS；Windows 请用 packaging/uninstall.ps1）"
        ;;
esac

if [ "$REMOVE_BIN" = 1 ]; then
    for name in wetype-paste wetype-paste-daemon; do
        target="$install_dir/$name"
        if [ -f "$target" ] && [ ! -L "$target" ]; then
            rm -f "$target"
            info "已删除：$target"
        fi
    done
else
    info "保留已安装的二进制：$install_dir（需要删除请加 --remove-bin 重新运行）"
fi

if [ "$PURGE" = 1 ]; then
    check_state
    if [ -d "$state_dir" ]; then
        purge_state_files
        if [ "$state_explicit" = 0 ]; then
            rmdir "$state_dir" 2>/dev/null || true
        fi
        info "已清理已知状态文件，其他文件会保留：$state_dir"
    else
        info "状态目录不存在：$state_dir"
    fi
else
    info "保留状态目录（设备身份、配对与桥接令牌）：$state_dir"
    info "如需彻底清除设备身份与配对信息，请加 --purge 重新运行。"
fi
