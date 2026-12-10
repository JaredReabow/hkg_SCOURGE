// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// BATTERY_PAYLOAD_260128
// Legacy-path battery switch. Keep in sync with
// package/component/scourge-packages/battery/BatterySwitch.qml.
// 96x48 follows the page's 52-78 px control scale; the track uses the
// eco3.0 accent role and the same day/night surfaces as the page.
import QtQuick 2.0
import "common"
import HMIEVENTS 1.0

Item {
    id: root
    width: 96
    height: 48
    property bool checked: false
    property bool switchEnabled: true
    // Stock interaction rules (styleguide §4): beep on release, and a
    // slide-off press cancels the click.
    property bool pressActive: false
    signal toggled()

    readonly property bool night: {
        if (typeof AppHomeModel === "undefined") return true
        if (AppHomeModel.dayLightSuffix === undefined) return true
        return AppHomeModel.dayLightSuffix !== "#GUI_DAY"
    }
    readonly property color accent: {
        if (typeof HomeThemeHelper !== "undefined"
                && HomeThemeHelper.pressTextColor !== undefined
                && HomeThemeHelper.pressTextColor !== "")
            return HomeThemeHelper.pressTextColor
        return night ? "#17BEB0" : "#07A8DF"
    }
    readonly property color offTrack: night ? "#3A4E5C" : "#8A9AA2"
    readonly property color offTrackPressed: night ? "#2E3F4B" : "#76868F"
    readonly property color accentPressed: night ? "#12A597" : "#068FC0"
    readonly property color knobColor: night ? "#F2F6F8" : "#FFFFFF"

    opacity: switchEnabled ? 1.0 : 0.45

    Rectangle {
        id: track
        anchors.fill: parent
        radius: height / 2
        color: root.checked
               ? (root.pressActive ? root.accentPressed : root.accent)
               : (root.pressActive ? root.offTrackPressed : root.offTrack)
        border.width: 0
    }

    Rectangle {
        id: knob
        width: parent.height - 12
        height: width
        radius: width / 2
        y: 6
        x: root.checked ? parent.width - width - 6 : 6
        color: root.knobColor

        Behavior on x {
            NumberAnimation { duration: 120; easing.type: Easing.OutQuad }
        }
    }

    MouseArea {
        anchors.fill: parent
        enabled: root.switchEnabled
        onPressed: root.pressActive = true
        onPositionChanged: if (!containsMouse) root.pressActive = false
        onReleased: {
            if (root.pressActive) {
                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                root.toggled()
            }
            root.pressActive = false
        }
        onCanceled: root.pressActive = false
    }
}
