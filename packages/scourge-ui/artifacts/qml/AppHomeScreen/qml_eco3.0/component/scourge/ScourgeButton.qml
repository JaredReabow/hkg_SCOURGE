// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property string label: ""
    property string variant: "secondary"
    property bool compact: false
    property bool pressActive: false
    signal clicked()

    width: 220
    height: compact ? theme.touchHeight : theme.primaryButtonHeight
    radius: 10
    color: !enabled ? theme.surfaceAlt
           : root.pressActive ? theme.surfacePressed
           : root.variant === "primary" ? theme.accent
           : root.variant === "danger" ? theme.danger
           : root.variant === "ghost" ? "transparent"
           : theme.surfacePressed
    border.width: root.variant === "secondary" || root.variant === "ghost" ? 1 : 0
    border.color: theme.border
    opacity: enabled ? 1.0 : 0.65

    ScourgeTheme { id: theme }

    QText {
        anchors.centerIn: parent
        width: parent.width - 24
        text: root.label
        color: !root.enabled ? theme.muted
               : root.variant === "primary" ? theme.onAccent
               : root.variant === "danger" ? theme.text
               : theme.text
        font.pixelSize: root.compact ? theme.fontCaption : theme.fontSecondary
        font.bold: root.variant === "primary" || root.variant === "danger"
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
    }

    MouseArea {
        anchors.fill: parent
        enabled: root.enabled
        onPressed: root.pressActive = true
        onExited: root.pressActive = false
        onReleased: {
            if (root.pressActive && root.enabled) root.clicked()
            root.pressActive = false
        }
    }
}
