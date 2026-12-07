pragma Singleton
import QtQuick
import Quickshell

Singleton {
    id: root

    readonly property bool checking: health.pending
    readonly property string executable: Quickshell.env("NIXPRESENCE_WIDGET_BIN") || "nixpresence"
    property string status: "Checking"
    property string detail: "Local daemon status. Activate to check again."

    function refresh(): void {
        health.run([executable, "status", "health"]);
    }

    LocalCommandAction {
        id: health
        commandTimeout: 1500
        onCompleted: (result, output) => {
            const value = output.trim();
            if (result === "succeeded" && value === "running") {
                root.status = "Running";
                root.detail = "The local daemon answered. Activate to check again.";
            } else if (result === "succeeded" && value === "unavailable") {
                root.status = "Unavailable";
                root.detail = "The local daemon did not answer. Activate to check again.";
            } else if (result === "unavailable") {
                root.status = "CLI unavailable";
                root.detail = "NixPresence did not start. Check the executable path, then try again.";
            } else if (result === "timed-out") {
                root.status = "Check timed out";
                root.detail = "The CLI did not finish the health check. Activate to try again.";
            } else {
                root.status = "Check failed";
                root.detail = "NixPresence health check failed. Run nixpresence status health for details.";
            }
        }
    }

    Timer {
        interval: 15000
        repeat: true
        running: true
        triggeredOnStart: true
        onTriggered: root.refresh()
    }
}
