#!/usr/bin/env bash
# Use only disposable files and a fake systemd user session.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME="$work/home" XDG_CONFIG_HOME="$work/config"
export WETYPE_PASTE_INSTALL_DIR="$work/install dir" WETYPE_PASTE_STATE="$work/state"
mkdir -p "$HOME" "$work/bin" "$WETYPE_PASTE_STATE"
printf '#!/bin/sh\nexit 0\n' > "$work/bin/systemctl"
chmod +x "$work/bin/systemctl"
export PATH="$work/bin:$PATH"
for name in wetype-paste wetype-paste-daemon; do
    printf '#!/bin/sh\nexit 0\n' > "$work/bin/$name"
done
unit="$XDG_CONFIG_HOME/systemd/user/wetype-paste.service"
touch "$WETYPE_PASTE_STATE/unrelated"
bash packaging/install.sh --bin-dir "$work/bin" --no-start --no-bridge
grep -Fq -- '--no-bridge' "$unit"
test -x "$WETYPE_PASTE_INSTALL_DIR/wetype-paste"
test -x "$WETYPE_PASTE_INSTALL_DIR/wetype-paste-daemon"
bash packaging/uninstall.sh
test ! -e "$unit"
test -x "$WETYPE_PASTE_INSTALL_DIR/wetype-paste"
if bash packaging/uninstall.sh --purge; then
    echo 'Accepted purge of an unrelated state directory' >&2
    exit 1
fi
printf '{"device_code":"ANDUniClipboard;rese%044d"}\n' 1 > "$WETYPE_PASTE_STATE/identity.json"
touch "$WETYPE_PASTE_STATE/identity.lock"
bash packaging/uninstall.sh --purge --remove-bin
test ! -e "$WETYPE_PASTE_INSTALL_DIR/wetype-paste"
test ! -e "$WETYPE_PASTE_INSTALL_DIR/wetype-paste-daemon"
test ! -e "$WETYPE_PASTE_STATE/identity.json"
test -f "$WETYPE_PASTE_STATE/unrelated"
