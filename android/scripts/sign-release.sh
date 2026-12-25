#!/usr/bin/env bash
# Sign unsigned Gradle output only after the build has finished. Passwords stay
# out of command line arguments, Gradle, APK metadata and the artifact directory.
set -euo pipefail
umask 077
: "${ANDROID_KEYSTORE_PATH:?Set ANDROID_KEYSTORE_PATH to a private keystore file}"
: "${ANDROID_KEYSTORE_PASSWORD:?Missing keystore password}"
: "${ANDROID_KEY_ALIAS:?Missing signing alias}"
: "${ANDROID_KEY_PASSWORD:?Missing signing key password}"
: "${ANDROID_SIGNING_SHA256:?Missing expected release certificate SHA-256}"
root=$(cd "$(dirname "$0")/.." && pwd)
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
signer="${APKSIGNER:-$sdk/build-tools/${ANDROID_BUILD_TOOLS:-36.0.0}/apksigner}"
if [[ ! -x "$signer" || ! -r "$ANDROID_KEYSTORE_PATH" ]]; then
    echo 'Check the apksigner path and keystore file.' >&2
    exit 1
fi
expected=$(printf '%s' "$ANDROID_SIGNING_SHA256" | tr -d ':' | tr 'A-F' 'a-f')
if [[ ! "$expected" =~ ^[a-f0-9]{64}$ ]]; then
    echo 'Invalid SHA-256 certificate fingerprint.' >&2
    exit 1
fi
input="$root/app/build/outputs/apk/release"
out="${1:-$root/app/build/outputs/apk/signed}"
mkdir -p "$out"
staging=$(mktemp -d "$out/.sign.XXXXXXXX")
trap 'rm -rf -- "$staging"' EXIT
for variant in arm64-v8a armeabi-v7a universal; do
    base="app-$variant-release"
    apk="$staging/$base.apk"
    "$signer" sign --ks "$ANDROID_KEYSTORE_PATH" --ks-key-alias "$ANDROID_KEY_ALIAS" \
        --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEY_PASSWORD \
        --out "$apk" "$input/$base-unsigned.apk"
    cert=$("$signer" verify --print-certs "$apk")
    fingerprint=$(awk '/^Signer #[0-9]+ certificate SHA-256 digest:/ { print tolower($NF) }' <<<"$cert")
    if [[ "$fingerprint" != "$expected" ]] || grep -Eiq 'certificate DN:.*CN[[:space:]]*=[[:space:]]*Android Debug' <<<"$cert"; then
        echo "Rejected $base signing certificate (debug, multiple signers or incorrect SHA-256)." >&2
        exit 1
    fi
done
mv "$staging"/*.apk "$out/"
echo 'Verified release certificate on all three APKs.'
