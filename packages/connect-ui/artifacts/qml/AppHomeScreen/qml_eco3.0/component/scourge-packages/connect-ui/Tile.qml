// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// WIP passive adapter tile for the Connect package skeleton.
// The adapter owns cell placement and geometry; this tile only paints and emits activated().
import QtQuick 2.0

Item {
    id: root
    property int qmlGeneration: 1
    property bool pressActive: false
    signal activated()

    Rectangle {
        anchors.fill: parent
        radius: 10
        color: root.pressActive ? "#243642" : "#19252c"
        border.color: root.pressActive ? "#07a8df" : "#2b4652"
        border.width: 2
    }

    Image {
        id: icon
        anchors.top: parent.top
        anchors.topMargin: 51
        anchors.horizontalCenter: parent.horizontalCenter
        width: 99
        height: 99
        smooth: true
        source: "assets/connect_icon_n.png"
    }

    Text {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: icon.bottom
        anchors.verticalCenterOffset: 38
        text: "Connect"
        textFormat: Text.PlainText
        color: "#f2f5f8"
        font.pixelSize: 39
        horizontalAlignment: Text.AlignHCenter
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        onPressed: root.pressActive = true
        onPositionChanged: if (!containsMouse) root.pressActive = false
        onReleased: {
            if (root.pressActive && containsMouse)
                root.activated()
            root.pressActive = false
        }
    }
}
