// Exercises the packaged card, preview service, and actual Qt controls in private Wayland.
import QtQuick
import Quickshell
import Quickshell.Io
import "widget"

ShellRoot {
    id: root
    readonly property string mode: Quickshell.env("PREVIEW_MODE")
    property int step: 0

    FloatingWindow {
        implicitWidth: 300
        implicitHeight: 80
        title: "Private NixPresence card fixture"
        PresenceCard { id: card; anchors.centerIn: parent }
    }
    Loader { id: service; source: "widget/PresencePreviewService.qml" }
    Process {
        id: keyboard
        command: ["wtype", "-P", "space", "-s", "70", "-p", "space"]
    }

    function find(item, name) {
        if (item.objectName === name)
            return item;
        for (const child of item.children) {
            const match = find(child, name);
            if (match)
                return match;
        }
        return null;
    }
    function fail(reason) {
        console.error(mode + " step " + step + ": " + reason);
        Qt.exit(1);
    }

    Timer {
        interval: 100
        repeat: true
        running: true
        onTriggered: {
            const open = root.find(card, "nixpresenceOpenPrivacyPreview");
            if (root.step === 0 && open && card.Window.window?.active) {
                if (PresencePreviewState.shown || PresencePreviewState.busy)
                    return root.fail("preview opened or rendered automatically");
                root.step = 1;
                open.forceActiveFocus(Qt.TabFocusReason);
                return;
            }
            if (root.step === 1 && open?.visualFocus) {
                root.step = 2;
                if (root.mode === "real")
                    keyboard.running = true;
                else
                    open.click();
                return;
            }
            if (root.step === 9 || root.step === 10) {
                if (!service.item?.window.visible && !PresencePreviewState.busy &&
                    !PresencePreviewState.snapshot && !PresencePreviewState.notice) {
                    console.info("PASS packaged privacy preview: " + root.mode);
                    Qt.exit(0);
                }
                return;
            }
            if (!service.item?.window.visible)
                return;
            const scene = service.item.window.contentItem;
            const run = root.find(scene, "nixpresencePreviewRun");
            const scenario = root.find(scene, "nixpresencePreviewScenario");
            const profile = root.find(scene, "nixpresencePreviewProfile");
            const effective = root.find(scene, "nixpresencePreviewEffective");
            const chatbox = root.find(scene, "nixpresencePreviewChatbox");
            const rules = root.find(scene, "nixpresencePreviewRules");
            const scope = root.find(scene, "nixpresencePreviewScope");
            const discord = root.find(scene, "nixpresencePreviewDiscordAssets");
            const close = root.find(scene, "nixpresencePreviewClose");
            if (!run || !scenario || !profile || !effective || !chatbox || !scope || !discord || !close)
                return;

            const result = PresencePreviewState.snapshot;
            if (root.step === 2) {
                if (PresencePreviewState.busy || result || PresencePreviewState.notice ||
                    !scope.text.includes("Discord activity and artwork are not previewed") ||
                    !run.Accessible.description.includes("synthetic") || scenario.currentIndex !== 0)
                    return root.fail("opening should not run a preview");
                root.step = 3;
                run.click();
            } else if (root.step === 3 && root.mode === "late") {
                if (!PresencePreviewState.busy)
                    return root.fail("delayed fixture did not remain pending");
                root.step = 10;
                close.click();
            } else if (root.step === 3 && !PresencePreviewState.busy) {
                if (root.mode === "malformed" || root.mode === "badflag") {
                    if (result || chatbox.text || !PresencePreviewState.notice.includes("supported synthetic preview"))
                        return root.fail("non-synthetic reply was accepted");
                    root.step = 9;
                    close.click();
                } else {
                    if (!result || result.profile !== "quiet" || !effective.text.includes("automatic") ||
                        chatbox.text !== "hello [user] [ip] [redacted]" ||
                        !chatbox.readOnly || chatbox.textFormat !== TextEdit.PlainText ||
                        !rules?.text.includes("hostname: on") ||
                        !discord.text.includes(root.mode === "legacy" ? "not reported" : "configured: on") ||
                        JSON.stringify(result).includes("NO-ARTWORK") || JSON.stringify(result).includes("NO-TOOLTIP"))
                        return root.fail("actual Idle preview was not reflected in the form");
                    if (root.mode === "legacy") {
                        root.step = 9;
                        close.click();
                    } else {
                        root.step = 4;
                        scenario.currentIndex = 1;
                    }
                }
            } else if (root.step === 4) {
                if (PresencePreviewState.busy || result?.scenario !== "idle")
                    return root.fail("changing the scenario launched a command");
                root.step = 5;
                run.click();
            } else if (root.step === 5 && !PresencePreviewState.busy) {
                if (result?.profile !== "vrchat" || chatbox.text !== "vrchat/VRChat")
                    return root.fail("actual VRChat preview missing");
                root.step = 6;
                profile.text = "pinned";
                run.click();
            } else if (root.step === 6 && !PresencePreviewState.busy) {
                if (result?.profile_source !== "explicit" || chatbox.text !== "pinned")
                    return root.fail("profile preview override did not remain synthetic");
                root.step = 7;
                profile.text = "--not-a-profile";
                run.click();
            } else if (root.step === 7 && !PresencePreviewState.busy) {
                if (result || chatbox.text || !PresencePreviewState.notice.includes("configured profile"))
                    return root.fail("a failing preview retained old content or printed raw details");
                root.step = 8;
                profile.clear();
                run.click();
            } else if (root.step === 8 && !PresencePreviewState.busy) {
                if (result?.profile !== "vrchat" || !chatbox.text)
                    return root.fail("valid configuration did not recover after rejection");
                root.step = 9;
                close.click();
            }
        }
    }
    Timer {
        interval: 9500
        running: true
        onTriggered: root.fail("timed out")
    }
}
