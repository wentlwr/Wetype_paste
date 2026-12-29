#!/usr/bin/env bash
# Install or upgrade wetype-paste for the current user (Linux / macOS).
#
# - Linux: installs the binaries and a systemd --user unit, then enables it.
# - macOS: installs the binaries and a LaunchAgent, then bootstraps it.
#
# Self-contained: no network access, no sudo. Re-running upgrades in place and
# preserves identity, pairings and bridge data. macOS creates missing log dirs.
# Written for bash 3.2 (the stock bash on macOS); avoid bash 4+ features.
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: bash install.sh [--bin-dir DIR] [--no-start] [--no-bridge]

  --bin-dir DIR   Directory containing wetype-paste and wetype-paste-daemon.
                  Default: the script's directory (release tarball layout), its
                  parent, or <repo>/target/release.
  --no-start      Register autostart, but do not start the service now.
                  (Linux: enable only; macOS: write the plist, skip bootstrap.)
                  For a one-off run without autostart, skip this script and run
                  ./wetype-paste run directly from the extracted archive.
  --no-bridge     Start the daemon with --no-bridge (the LAN phone bridge stays
                  disabled and `wetype-paste phone` is refused until removed
                  from the unit / LaunchAgent and the service is restarted).
  -h, --help      Show this help.

Environment:
  WETYPE_PASTE_INSTALL_DIR   Install directory (default: $HOME/.local/bin).
EOF
}

info() { printf '%s\n' "$*"; }
warn() { printf '提示：%s\n' "$*" >&2; }
die() { printf '错误：%s\n' "$*" >&2; exit 1; }

xml_escape() {
    printf '%s' "$1" | sed \
        -e 's/&/\&amp;/g' \
        -e 's/</\&lt;/g' \
        -e 's/>/\&gt;/g' \
        -e 's/"/\&quot;/g' \
        -e "s/'/\&apos;/g"
}

# Escape a string for use as the replacement part of `sed "s|...|REPL|g"`.
sed_escape() {
    printf '%s' "$1" | sed -e 's/[\\&|]/\\&/g'
}

BIN_DIR=""
NO_START=0
NO_BRIDGE=0

while [ $# -gt 0 ]; do
    case "$1" in
        --bin-dir)
            [ $# -ge 2 ] || die "--bin-dir 缺少目录参数"
            BIN_DIR="$2"
            shift 2
            ;;
        --bin-dir=*)
            BIN_DIR="${1#--bin-dir=}"
            shift
            ;;
        --no-start)
            NO_START=1
            shift
            ;;
        --no-bridge)
            NO_BRIDGE=1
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

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo_root="$(cd "$script_dir/.." && pwd)"

# --- Locate the source binaries -------------------------------------------
src_dir=""
if [ -n "$BIN_DIR" ]; then
    if [ -f "$BIN_DIR/wetype-paste" ] && [ -f "$BIN_DIR/wetype-paste-daemon" ]; then
        src_dir="$(cd "$BIN_DIR" && pwd)"
    else
        warn "--bin-dir 下没有 wetype-paste 与 wetype-paste-daemon：$BIN_DIR"
    fi
fi
if [ -z "$src_dir" ]; then
    for candidate in "$script_dir" "$script_dir/.." "$repo_root/target/release"; do
        if [ -f "$candidate/wetype-paste" ] && [ -f "$candidate/wetype-paste-daemon" ]; then
            src_dir="$(cd "$candidate" && pwd)"
            break
        fi
    done
fi
if [ -z "$src_dir" ]; then
    die "找不到 wetype-paste 与 wetype-paste-daemon。请用 --bin-dir 指定目录，或先构建：cargo build --release --locked（或 bash packaging/build-release.sh）"
fi

install_dir="${WETYPE_PASTE_INSTALL_DIR:-$HOME/.local/bin}"
case "$install_dir" in
    /*) ;;
    *) install_dir="$(pwd)/$install_dir" ;;
esac
install_dir="${install_dir%/}"
[ -n "$install_dir" ] || die "安装目录无效：${WETYPE_PASTE_INSTALL_DIR:-}"

# Replace a destination atomically (also avoids ETXTBSY on a running binary)
# and drop the macOS quarantine flag if the file came from a downloaded archive.
install_binary() {
    src="$1"
    dst="$2"
    tmp="$dst.tmp.$$"
    cp -f "$src" "$tmp"
    chmod 755 "$tmp"
    mv -f "$tmp" "$dst"
    if command -v xattr >/dev/null 2>&1; then
        xattr -d com.apple.quarantine "$dst" >/dev/null 2>&1 || true
    fi
}

print_next_steps() {
    dir="$1"
    platform="$2"
    case ":$PATH:" in
        *":$dir:"*)
            cli_is_on_path=1
            ;;
        *)
            cli_is_on_path=0
            ;;
    esac

    info ""
    info "安装完成：$dir/wetype-paste"
    info ""
    info "后续用法："
    if [ "$cli_is_on_path" = 1 ]; then
        info "  配对（模式 A，电脑出码）：wetype-paste code"
        info "  配对（模式 A，提交手机码）：wetype-paste pair CODE"
        info "  手机网页桥接（模式 B）：  wetype-paste phone"
        info "  查看状态：                wetype-paste status"
    else
        info "  配对（模式 A，电脑出码）：$dir/wetype-paste code"
        info "  配对（模式 A，提交手机码）：$dir/wetype-paste pair CODE"
        info "  手机网页桥接（模式 B）：  $dir/wetype-paste phone"
        info "  查看状态：                $dir/wetype-paste status"
        info "  提示：$dir 不在当前 PATH 中；可把它加入 PATH（如 ~/.bashrc 或 ~/.zshrc），或直接使用完整路径。"
    fi
    if [ "$platform" = "linux" ]; then
        info "  服务日志：journalctl --user -u wetype-paste -f"
    else
        info "  守护进程日志：$HOME/Library/Application Support/wetype-paste/logs/daemon.log"
        info "  错误输出：    $HOME/Library/Application Support/wetype-paste/logs/daemon.err.log"
        info "  防火墙：首次开启手机桥接时 macOS 可能询问是否允许传入连接（TCP 17321），请允许；自签 HTTPS 首次打开页面需在浏览器里手动继续访问。"
    fi
}

install_linux() {
    # Clipboard tools are runtime dependencies; only warn, never install packages.
    if [ -n "${WAYLAND_DISPLAY:-}" ]; then
        if ! command -v wl-paste >/dev/null 2>&1 || ! command -v wl-copy >/dev/null 2>&1; then
            warn "检测到 Wayland 会话，但缺少 wl-clipboard（wl-paste/wl-copy）。请用发行版包管理器安装，例如：sudo apt install wl-clipboard（Arch: wl-clipboard，Fedora: wl-clipboard）"
        fi
    elif [ -n "${DISPLAY:-}" ]; then
        if ! command -v xclip >/dev/null 2>&1; then
            warn "检测到 X11 会话，但缺少 xclip。请用发行版包管理器安装，例如：sudo apt install xclip"
        fi
    else
        if ( ! command -v wl-paste >/dev/null 2>&1 || ! command -v wl-copy >/dev/null 2>&1 ) && ! command -v xclip >/dev/null 2>&1; then
            warn "未检测到 WAYLAND_DISPLAY / DISPLAY；请确保已安装 wl-clipboard（Wayland）或 xclip（X11），否则守护进程无法读写剪贴板。"
        fi
    fi

    mkdir -p "$install_dir"

    # Stop the old instance before replacing its binaries (ignore all failures).
    if [ -x "$install_dir/wetype-paste" ]; then
        "$install_dir/wetype-paste" stop >/dev/null 2>&1 || true
    fi
    if command -v systemctl >/dev/null 2>&1; then
        systemctl --user stop wetype-paste.service >/dev/null 2>&1 || true
    fi

    install_binary "$src_dir/wetype-paste" "$install_dir/wetype-paste"
    install_binary "$src_dir/wetype-paste-daemon" "$install_dir/wetype-paste-daemon"

    unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
    unit_path="$unit_dir/wetype-paste.service"
    template="$script_dir/wetype-paste.service"
    [ -f "$template" ] || die "找不到 systemd 单元模板：$template（发布包应把 wetype-paste.service 与 install.sh 放在同一目录）"
    mkdir -p "$unit_dir"

    exec_line="ExecStart=$install_dir/wetype-paste run --poll-interval 1"
    path_line="Environment=PATH=$install_dir:/usr/local/bin:/usr/bin:/bin"
    case "$install_dir" in
        *[[:space:]]*|*\"*)
            exec_line="ExecStart=\"$install_dir/wetype-paste\" run --poll-interval 1"
            path_line="Environment=\"PATH=$install_dir:/usr/local/bin:/usr/bin:/bin\""
            ;;
    esac
    if [ "$NO_BRIDGE" = 1 ]; then
        exec_line="$exec_line --no-bridge"
    fi
    exec_esc="$(sed_escape "$exec_line")"
    path_esc="$(sed_escape "$path_line")"

    tmp_unit="$unit_path.tmp.$$"
    sed -e "s|^ExecStart=.*$|$exec_esc|" \
        -e "s|^Environment=PATH=.*$|$path_esc|" \
        "$template" > "$tmp_unit"
    mv -f "$tmp_unit" "$unit_path"
    chmod 644 "$unit_path"

    if command -v systemctl >/dev/null 2>&1 && systemctl --user show-environment >/dev/null 2>&1; then
        if ! systemctl --user daemon-reload; then
            die "systemctl --user daemon-reload 失败；请检查 $unit_path 或用户 systemd 状态。"
        fi
        if [ "$NO_START" = 1 ]; then
            if ! systemctl --user enable wetype-paste.service; then
                die "systemctl --user enable wetype-paste.service 失败。"
            fi
            info "已注册为 systemd 用户服务（--no-start：本次未启动；登录/手动 systemctl --user start wetype-paste 后运行）。"
        else
            if ! systemctl --user enable --now wetype-paste.service; then
                die "systemctl --user enable --now wetype-paste.service 失败。请查看：systemctl --user status wetype-paste.service"
            fi
            info "后台服务已启用并启动：systemctl --user status wetype-paste.service"
        fi
    else
        printf '错误：systemd 用户实例不可用（systemctl --user show-environment 失败，常见于容器或无 systemd 的环境）。\n' >&2
        printf '二进制已复制到：%s\n' "$install_dir" >&2
        printf '可手动前台运行：%s run --poll-interval 1\n' "$install_dir/wetype-paste" >&2
        printf '已写入单元文件：%s\n' "$unit_path" >&2
        printf '在带 systemd 用户会话的桌面环境中重新运行本脚本即可注册自启动。\n' >&2
        exit 1
    fi

    print_next_steps "$install_dir" "linux"
}

install_macos() {
    label="com.wentlwr.wetype-paste"
    uid="$(id -u)"
    plist_dir="$HOME/Library/LaunchAgents"
    plist="$plist_dir/$label.plist"
    state_dir="$HOME/Library/Application Support/wetype-paste"
    logs_dir="$state_dir/logs"
    template="$script_dir/$label.plist"

    [ -f "$template" ] || die "找不到 LaunchAgent 模板：$template（发布包应把 $label.plist 与 install.sh 放在同一目录）"

    mkdir -p "$install_dir"

    # Unload the old LaunchAgent first (ignore failures when it is not loaded).
    launchctl bootout "gui/$uid/$label" >/dev/null 2>&1 || true
    if [ -f "$plist" ]; then
        launchctl bootout "gui/$uid" "$plist" >/dev/null 2>&1 || true
    fi

    install_binary "$src_dir/wetype-paste" "$install_dir/wetype-paste"
    install_binary "$src_dir/wetype-paste-daemon" "$install_dir/wetype-paste-daemon"

    mkdir -p "$plist_dir"
    (umask 077 && mkdir -p "$logs_dir")

    daemon_log="$logs_dir/daemon.log"
    err_log="$logs_dir/daemon.err.log"

    # By default the LaunchAgent runs the daemon binary, which initialises its
    # own logger on <state>/logs/daemon.log. wetype-paste-daemon takes no
    # --no-bridge option, so for --no-bridge we launch the CLI with `run`.
    if [ "$NO_BRIDGE" = 1 ]; then
        bin_path="$install_dir/wetype-paste"
        extra_args="<string>run</string><string>--no-bridge</string><string>--poll-interval</string><string>1</string><string>--log-file</string><string>$(xml_escape "$daemon_log")</string>"
    else
        bin_path="$install_dir/wetype-paste-daemon"
        extra_args=""
    fi

    bin_esc="$(sed_escape "$(xml_escape "$bin_path")")"
    extra_esc="$(sed_escape "$extra_args")"
    err_esc="$(sed_escape "$(xml_escape "$err_log")")"

    tmp_plist="$plist.tmp.$$"
    # Substitute only from the <plist> element onward; the header comment is
    # never rewritten and the template carries no placeholder tokens in it.
    sed -e '/^<plist /,$ s|__BIN__|'"$bin_esc"'|g' \
        -e '/^<plist /,$ s|__EXTRA_ARGS__|'"$extra_esc"'|g' \
        -e '/^<plist /,$ s|__ERR_LOG__|'"$err_esc"'|g' \
        "$template" > "$tmp_plist"
    if command -v plutil >/dev/null 2>&1; then
        if ! plutil -lint "$tmp_plist" >/dev/null; then
            rm -f "$tmp_plist"
            die "生成的 LaunchAgent plist 未通过 plutil 校验：$template"
        fi
    fi
    mv -f "$tmp_plist" "$plist"
    chmod 644 "$plist"

    if [ "$NO_START" = 1 ]; then
        info "已写入 LaunchAgent（--no-start：未加载，下次登录时由 launchd 启动）：$plist"
    else
        if ! launchctl bootstrap "gui/$uid" "$plist"; then
            die "launchctl bootstrap 失败。请确认在图形登录会话中运行；也可稍后手动执行：launchctl bootstrap gui/$uid \"$plist\""
        fi
        if ! launchctl kickstart -k "gui/$uid/$label"; then
            die "launchctl kickstart 失败。请检查：launchctl print gui/$uid/$label"
        fi
        info "LaunchAgent 已加载并启动：launchctl print gui/$uid/$label"
    fi

    print_next_steps "$install_dir" "macos"
}

os="$(uname -s)"
case "$os" in
    Linux)
        install_linux
        ;;
    Darwin)
        install_macos
        ;;
    *)
        die "不支持的系统：$os（仅支持 Linux 与 macOS；Windows 请用 packaging/install.ps1）"
        ;;
esac
