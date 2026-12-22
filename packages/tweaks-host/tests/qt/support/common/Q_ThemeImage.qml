// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for Q_ThemeImage. The product appends the day/night
// suffix and resolves defineModel keys; the stub draws a check mark for the
// checkbox images so screenshots read like the stock toggle, and a panel for
// list lines and popup slices.
import QtQuick 2.0

Item {
    id: root
    property string themeSource: ""
    property int fillMode: Image.Stretch

    readonly property bool isCheck: themeSource.indexOf("check-") >= 0
    readonly property bool isOn: themeSource.indexOf("check-on") >= 0

    Rectangle {
        anchors.fill: parent
        visible: !root.isCheck
        color: "#263038"
    }

    Rectangle {
        visible: root.isCheck
        anchors.centerIn: parent
        width: 38
        height: 38
        radius: 4
        color: "transparent"
        border.width: 2
        border.color: root.isOn ? "#07a8df" : "#6c858d"
    }

    Text {
        visible: root.isCheck && root.isOn
        anchors.centerIn: parent
        text: "✓"
        font.pixelSize: 34
        color: "#07a8df"
    }
}
