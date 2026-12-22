// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property string text: ""
    property string tone: "neutral"
    property bool interactive: false
    property bool selected: false
    signal clicked()

    width: label.implicitWidth + 28
    height: 42
    radius: 21
    color: root.selected ? theme.selected : root.toneBg(root.tone)
    border.width: root.tone === "neutral" ? 1 : 0
    border.color: theme.border

    ScourgeTheme { id: theme }

    function toneBg(value) {
        if (value === "accent") return theme.accentSoft
        if (value === "success") return theme.successSoft
        if (value === "warning") return theme.warningSoft
        if (value === "danger") return theme.dangerSoft
        return theme.surfacePressed
    }

    function toneFg(value) {
        if (value === "accent") return theme.accent
        if (value === "success") return theme.success
        if (value === "warning") return theme.warning
        if (value === "danger") return theme.danger
        return theme.secondary
    }

    QText {
        id: label
        anchors.centerIn: parent
        text: root.text
        color: root.toneFg(root.tone)
        font.pixelSize: theme.fontSmall
        font.bold: root.tone !== "neutral"
    }

    MouseArea {
        anchors.fill: parent
        enabled: root.interactive
        onClicked: root.clicked()
    }
}
