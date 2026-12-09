// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE: example package page content.
// Passive content only. AdapterPageHost owns open()/close(), requested, the
// atOtherApp visibility binding, close hooks, and geometry. Package content
// tears down no global state and does not touch AppHomeModel.
import QtQuick 2.0

Item {
    id: root

    property int qmlGeneration: 1
    property string qmlBuild: "v1"
    property var entry: null
    property var pageHost: null
    signal closeRequested()

    Rectangle {
        anchors.fill: parent
        color: "#0e151a"
        z: 0
    }

    // The platform page host owns the input shield; this page is content.
    Item {
        anchors.fill: parent
        z: 1

        Rectangle {
            id: header
            width: parent.width
            height: 90
            color: "#152027"

            Text {
                x: 33
                anchors.verticalCenter: parent.verticalCenter
                text: root.entry ? root.entry.title : "Package"
                color: "#f2f5f8"
                font.pixelSize: 42
                font.bold: true
                elide: Text.ElideRight
                width: parent.width - 260
            }

            Rectangle {
                width: 120
                height: 54
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                radius: 8
                color: closeArea.pressed ? "#2b3947" : "#1d2731"

                Text {
                    anchors.centerIn: parent
                    text: "Close"
                    color: "#e6edf5"
                    font.pixelSize: 27
                }

                MouseArea {
                    id: closeArea
                    objectName: "pageClose"
                    anchors.fill: parent
                    onClicked: root.closeRequested()
                }
            }
        }

        Rectangle {
            x: 33
            y: 120
            width: parent.width - 66
            height: 220
            radius: 10
            color: "#12232a"
            border.color: "#1e5b6c"
            border.width: 2

            Text {
                x: 24
                y: 24
                width: parent.width - 48
                text: "Platform-owned page host"
                color: "#7fd7ea"
                font.pixelSize: 36
                font.bold: true
            }

            Text {
                x: 24
                y: 82
                width: parent.width - 48
                text: "This content was loaded from the registry entry named "
                      + (root.entry ? root.entry.id : "unknown")
                      + ". The adapter host, not the package, owns open/close, "
                      + "foreground loss, y=90, height=630 and z=2000."
                color: "#c7d5e3"
                font.pixelSize: 27
                wrapMode: Text.WordWrap
            }
        }

        Text {
            x: 33
            y: 380
            width: parent.width - 66
            text: "Background/foreground loss closes this page before another "
                  + "application can receive a click meant for it."
            color: "#9fb3c8"
            font.pixelSize: 26
            wrapMode: Text.WordWrap
        }

        Text {
            x: 33
            y: parent.height - 54
            text: "SPIKE content · y=90 · h=630 · adapter-owned lifecycle · qml "
                  + root.qmlBuild
            color: "#62797f"
            font.pixelSize: 22
        }
    }
}
