// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test fixture only. This is not an installed package page.
import QtQuick 6.0

Item {
    id: root
    property string label: "networking-ssh"
    property bool opened: false
    property bool closed: false
    property bool embedded: false
    signal goHome()

    function open() {
        opened = true
        closed = false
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
            text: "networking-ssh component fixture"
            color: "#ffffff"
            font.pixelSize: 33
        }
    }
}
