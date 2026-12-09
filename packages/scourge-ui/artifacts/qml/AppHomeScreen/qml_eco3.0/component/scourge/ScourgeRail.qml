// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property int current: 0
    property string mode: "permissioned"
    property bool preview: true
    property string connectionState: "probing"
    property bool rootMode: false
    property var labels: ["Overview", "Packages", "Layout", "Diagnostics", "Settings"]
    property string footerState: "WIP · offline-validated"
    signal selected(int index)

    width: theme.railWidthFor(parent ? parent.width : 1280)
    height: theme.bodyHeight
    color: theme.rail

    ScourgeTheme { id: theme }

    QText {
        x: 28
        y: 16
        text: "SCOURGE"
        color: theme.text
        font.pixelSize: theme.fontSecondary
        font.bold: true
        font.letterSpacing: 1
    }
    QText {
        x: 28
        y: 46
        text: "PLATFORM · V0.8/dev"
        color: theme.muted
        font.pixelSize: theme.fontMicro
    }

    Repeater {
        objectName: "railRepeater"
        model: root.labels
        delegate: Item {
            objectName: "railItem_" + index
            y: 72 + index * 78
            width: root.width
            height: 78

            Rectangle {
                anchors.fill: parent
                color: root.current === index ? theme.selected
                       : railArea.pressed ? theme.surfacePressed : "transparent"
            }
            Rectangle {
                visible: root.current === index
                width: 6
                height: parent.height
                color: theme.accent
            }
            Rectangle {
                x: 32
                anchors.verticalCenter: parent.verticalCenter
                width: 18
                height: 18
                radius: 3
                rotation: 45
                color: root.current === index ? theme.accent : "transparent"
                border.width: 2
                border.color: root.current === index ? theme.accent : theme.muted
            }
            QText {
                objectName: "railLabel_" + index
                x: 68
                anchors.verticalCenter: parent.verticalCenter
                text: modelData
                color: root.current === index ? theme.text : theme.secondary
                font.pixelSize: theme.fontSecondary
                font.bold: root.current === index
            }
            MouseArea {
                id: railArea
                anchors.fill: parent
                onClicked: root.selected(index)
            }
        }
    }

    Rectangle {
        y: 462
        width: parent.width
        height: 1
        color: theme.border
    }
    QText {
        objectName: "railConnection"
        x: 28
        y: 476
        text: root.connectionState === "connected" ? "Manager API · connected"
              : root.connectionState === "preview" ? "Manager unavailable · preview"
              : "Manager API · connecting…"
        color: root.connectionState === "connected" ? theme.success
               : root.connectionState === "preview" ? theme.warning : theme.muted
        font.pixelSize: theme.fontMicro
    }
    QText {
        x: 28
        y: 506
        width: parent.width - 56
        text: root.rootMode
              ? "Root mode ON · persists"
              : root.connectionState === "connected" ? "Permissioned · 1 owner key"
              : root.connectionState === "preview" ? root.footerState
                              : "Waiting for manager…"
        color: root.rootMode ? theme.danger : theme.muted
        font.pixelSize: theme.fontMicro
        elide: Text.ElideRight
    }
}
