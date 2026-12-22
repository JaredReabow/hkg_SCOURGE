// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test fixture only. This is not an installed package page.
import QtQuick 6.0

Item {
    id: root
    property string label: "wifi"
    property bool opened: false
    property bool closed: false
    property bool embedded: false
    property int currentTab: -1
    property int openCount: 0
    signal goHome()

    function open() {
        opened = true
        closed = false
        openCount++
    }

    function close() {
        opened = false
        closed = true
    }

    Rectangle {
        anchors.fill: parent
        color: "#172029"
        Text {
            anchors.centerIn: parent
            text: "WiFi section fixture " + root.currentTab
                          + (root.embedded ? " (embedded)" : "")
            color: "#ffffff"
            font.pixelSize: 33
        }
    }
}
