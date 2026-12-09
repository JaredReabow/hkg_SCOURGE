// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// 78 px consent row: 44 px checkbox, one warning, no accept-all.
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property var warning: ({})
    property int rowIndex: 0
    property bool accepted: false
    signal toggled(string id)

    objectName: "warningRow_" + rowIndex
    height: 78
    color: pressArea.pressActive ? theme.surfacePressed : theme.surface
    border.width: 1
    border.color: root.accepted ? theme.accent : theme.border

    ScourgeTheme { id: theme }

    Rectangle {
        id: checkbox
        x: 16
        anchors.verticalCenter: parent.verticalCenter
        width: theme.checkboxSize
        height: theme.checkboxSize
        radius: 6
        color: root.accepted ? theme.accent : theme.surfaceAlt
        border.width: 2
        border.color: root.accepted ? theme.accent : theme.muted
        QText {
            anchors.centerIn: parent
            visible: root.accepted
            text: "✓"
            color: theme.onAccent
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
    }

    QText {
        x: 78
        y: 7
        width: parent.width - 240
        text: root.warning.title || ""
        color: theme.text
        font.pixelSize: theme.fontCaption
        font.bold: true
        elide: Text.ElideRight
    }

    QText {
        x: 78
        y: 43
        width: parent.width - 240
        text: root.warning.body || ""
        color: theme.secondary
        font.pixelSize: theme.fontMicro
        elide: Text.ElideRight
    }

    ScourgePill {
        visible: root.warning.h1 === true
        anchors.right: warningId.left
        anchors.rightMargin: 12
        anchors.verticalCenter: parent.verticalCenter
        text: "H1"
        tone: "danger"
    }

    QText {
        id: warningId
        anchors.right: parent.right
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter
        text: root.warning.id || ""
        color: theme.muted
        font.pixelSize: theme.fontMicro
        elide: Text.ElideRight
    }

    MouseArea {
        id: pressArea
        anchors.fill: parent
        property bool pressActive: false
        onPressed: pressActive = true
        onPositionChanged: if (!containsMouse) pressActive = false
        onExited: pressActive = false
        onReleased: {
            if (pressActive) root.toggled(root.warning.id)
            pressActive = false
        }
    }
}
