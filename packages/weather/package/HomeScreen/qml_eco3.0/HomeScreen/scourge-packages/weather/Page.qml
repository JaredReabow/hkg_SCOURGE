// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0

Item {
    id: root
    width: 1920
    height: 720
    visible: false
    property bool opened: false
    signal closeRequested()

    function open() { opened = true; visible = true }
    function close() { opened = false; visible = false }
    function closed() { return !opened }

    Rectangle { anchors.fill: parent; color: "#111216" }
    Loader {
        anchors.fill: parent
        active: root.opened
        source: "/app/share/scourge/packages/weather/WeatherPage.qml"
    }
    Text {
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.rightMargin: 32
        anchors.bottomMargin: 10
        text: "By github.com/JaredReabow"
        color: "#8F949E"
        font.pixelSize: 15
    }
}
