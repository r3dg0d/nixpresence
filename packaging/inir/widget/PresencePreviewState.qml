pragma Singleton
import QtQuick
import Quickshell

Singleton {
    id: root

    property bool shown: false
    property var snapshot: null
    property string notice: ""
    readonly property bool busy: preview.busy
    property int _session: 0
    property int _requestedSession: -1
    property string _scenario: ""

    function open(): void {
        if (shown)
            return;
        _session++;
        snapshot = null;
        notice = "";
        shown = true;
    }

    function close(): void {
        shown = false;
        _session++;
        snapshot = null;
        notice = "";
    }

    function render(scenario: string, profile: string): void {
        if (!shown || busy || (scenario !== "idle" && scenario !== "vrchat") || profile.length > 80)
            return;
        const args = [PresenceState.executable, "privacy", "preview", "--json", "--scenario", scenario];
        if (profile.trim())
            args.push("--profile=" + profile.trim());
        if (preview.run(args)) {
            _requestedSession = _session;
            _scenario = scenario;
            snapshot = null;
            notice = qsTr("Rendering synthetic preview…");
        }
    }

    function accept(raw: string): void {
        if (raw.length > 32768)
            throw Error("preview too large");
        const data = JSON.parse(raw);
        const privacy = data.privacy_settings;
        if (data.source !== "synthetic" || data.scenario !== _scenario ||
            (data.preview_scope !== undefined && data.preview_scope !== "chatbox_only") ||
            typeof data.profile !== "string" ||
            !["automatic", "configured", "explicit"].includes(data.profile_source) ||
            typeof data.simulated_vrchat_detected !== "boolean" ||
            typeof data.fallback_all_pages !== "boolean" ||
            !["static", "round_robin", "priority", "smart"].includes(data.rotation) ||
            !Array.isArray(data.eligible_pages) || data.eligible_pages.some(page => typeof page !== "string") ||
            typeof data.chatbox !== "string" || data.chatbox_limit !== 144 ||
            !Number.isInteger(data.chatbox_graphemes) || data.chatbox_graphemes < 0 ||
            data.chatbox_graphemes > data.chatbox_limit || !privacy ||
            ["hide_hostname", "hide_username", "hide_ip", "hide_ssid_configured"].some(key => typeof privacy[key] !== "boolean") ||
            (privacy.hide_discord_assets_configured !== undefined && typeof privacy.hide_discord_assets_configured !== "boolean") ||
            !Number.isInteger(privacy.custom_pattern_count) || privacy.custom_pattern_count < 0)
            throw Error("unsupported preview");
        snapshot = data;
        notice = "";
    }

    LocalCommandAction {
        id: preview
        commandTimeout: 2000
        onCompleted: (result, output) => {
            if (!root.shown || root._requestedSession !== root._session)
                return;
            if (result === "succeeded") {
                try {
                    root.accept(output);
                } catch (_) {
                    root.notice = qsTr("Could not read a supported synthetic preview.");
                }
            } else if (result === "unavailable") {
                root.notice = qsTr("The NixPresence CLI did not start.");
            } else if (result === "timed-out") {
                root.notice = qsTr("The preview timed out. Try again.");
            } else {
                root.notice = qsTr("Could not render the preview. Check the configured profile or try Automatic.");
            }
        }
    }
}
