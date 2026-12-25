#!/usr/bin/env bash
# Deterministic JVM tests. No Android runtime, network service, device or JNI load.
set -euo pipefail
cd "$(dirname "$0")/.."
classes="$(mktemp -d)"
trap 'rm -r -- "$classes"' EXIT
javac --release 17 -encoding UTF-8 -d "$classes" \
    app/src/main/java/com/wetype/link/{CaptureQueue,ClipboardGrant,NativeCore,SyncBus,SyncCycle,SyncPolicy,SyncRuntime}.java \
    app/src/test/java/com/wetype/link/{ClipboardCaptureTest,SyncCycleTest}.java
java -ea -cp "$classes" com.wetype.link.ClipboardCaptureTest
java -ea -cp "$classes" com.wetype.link.SyncCycleTest
