// Offscreen package check, not a desktop shell configuration.
import QtQuick
import Quickshell
import "widget"

ShellRoot {
    PresenceCard { id: card }
    Timer {
        interval: 1600
        running: true
        onTriggered: {
            const expected = Quickshell.env("NIXPRESENCE_SMOKE_EXPECT") || "Unavailable"
            if (card.text === "NixPresence · " + expected) {
                console.info("NixPresence card: " + expected + " status verified")
                Qt.exit(0)
            } else {
                console.error("Unexpected NixPresence card: " + card.text)
                Qt.exit(1)
            }
        }
    }
}
