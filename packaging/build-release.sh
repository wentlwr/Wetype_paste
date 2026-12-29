#!/usr/bin/env bash
# Build and package a wetype-paste release archive for the current host
# (or for the --target triple given to cargo).
#
# Output: dist/wetype-paste-<version>-<os>-<arch>.tar.gz   (Linux, macOS)
#         dist/wetype-paste-<version>-<os>-<arch>.zip      (Windows; falls back
#                                                           to .tar.gz when no
#                                                           zip tool is found)
# Layout: all files flat at the archive root, so install.sh / install.ps1 sit
# next to the binaries after extraction.
# Written for bash 3.2 (the stock bash on macOS); avoid bash 4+ features.
set -euo pipefail

usage() {
    cat <<'EOF'
Usage: bash packaging/build-release.sh [--version X.Y.Z] [--target TRIPLE] [--skip-build]

  --version VER    Version string for the archive name (default: the
                   [package] version from Cargo.toml; a leading "v" is
                   stripped).
  --target TRIPLE  cargo target triple to build / package (for example
                   x86_64-unknown-linux-gnu, aarch64-unknown-linux-gnu,
                   x86_64-apple-darwin, aarch64-apple-darwin,
                   x86_64-pc-windows-msvc). If omitted, packages the host
                   profile (target/release) for the current OS and arch.
  --skip-build     Do not run cargo; package existing binaries (for CI where
                   the build already happened).
  -h, --help       Show this help.

Environment:
  CARGO_TARGET_DIR  Cargo target directory (default: <repo>/target).
EOF
}

info() { printf '%s\n' "$*"; }
warn() { printf '警告：%s\n' "$*" >&2; }
die() { printf '错误：%s\n' "$*" >&2; exit 1; }

VERSION=""
TARGET=""
SKIP_BUILD=0

while [ $# -gt 0 ]; do
    case "$1" in
        --version)
            [ $# -ge 2 ] || die "--version 缺少参数"
            VERSION="$2"
            shift 2
            ;;
        --version=*)
            VERSION="${1#--version=}"
            shift
            ;;
        --target)
            [ $# -ge 2 ] || die "--target 缺少参数"
            TARGET="$2"
            shift 2
            ;;
        --target=*)
            TARGET="${1#--target=}"
            shift
            ;;
        --skip-build)
            SKIP_BUILD=1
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

if [ -z "$VERSION" ]; then
    [ -f "$repo_root/Cargo.toml" ] || die "找不到 $repo_root/Cargo.toml，无法读取版本号"
    VERSION="$(awk '
        /^[[:space:]]*\[/ { in_pkg = ($0 ~ /^[[:space:]]*\[package\][[:space:]]*$/) ; next }
        in_pkg && /^[[:space:]]*version[[:space:]]*=/ {
            line = $0
            sub(/^[^=]*=[[:space:]]*"/, "", line)
            sub(/".*$/, "", line)
            print line
            exit
        }
    ' "$repo_root/Cargo.toml")"
    [ -n "$VERSION" ] || die "无法从 Cargo.toml 读取 [package] version，请用 --version 指定"
fi
VERSION="${VERSION#v}"
[ -n "$VERSION" ] || die "版本号为空"

# --- Decide OS and architecture -------------------------------------------
host_os="$(uname -s)"
host_arch="$(uname -m)"

os=""
arch=""
if [ -n "$TARGET" ]; then
    case "$TARGET" in
        *-linux-*) os="linux" ;;
        *-apple-darwin*) os="macos" ;;
        *-windows-*) os="windows" ;;
        *) die "无法从 target triple 判断操作系统：$TARGET（支持 *-linux-*、*-apple-darwin、*-windows-*）" ;;
    esac
    case "$TARGET" in
        x86_64-*) arch="x86_64" ;;
        aarch64-*|arm64-*) arch="aarch64" ;;
        *) die "不支持的 target 架构：$TARGET（支持 x86_64 与 aarch64/arm64）" ;;
    esac
else
    case "$host_os" in
        Linux) os="linux" ;;
        Darwin) os="macos" ;;
        MINGW*|MSYS*|CYGWIN*|Windows_NT) os="windows" ;;
        *) die "不支持的系统：$host_os（请用 --target 指定交叉编译目标）" ;;
    esac
    case "$host_arch" in
        x86_64|amd64) arch="x86_64" ;;
        aarch64|arm64) arch="aarch64" ;;
        *) die "不支持的架构：$host_arch（支持 x86_64 与 aarch64/arm64）" ;;
    esac
fi

info "打包 wetype-paste ${VERSION}（os=${os} arch=${arch}${TARGET:+ target=$TARGET}）"

# --- Locate build outputs -------------------------------------------------
base_target_dir="${CARGO_TARGET_DIR:-$repo_root/target}"
case "$base_target_dir" in
    /*) ;;
    *) base_target_dir="$(cd "$repo_root" && pwd)/$base_target_dir" ;;
esac
if [ -n "$TARGET" ]; then
    profile_dir="$base_target_dir/$TARGET/release"
else
    profile_dir="$base_target_dir/release"
fi

if [ "$SKIP_BUILD" = 0 ]; then
    command -v cargo >/dev/null 2>&1 || die "找不到 cargo；请安装 Rust 工具链，或用 --skip-build 打包已有产物"
    info "构建：cargo build --release --locked ${TARGET:+--target $TARGET}"
    if [ -n "$TARGET" ]; then
        (cd "$repo_root" && cargo build --release --locked --target "$TARGET")
    else
        (cd "$repo_root" && cargo build --release --locked)
    fi
fi

exe_suffix=""
if [ "$os" = "windows" ]; then
    exe_suffix=".exe"
fi
cli_bin="$profile_dir/wetype-paste$exe_suffix"
daemon_bin="$profile_dir/wetype-paste-daemon$exe_suffix"
[ -f "$cli_bin" ] || die "找不到构建产物：$cli_bin（请先 cargo build --release --locked，或去掉 --skip-build / 检查 --target）"
[ -f "$daemon_bin" ] || die "找不到构建产物：$daemon_bin（请先 cargo build --release --locked，或去掉 --skip-build / 检查 --target）"

# --- Stage the archive ----------------------------------------------------
stage="$(mktemp -d "${TMPDIR:-/tmp}/wetype-paste-release.XXXXXX")"
chmod 755 "$stage"
cleanup() {
    if [ -n "${stage:-}" ] && [ -d "$stage" ]; then
        rm -rf "$stage"
    fi
}
trap cleanup EXIT

cp "$cli_bin" "$stage/"
cp "$daemon_bin" "$stage/"
chmod 755 "$stage/wetype-paste$exe_suffix" "$stage/wetype-paste-daemon$exe_suffix"

# Platform-specific scripts/templates.
case "$os" in
    linux)
        for f in install.sh uninstall.sh wetype-paste.service; do
            [ -f "$script_dir/$f" ] || die "缺少打包文件：$script_dir/$f"
            cp "$script_dir/$f" "$stage/"
        done
        chmod 755 "$stage/install.sh" "$stage/uninstall.sh"
        chmod 644 "$stage/wetype-paste.service"
        ;;
    macos)
        for f in install.sh uninstall.sh com.wentlwr.wetype-paste.plist; do
            [ -f "$script_dir/$f" ] || die "缺少打包文件：$script_dir/$f"
            cp "$script_dir/$f" "$stage/"
        done
        chmod 755 "$stage/install.sh" "$stage/uninstall.sh"
        chmod 644 "$stage/com.wentlwr.wetype-paste.plist"
        ;;
    windows)
        for f in install.ps1 uninstall.ps1; do
            [ -f "$script_dir/$f" ] || die "缺少打包文件：$script_dir/$f"
            cp "$script_dir/$f" "$stage/"
        done
        ;;
esac

for f in README.md LICENSE; do
    if [ -f "$repo_root/$f" ]; then
        cp "$repo_root/$f" "$stage/"
    else
        if [ "$f" = "LICENSE" ]; then
            die "缺少必要的许可证文件：$repo_root/$f"
        fi
        warn "缺少 $f，发布包中不含该文件"
    fi
done
if [ -d "$repo_root/assets" ]; then
    mkdir -p "$stage/assets"
    cp "$repo_root/assets/"*.svg "$stage/assets/" 2>/dev/null || true
fi
if [ -f "$repo_root/vendor/wx-ime-sdk/LICENSE" ]; then
    mkdir -p "$stage/vendor/wx-ime-sdk"
    cp "$repo_root/vendor/wx-ime-sdk/LICENSE" "$stage/vendor/wx-ime-sdk/"
fi

# --- Create the archive ---------------------------------------------------
dist_dir="$repo_root/dist"
mkdir -p "$dist_dir"
base_name="wetype-paste-${VERSION}-${os}-${arch}"

if [ "$os" = "windows" ]; then
    if command -v zip >/dev/null 2>&1; then
        archive="$dist_dir/$base_name.zip"
        rm -f "$archive"
        (cd "$stage" && zip -q -r "$archive" .)
    else
        archive="$dist_dir/$base_name.tar.gz"
        rm -f "$archive"
        (cd "$stage" && tar -czf "$archive" .)
        warn "未找到 zip 命令，已改用 tar.gz：$archive"
    fi
else
    archive="$dist_dir/$base_name.tar.gz"
    rm -f "$archive"
    (cd "$stage" && tar -czf "$archive" .)
fi

[ -f "$archive" ] || die "归档文件未生成：$archive"

digest=""
if command -v sha256sum >/dev/null 2>&1; then
    digest="$(sha256sum "$archive" | awk '{print $1}')"
elif command -v shasum >/dev/null 2>&1; then
    digest="$(shasum -a 256 "$archive" | awk '{print $1}')"
elif command -v openssl >/dev/null 2>&1; then
    digest="$(openssl dgst -sha256 "$archive" | awk '{print $NF}')"
fi

info ""
info "发布包：$archive"
if [ -n "$digest" ]; then
    info "SHA-256：$digest"
else
    warn "未找到 sha256sum / shasum / openssl，无法计算校验和"
fi
