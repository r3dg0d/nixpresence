// Real NixPresence CLI integration surface; only for the private sandbox.
import QtQuick
import Quickshell
import Quickshell.Io
import "widget"

ShellRoot {
    FloatingWindow {
        title: "Private NixPresence lifecycle check"
        implicitWidth: 265
        implicitHeight: 90
        PresenceCard { id: card; anchors.centerIn: parent }
        IpcHandler {
            target: "lifecycle"
            function label(): string { return card.text }
            function refresh(): void { card.click() }
            function focus(): void { card.forceActiveFocus(Qt.TabFocusReason) }
            function focused(): bool {
                return card.activeFocus && card.visualFocus && !!card.Window.window?.active;
            }
        }
    }
}
