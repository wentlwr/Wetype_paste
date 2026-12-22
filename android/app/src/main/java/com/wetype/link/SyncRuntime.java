package com.wetype.link;

final class SyncRuntime {
    static final class Snapshot {
        volatile boolean serviceRunning;
        volatile boolean opened;
        volatile boolean paired;
        volatile boolean pairingActive;
        volatile boolean confirmationRequired;
        volatile String status = "未启动";
        volatile String pairingCode = "";
        volatile String peerName = "";
        volatile String devices = "";
        volatile String localName = "";
        volatile String lastEvent = "";
        volatile String lastError = "";
    }

    private static final Snapshot SNAPSHOT = new Snapshot();

    private SyncRuntime() {}

    static Snapshot get() {
        return SNAPSHOT;
    }

    static void resetForStart() {
        SNAPSHOT.serviceRunning = true;
        SNAPSHOT.opened = false;
        SNAPSHOT.paired = false;
        SNAPSHOT.pairingActive = false;
        SNAPSHOT.confirmationRequired = false;
        SNAPSHOT.status = "正在启动核心…";
        SNAPSHOT.pairingCode = "";
        SNAPSHOT.peerName = "";
        SNAPSHOT.devices = "";
        SNAPSHOT.localName = "";
        SNAPSHOT.lastEvent = "";
        SNAPSHOT.lastError = "";
    }

    static void resetStopped() {
        SNAPSHOT.serviceRunning = false;
        SNAPSHOT.opened = false;
        SNAPSHOT.paired = false;
        SNAPSHOT.pairingActive = false;
        SNAPSHOT.confirmationRequired = false;
        SNAPSHOT.status = "未启动";
        SNAPSHOT.pairingCode = "";
        SNAPSHOT.peerName = "";
        SNAPSHOT.devices = "";
        SNAPSHOT.lastError = "";
    }
}
