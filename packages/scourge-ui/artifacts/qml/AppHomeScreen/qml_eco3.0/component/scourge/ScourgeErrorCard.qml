// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// One of the six stable safe-state cards. Every card names changed,
// unchanged and the next safe action; there is never an "install anyway".
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property var card: ({})
    property bool wide: true
    signal primaryClicked()
    signal secondaryClicked()

    width: root.wide ? 972 : 678
    height: 500
    radius: 12
    color: theme.surface
    border.width: 2
    border.color: theme.danger

    ScourgeTheme { id: theme }

    QText {
        id: title
        objectName: "errorTitle"
        x: 32
        y: 24
        width: parent.width - 64
        text: root.card.title || "Safe state"
        color: theme.text
        font.pixelSize: theme.fontHeading
        font.bold: true
        elide: Text.ElideRight
    }
    QText {
        x: 32
        y: 78
        width: parent.width - 64
        text: (root.card.code || "unknown_error") + " · nothing was guessed or retried"
        color: theme.danger
        font.pixelSize: theme.fontMicro
        font.family: "monospace"
        elide: Text.ElideRight
    }

    Column {
        x: 32
        y: 122
        width: parent.width - 64
        spacing: 14
        Repeater {
            model: [
                { label: "Changed", value: root.card.changed || "Nothing." },
                { label: "Unchanged", value: root.card.unchanged || "Unknown — treat as unchanged until verified." },
                { label: "Next safe action", value: root.card.next || "Close and check Diagnostics." }
            ]
            delegate: Item {
                width: parent.width
                height: 82
                QText {
                    x: 0
                    y: 0
                    text: modelData.label
                    color: theme.accent
                    font.pixelSize: theme.fontSmall
                    font.bold: true
                }
                QText {
                    objectName: modelData.label === "Next safe action" ? "errorNextAction" : ""
                    x: 0
                    y: 28
                    width: parent.width
                    text: modelData.value
                    color: theme.text
                    font.pixelSize: theme.fontSmall
                    wrapMode: Text.WordWrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                }
            }
        }
    }

    Row {
        anchors.right: parent.right
        anchors.rightMargin: 32
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 24
        spacing: 12
        ScourgeButton {
            width: 200
            height: 78
            compact: true
            label: root.card.secondary || "Close"
            variant: "secondary"
            onClicked: root.secondaryClicked()
        }
        ScourgeButton {
            width: 340
            height: 78
            compact: true
            label: root.card.primary || "Retry"
            variant: "primary"
            onClicked: root.primaryClicked()
        }
    }
}
