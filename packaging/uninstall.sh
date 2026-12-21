#!/usr/bin/env bash
# Uninstall wetype-paste for the current user (Linux / macOS).
#
# Default behaviour (conservative):
#   1. stop the running daemon and remove its autostart registration
#   2. keep the installed binaries
#   3. keep the state directory (identity.json, pairings, bridge tokens, logs)
#
# Use --remove-bin to delete the installed binaries, and --purge to delete the
# state directory. Both flags are explicit and off by default.
# Written for bash 3.2 (the stock bash on macOS); avoid bash 4+ features.
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: bash uninstall.sh [--purge] [--remove-bin]

  --purge         Also delete the wetype-paste state directory (device identity,
                  pairings, bridge tokens and logs). This cannot be undone.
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

stop_via_cli() {
    if [ -x "$install_dir/wetype-paste" ]; then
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
        if [ -f "$target" ] || [ -L "$target" ]; then
            rm -f "$target"
            info "已删除：$target"
        fi
    done
    rmdir "$install_dir" >/dev/null 2>&1 || true
else
    info "保留已安装的二进制：$install_dir（需要删除请加 --remove-bin 重新运行）"
fi

if [ "$PURGE" = 1 ]; then
    # Safety guards: only explicit, non-dangerous paths with a recognisable name
    # (unless WETYPE_PASTE_STATE was explicitly set by the user).
    [ -n "$state_dir" ] || die "拒绝删除空路径"
    case "$state_dir" in
        "/"|"$HOME"|"$HOME/."|"$HOME/..")
            die "拒绝删除危险路径：'$state_dir'"
            ;;
    esac
    if [ "$state_explicit" != 1 ] && [ "$(basename "$state_dir")" != "wetype-paste" ]; then
        die "拒绝删除非 wetype-paste 状态目录：'$state_dir'"
    fi
    if [ -e "$state_dir" ]; then
        rm -rf "$state_dir"
        info "已删除状态目录：$state_dir（设备身份、配对与桥接令牌已清除）"
    else
        info "状态目录不存在：$state_dir"
    fi
else
    info "保留状态目录（设备身份、配对与桥接令牌）：$state_dir"
    info "如需彻底清除设备身份与配对信息，请加 --purge 重新运行。"
fi
