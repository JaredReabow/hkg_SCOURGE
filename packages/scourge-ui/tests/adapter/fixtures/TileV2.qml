// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Package-shaped adapter tile fixture (generation 1). The adapter owns
// geometry; this file never binds x/y/width/height/visible.
import QtQuick 2.0

Item {
    id: root

    signal activated()

    property int qmlGeneration: 2
    property string qmlBuild: "v2"
    property string title: "Package"
    property string subtitle: ""
    property string glyph: "A"
    property var entry: null

    Rectangle {
        anchors.fill: parent
        radius: 10
        color: "#19252c"
        border.color: "#2b4652"
        border.width: 2
    }

    Text {
        anchors.centerIn: parent
        text: root.title
        color: "#f2f5f8"
        font.pixelSize: 34
        elide: Text.ElideRight
        width: parent.width - 40
        horizontalAlignment: Text.AlignHCenter
    }

    Text {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 18
        text: "qml " + root.qmlBuild
        color: "#5d7a86"
        font.pixelSize: 16
    }

    MouseArea {
        anchors.fill: parent
        onClicked: root.activated()
    }
}
