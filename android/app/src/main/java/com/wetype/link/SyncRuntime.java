package com.wetype.link;

import java.util.Arrays;
import java.util.UUID;

final class SyncRuntime {
    /** Keep the displayed identity and its action together, including across UI refreshes. */
    static final class Confirmation {
        final String token = UUID.randomUUID().toString();
        final String requestId;
        final String label;

        Confirmation(String requestId, String label) {
            this.requestId = requestId;
            this.label = label;
        }
    }

    static final class Peer {
        final String token = UUID.randomUUID().toString();
        final long uin;
        final String label;

        Peer(long uin, String label) {
            this.uin = uin;
            this.label = label;
        }
    }

    static final class Group {
        final long id;
        final Peer[] peers;

        Group(long id, Peer[] peers) {
            this.id = id;
            this.peers = peers;
            Arrays.sort(peers, (a, b) -> Long.compareUnsigned(a.uin, b.uin));
        }

        boolean matches(Group other) {
            if (other == null || id != other.id || peers.length != other.peers.length) {
                return false;
            }
            for (int i = 0; i < peers.length; i++) {
                if (peers[i].uin != other.peers[i].uin || !peers[i].label.equals(other.peers[i].label)) {
                    return false;
                }
            }
            return true;
        }

        Peer selected(String token) {
            for (Peer peer : peers) {
                if (peer.token.equals(token)) {
                    return peer;
                }
            }
            return null;
        }
    }

    static final class Snapshot {
        final SyncBus bus = new SyncBus();
        volatile boolean serviceRunning;
        volatile boolean opened;
        volatile boolean verified;
        volatile boolean reconnecting;
        volatile boolean waitingForUnlock;
        volatile boolean pairingActive;
        volatile Confirmation confirmation;
        volatile String status = "未启动";
        volatile String pairingCode = "";
        volatile String localName = "";
        volatile String lastEvent = "";
        volatile String lastError = "";

        void showConfirmation(String id, String label) {
            Confirmation old = confirmation;
            if (id == null || id.isEmpty()) {
                confirmation = null;
            } else if (old == null || !id.equals(old.requestId) || !label.equals(old.label)) {
                confirmation = new Confirmation(id, label);
            }
        }

        void clearPairing() {
            confirmation = null;
            pairingCode = "";
            pairingActive = false;
        }
    }

    private static volatile Snapshot current = new Snapshot();

    private SyncRuntime() {}

    static Snapshot get() {
        return current;
    }

    // Called on the main thread. A worker winding down can only touch its own snapshot.
    static Snapshot start() {
        Snapshot next = new Snapshot();
        next.serviceRunning = true;
        next.status = "正在启动核心…";
        current = next;
        return next;
    }

    static Snapshot stop(String error) {
        Snapshot next = new Snapshot();
        next.lastError = error;
        current = next;
        return next;
    }
}
