// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE: example package tile, deliberately minimal.
// Contract: expose signal activated() and paint inside the dimensions the
// adapter assigns. This file has no x/y/width/height/visible binding and no
// AppHomeModel access; the adapter owns all placement and grid state.
import QtQuick 2.0

Item {
    id: root

    signal activated()

    property int qmlGeneration: 1
    property string qmlBuild: "v1"
    property string title: "Package"
    property string subtitle: "Adapter tile"
    property string glyph: "A"
    property bool pressActive: false

    Rectangle {
        anchors.fill: parent
        radius: 10
        color: root.pressActive ? "#243642" : "#19252c"
        border.color: root.pressActive ? "#07a8df" : "#2b4652"
        border.width: 2
    }

    Rectangle {
        x: 24
        y: 24
        width: 72
        height: 72
        radius: 12
        color: "#12303a"
        border.color: "#1e5b6c"
        border.width: 1

        Text {
            anchors.centerIn: parent
            text: root.glyph
            color: "#7fd7ea"
            font.pixelSize: 40
            font.bold: true
        }
    }

    Text {
        x: 24
        y: 116
        width: parent.width - 48
        text: root.title
        color: "#f2f5f8"
        font.pixelSize: 39
        elide: Text.ElideRight
    }

    Text {
        x: 24
        y: 166
        width: parent.width - 48
        text: root.subtitle
        color: "#9fb3c8"
        font.pixelSize: 28
        elide: Text.ElideRight
    }

    Rectangle {
        x: 24
        y: 205
        width: 104
        height: 30
        radius: 4
        color: "#12303a"

        Text {
            anchors.centerIn: parent
            text: "OPEN"
            color: "#7fd7ea"
            font.pixelSize: 18
            font.bold: true
        }
    }

    Text {
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.margins: 10
        text: "qml " + root.qmlBuild
        color: "#5d7a86"
        font.pixelSize: 15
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
