// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Package-shaped adapter page fixture (generation 1). Passive content only;
// the host owns open/close, geometry, the shield and foreground loss.
import QtQuick 2.0

Item {
    id: root

    signal closeRequested()

    property int qmlGeneration: 1
    property string qmlBuild: "v1"
    property string drivingPolicy: "confirm"
    property var entry: null
    property var pageHost: null

    Rectangle {
        anchors.fill: parent
        color: "#0e151a"
    }

    Text {
        objectName: "pageTitle"
        x: 33
        y: 28
        width: parent.width - 200
        text: root.entry ? root.entry.title : "Package"
        color: "#f2f5f8"
        font.pixelSize: 42
        font.bold: true
        elide: Text.ElideRight
    }

    Text {
        objectName: "pageBuild"
        x: 33
        y: 100
        text: "page qml " + root.qmlBuild
        color: "#7fd7ea"
        font.pixelSize: 26
    }

    Rectangle {
        x: parent.width - 144
        y: 24
        width: 120
        height: 54
        radius: 8
        color: "#1d2731"

        Text {
            anchors.centerIn: parent
            text: "Close"
            color: "#e6edf5"
            font.pixelSize: 26
        }

        MouseArea {
            objectName: "pageClose"
            anchors.fill: parent
            onClicked: root.closeRequested()
        }
    }
}
