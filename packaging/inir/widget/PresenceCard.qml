import QtQuick
import QtQuick.Controls

StatusPill {
    id: root
    property string iiSlot: ""
    property string irisSlot: ""
    property var targetScreen

    text: "NixPresence · " + (PresenceState.checking ? "Checking…" : PresenceState.status)
    statusHelp: PresenceState.detail
    minimumPillWidth: 210
    rightPadding: previewButton.width + 10

    ToolButton {
        id: previewButton
        objectName: "nixpresenceOpenPrivacyPreview"
        anchors.right: parent.right
        anchors.rightMargin: 6
        anchors.verticalCenter: parent.verticalCenter
        width: 61
        height: Math.min(root.height, 32)
        text: qsTr("Preview")
        focusPolicy: Qt.StrongFocus
        Accessible.name: qsTr("Open synthetic privacy preview")
        onClicked: PresencePreviewState.open()
    }

    onClicked: PresenceState.refresh()
}
