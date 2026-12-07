pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

ApplicationWindow {
    id: root
    title: qsTr("NixPresence · Synthetic privacy preview")
    width: 465
    height: 540
    visible: PresencePreviewState.shown
    onClosing: PresencePreviewState.close()

    readonly property var snapshot: PresencePreviewState.snapshot

    function resetControls(): void {
        scenario.currentIndex = 0;
        profile.clear();
        scenario.forceActiveFocus(Qt.OtherFocusReason);
    }
    function profileRule(value: string): string {
        switch (value) {
        case "automatic": return qsTr("automatic");
        case "configured": return qsTr("configured default");
        case "explicit": return qsTr("preview override");
        default: return "";
        }
    }

    onVisibleChanged: {
        if (visible) {
            Qt.callLater(root.resetControls);
        } else {
            profile.clear();
            scenario.currentIndex = 0;
        }
    }

    Shortcut {
        sequence: "Escape"
        context: Qt.WindowShortcut
        onActivated: PresencePreviewState.close()
    }

    ScrollView {
        id: scroll
        anchors.fill: parent
        contentWidth: availableWidth
        padding: 14

        ColumnLayout {
            width: scroll.availableWidth
            spacing: 9
            Label {
                Layout.fillWidth: true
                objectName: "nixpresencePreviewScope"
                text: qsTr("Synthetic chatbox only. Discord activity and artwork are not previewed. Nothing is published or changed. Configured templates may contain private text.")
                wrapMode: Text.WordWrap
                textFormat: Text.PlainText
            }
            Label {
                text: qsTr("Simulated scenario")
            }
            ComboBox {
                id: scenario
                objectName: "nixpresencePreviewScenario"
                Layout.fillWidth: true
                model: [qsTr("Idle"), qsTr("VRChat")]
                Accessible.name: qsTr("Simulated scenario")
                enabled: !PresencePreviewState.busy
            }
            TextField {
                id: profile
                objectName: "nixpresencePreviewProfile"
                Layout.fillWidth: true
                placeholderText: qsTr("Automatic profile (optional override)")
                Accessible.name: qsTr("Optional profile override for preview only")
                maximumLength: 80
                enabled: !PresencePreviewState.busy
            }
            RowLayout {
                Layout.fillWidth: true
                Button {
                    objectName: "nixpresencePreviewRun"
                    text: PresencePreviewState.busy ? qsTr("Rendering…") : qsTr("Render preview")
                    Accessible.description: !PresencePreviewState.busy
                        ? qsTr("Run the local synthetic preview without starting providers.")
                        : qsTr("Wait for the current preview to finish.")
                    onClicked: PresencePreviewState.render(scenario.currentIndex === 1 ? "vrchat" : "idle", profile.text)
                }
                Button {
                    objectName: "nixpresencePreviewClose"
                    text: qsTr("Close")
                    Accessible.description: qsTr("Close the window and clear this preview.")
                    onClicked: PresencePreviewState.close()
                }
            }
            Label {
                objectName: "nixpresencePreviewNotice"
                Layout.fillWidth: true
                text: PresencePreviewState.notice
                visible: text.length > 0
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
            }
            Label {
                objectName: "nixpresencePreviewEffective"
                Layout.fillWidth: true
                visible: !!root.snapshot
                text: root.snapshot
                    ? qsTr("Profile: %1 (%2) · rotation: %3")
                        .arg(root.snapshot.profile).arg(root.profileRule(root.snapshot.profile_source)).arg(root.snapshot.rotation)
                    : ""
                textFormat: Text.PlainText
                wrapMode: Text.WrapAnywhere
            }
            Label {
                Layout.fillWidth: true
                visible: !!root.snapshot
                readonly property var result: root.snapshot
                text: result ? qsTr("Eligible pages: %1").arg(result.eligible_pages.slice(0, 12).join(", ") || qsTr("none"))
                    + (result.eligible_pages.length > 12 ? qsTr(" (first 12 shown)") : "")
                    + (result.fallback_all_pages ? qsTr(" · Fallback to enabled pages") : "")
                    + (result.scenario === "vrchat" && !result.simulated_vrchat_detected ? qsTr(" · VRChat detector disabled") : "")
                    : ""
                textFormat: Text.PlainText
                wrapMode: Text.WrapAnywhere
            }
            Label {
                Layout.fillWidth: true
                visible: !!root.snapshot
                readonly property var result: root.snapshot
                text: result ? qsTr("Chatbox: %1/%2 graphemes · custom redaction rules: %3")
                    .arg(result.chatbox_graphemes).arg(result.chatbox_limit).arg(result.privacy_settings.custom_pattern_count) : ""
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
            }
            Label {
                objectName: "nixpresencePreviewRules"
                Layout.fillWidth: true
                visible: !!root.snapshot
                readonly property var rules: root.snapshot?.privacy_settings
                text: rules ? qsTr("Configured hiding — hostname: %1 · username: %2 · IP: %3 · SSID: %4")
                    .arg(rules.hide_hostname ? qsTr("on") : qsTr("off"))
                    .arg(rules.hide_username ? qsTr("on") : qsTr("off"))
                    .arg(rules.hide_ip ? qsTr("on") : qsTr("off"))
                    .arg(rules.hide_ssid_configured ? qsTr("on") : qsTr("off")) : ""
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
            }
            Label {
                objectName: "nixpresencePreviewDiscordAssets"
                Layout.fillWidth: true
                visible: !!root.snapshot
                readonly property var configured: root.snapshot?.privacy_settings?.hide_discord_assets_configured
                text: configured === true ? qsTr("Discord asset hiding configured: on")
                    : configured === false ? qsTr("Discord asset hiding configured: off")
                    : qsTr("Discord asset hiding: not reported by this CLI")
                textFormat: Text.PlainText
                wrapMode: Text.WordWrap
            }
            TextArea {
                objectName: "nixpresencePreviewChatbox"
                Layout.fillWidth: true
                visible: !!root.snapshot
                text: root.snapshot ? root.snapshot.chatbox : ""
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAnywhere
                Accessible.name: qsTr("Synthetic chatbox preview")
                readOnly: true
                selectByMouse: true
            }
        }
    }
}
