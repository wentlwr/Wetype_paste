#!/usr/bin/env bash
# Run after assembleRelease, using temporary certificates and no release secrets.
set -euo pipefail
umask 077
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export ANDROID_KEYSTORE_PATH="$work/test.p12" ANDROID_KEY_ALIAS=test
ANDROID_KEYSTORE_PASSWORD=$(openssl rand -hex 20)
export ANDROID_KEYSTORE_PASSWORD ANDROID_KEY_PASSWORD="$ANDROID_KEYSTORE_PASSWORD"
make_key() {
    keytool -genkeypair -keyalg RSA -keysize 2048 -validity 1 -dname "CN=$1" \
        -keystore "$ANDROID_KEYSTORE_PATH" -storepass:env ANDROID_KEYSTORE_PASSWORD -alias "$ANDROID_KEY_ALIAS"
    ANDROID_SIGNING_SHA256=$(keytool -exportcert -keystore "$ANDROID_KEYSTORE_PATH" \
        -storepass:env ANDROID_KEYSTORE_PASSWORD -alias "$ANDROID_KEY_ALIAS" | openssl dgst -sha256 | awk '{print $NF}')
    export ANDROID_SIGNING_SHA256
}
reject() {
    if bash scripts/sign-release.sh "$work/rejected" >"$work/log" 2>&1; then
        echo "Unexpected signing success for $1" >&2
        exit 1
    fi
    grep -q "$2" "$work/log" || { cat "$work/log" >&2; exit 1; }
    [[ ! -e "$work/rejected/app-arm64-v8a-release.apk" ]]
}
ANDROID_KEYSTORE_PATH='' reject 'missing key' 'ANDROID_KEYSTORE_PATH'
make_key 'Test distribution'
ANDROID_SIGNING_SHA256=$(printf '%064d' 0) reject 'wrong fingerprint' 'Rejected'
bash scripts/sign-release.sh "$work/signed"
for variant in arm64-v8a armeabi-v7a universal; do
    test -s "$work/signed/app-$variant-release.apk"
done
ANDROID_KEYSTORE_PATH="$work/debug.p12"
make_key 'Android Debug'
reject 'debug certificate' 'Rejected'
echo 'PASS: temporary signing, missing key, wrong fingerprint and debug rejection'
