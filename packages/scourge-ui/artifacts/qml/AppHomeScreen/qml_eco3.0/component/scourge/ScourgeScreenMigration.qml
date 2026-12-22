// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// WiFi migration: old WiFi (deprecated, quarantined) -> Wifi1b -> wifi.
// Three steps; review goes through the separate multi-step warnings screen.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "migrationScreen"
    property var migration: ({})
    property bool wide: true
    property bool locked: false
    signal backClicked()
    signal reviewClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property var steps: root.migration.steps || []

    Rectangle {
        width: parent.width
        height: 60
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        ScourgeButton {
            x: 24
            anchors.verticalCenter: parent.verticalCenter
            width: 160
            height: 48
            compact: true
            label: "‹ WiFi"
            variant: "ghost"
            onClicked: root.backClicked()
        }
        QText {
            x: 202
            anchors.verticalCenter: parent.verticalCenter
            text: "WiFi migration — 3 steps"
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
        ScourgePill {
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            text: "old WiFi is quarantined"
            tone: "danger"
        }
    }

    Row {
        id: map
        objectName: "migrationMap"
        x: 24
        y: 68
        width: parent.width - 48
        height: 108
        spacing: 10

        Rectangle {
            width: (map.width - 48 - 4 * map.spacing) / 3
            height: 108
            radius: 10
            color: theme.dangerSoft
            border.width: 2
            border.color: theme.danger
            QText { x: 16; y: 12; text: root.migration.oldName || "Old WiFi"; color: theme.danger; font.pixelSize: theme.fontSmall; font.bold: true; elide: Text.ElideRight; width: parent.width - 32 }
            QText { x: 16; y: 46; text: (root.migration.oldVersion || "") + " · deprecated · never adoptable"; color: theme.secondary; font.pixelSize: theme.fontMicro; elide: Text.ElideRight; width: parent.width - 32 }
            QText { x: 16; y: 74; text: "STOP if present · no restore path"; color: theme.danger; font.pixelSize: theme.fontMicro }
        }
        QText {
            width: 24
            height: 108
            verticalAlignment: Text.AlignVCenter
            text: "→"
            color: theme.muted
            font.pixelSize: theme.fontSecondary
        }
        Rectangle {
            width: (map.width - 48 - 4 * map.spacing) / 3
            height: 108
            radius: 10
            color: theme.warningSoft
            border.width: 2
            border.color: theme.warning
            QText { x: 16; y: 12; text: root.migration.intermediateName || "Wifi1b"; color: theme.warning; font.pixelSize: theme.fontSmall; font.bold: true }
            QText { x: 16; y: 46; text: (root.migration.intermediateVersion || "") + " · legacy install"; color: theme.secondary; font.pixelSize: theme.fontMicro }
            QText { x: 16; y: 74; text: "adopt exactly · snapshot"; color: theme.warning; font.pixelSize: theme.fontMicro }
        }
        QText {
            width: 24
            height: 108
            verticalAlignment: Text.AlignVCenter
            text: "→"
            color: theme.muted
            font.pixelSize: theme.fontSecondary
        }
        Rectangle {
            width: (map.width - 48 - 4 * map.spacing) / 3
            height: 108
            radius: 10
            color: theme.successSoft
            border.width: 2
            border.color: theme.success
            QText { x: 16; y: 12; text: root.migration.finalName || "WiFi"; color: theme.success; font.pixelSize: theme.fontSmall; font.bold: true }
            QText { x: 16; y: 46; text: (root.migration.finalVersion || "") + " · maintained package"; color: theme.secondary; font.pixelSize: theme.fontMicro }
            QText { x: 16; y: 74; text: "steady state · no wifi1b id"; color: theme.success; font.pixelSize: theme.fontMicro }
        }
    }

    Column {
        id: stepList
        objectName: "migrationSteps"
        x: 24
        y: 186
        width: parent.width - 48
        spacing: 3
        Repeater {
            model: root.steps
            delegate: Rectangle {
                width: stepList.width
                height: 70
                color: theme.surface
                border.width: 1
                border.color: theme.border
                radius: 8
                Rectangle {
                    x: 14
                    anchors.verticalCenter: parent.verticalCenter
                    width: 40
                    height: 40
                    radius: 20
                    color: modelData.tone === "danger" ? theme.dangerSoft
                           : modelData.tone === "warning" ? theme.warningSoft : theme.accentSoft
                    QText {
                        anchors.centerIn: parent
                        text: index + 1
                        color: modelData.tone === "danger" ? theme.danger
                               : modelData.tone === "warning" ? theme.warning : theme.accent
                        font.pixelSize: theme.fontSmall
                        font.bold: true
                    }
                }
                QText {
                    x: 72
                    y: 8
                    width: parent.width - 100
                    text: modelData.title
                    color: theme.text
                    font.pixelSize: theme.fontSmall
                    font.bold: true
                    elide: Text.ElideRight
                }
                QText {
                    x: 72
                    y: 36
                    width: parent.width - 100
                    text: modelData.detail
                    color: theme.secondary
                    font.pixelSize: theme.fontMicro
                    elide: Text.ElideRight
                }
            }
        }
    }

    QText {
        objectName: "migrationOneWay"
        x: 24
        y: 410
        width: parent.width - 48
        text: "Rollback restores " + (root.migration.rollbackTarget || "Wifi1b")
              + ", not old WiFi. Old-WiFi removal is quarantined (one-way, no restore path): STOP and preserve state (docs/38 §3.1)."
        color: theme.warning
        font.pixelSize: theme.fontMicro
        wrapMode: Text.WordWrap
    }

    ScourgeButton {
        objectName: "migrationReview"
        x: 24
        y: 456
        width: 430
        height: theme.primaryButtonHeight
        label: "Review migration plan"
        variant: "primary"
        enabled: !root.locked
        onClicked: root.reviewClicked()
    }
    QText {
        x: 480
        y: 470
        width: parent.width - 520
        text: root.locked ? "Changes locked until a trusted fresh Park."
                          : "Multi-step plan: plan screen → warnings screen → Apply plan."
        color: root.locked ? theme.warning : theme.muted
        font.pixelSize: theme.fontMicro
        elide: Text.ElideRight
    }
}
