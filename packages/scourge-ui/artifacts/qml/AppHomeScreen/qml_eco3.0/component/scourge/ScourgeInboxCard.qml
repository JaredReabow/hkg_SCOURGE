// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Overview "Needs you" decision card. 108 px, one decision per row.
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property string title: ""
    property string body: ""
    property string tone: "accent" // accent | warning | danger
    property string badge: ""
    signal activated()

    height: 108
    color: pressArea.pressActive ? theme.surfacePressed : theme.surface
    border.width: 1
    border.color: theme.border

    ScourgeTheme { id: theme }

    function toneColor() {
        if (root.tone === "danger") return theme.danger
        if (root.tone === "warning") return theme.warning
        return theme.accent
    }

    Rectangle {
        width: 6
        height: parent.height
        color: toneColor()
    }

    QText {
        id: cardTitle
        x: 26
        y: 14
        width: parent.width - 150
        text: root.title
        color: theme.text
        font.pixelSize: theme.fontSecondary
        font.bold: true
        elide: Text.ElideRight
    }

    QText {
        id: cardBody
        x: 26
        y: 56
        width: parent.width - 150
        text: root.body
        color: theme.secondary
        font.pixelSize: theme.fontSmall
        elide: Text.ElideRight
    }

    QText {
        anchors.right: parent.right
        anchors.rightMargin: 26
        anchors.verticalCenter: parent.verticalCenter
        text: root.badge.length > 0 ? root.badge : "›"
        color: toneColor()
        font.pixelSize: root.badge.length > 0 ? theme.fontSmall : theme.fontSecondary
        font.bold: root.badge.length > 0
    }

    MouseArea {
        id: pressArea
        anchors.fill: parent
        property bool pressActive: false
        onPressed: pressActive = true
        onPositionChanged: if (!containsMouse) pressActive = false
        onExited: pressActive = false
        onReleased: {
            if (pressActive) root.activated()
            pressActive = false
        }
    }
}
