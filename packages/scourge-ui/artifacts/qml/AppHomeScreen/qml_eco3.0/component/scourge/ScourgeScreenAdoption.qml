// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Adoption: inventory diff (managed vs owner data), Detect -> Verify ->
// Snapshot -> Adopt. A modified managed file blocks before any write.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "adoptionScreen"
    property var adoption: ({})
    property bool wide: true
    property bool locked: false
    signal backClicked()
    signal adoptClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property var steps: root.adoption.steps || ["Detect", "Verify", "Snapshot", "Adopt"]
    property int currentStep: root.adoption.currentStep || 0
    property var inventory: root.adoption.inventory || []

    Rectangle {
        width: parent.width
        height: 60
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        ScourgeButton {
            x: 24
            anchors.verticalCenter: parent.verticalCenter
            width: 190
            height: 48
            compact: true
            label: "‹ Overview"
            variant: "ghost"
            onClicked: root.backClicked()
        }
        QText {
            x: 224
            anchors.verticalCenter: parent.verticalCenter
            text: "Adopt — " + (root.adoption.packageName || "legacy package")
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
        ScourgePill {
            visible: root.adoption.blocked === true
            anchors.right: parent.right
            anchors.rightMargin: 20
            anchors.verticalCenter: parent.verticalCenter
            text: "BLOCKED"
            tone: "danger"
        }
    }

    Row {
        id: stepper
        x: 24
        y: 68
        spacing: 8
        Repeater {
            model: root.steps
            delegate: Rectangle {
                width: (root.width - 48 - 3 * 8) / 4
                height: 44
                radius: 6
                color: index < root.currentStep ? theme.successSoft
                       : index === root.currentStep ? theme.accentSoft : theme.surfaceAlt
                border.width: 1
                border.color: index === root.currentStep ? theme.accent : theme.border
                QText {
                    anchors.centerIn: parent
                    text: (index + 1) + "  " + modelData
                    color: index < root.currentStep ? theme.success
                           : index === root.currentStep ? theme.accent : theme.muted
                    font.pixelSize: theme.fontMicro
                    font.bold: index === root.currentStep
                }
            }
        }
    }

    Rectangle {
        y: 122
        x: 24
        width: parent.width - 48
        height: 54
        color: theme.surface
        border.width: 1
        border.color: theme.border
        QText {
            objectName: "adoptionSummary"
            x: 16
            anchors.verticalCenter: parent.verticalCenter
            text: root.adoption.summary || "MANAGED ? · verify pending"
            color: theme.text
            font.pixelSize: theme.fontSmall
            font.bold: true
        }
        QText {
            anchors.right: parent.right
            anchors.rightMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            text: root.adoption.ownerSummary || ""
            color: theme.secondary
            font.pixelSize: theme.fontMicro
            elide: Text.ElideRight
        }
    }

    Item {
        id: inventoryHost
        objectName: "adoptionInventory"
        x: 24
        y: 186
        width: parent.width - 48
        height: 216

        Rectangle {
            width: parent.width
            height: 34
            color: theme.surfaceAlt
            QText { x: 12; y: 6; text: "Component"; color: theme.muted; font.pixelSize: theme.fontMicro }
            QText { x: parent.width * 0.48; y: 6; text: "Expected"; color: theme.muted; font.pixelSize: theme.fontMicro }
            QText { x: parent.width * 0.66; y: 6; text: "Found"; color: theme.muted; font.pixelSize: theme.fontMicro }
            QText { x: parent.width * 0.84; y: 6; text: "Verdict"; color: theme.muted; font.pixelSize: theme.fontMicro }
        }

        ListView {
            y: 34
            width: parent.width
            height: parent.height - 34
            model: root.inventory
            clip: true
            delegate: Rectangle {
                width: inventoryHost.width
                height: 54
                color: modelData.origin === "owner" ? theme.surfaceAlt : theme.surface
                border.width: 1
                border.color: theme.border
                QText {
                    x: 12
                    width: parent.width * 0.40
                    anchors.verticalCenter: parent.verticalCenter
                    text: modelData.component
                    color: theme.text
                    font.pixelSize: theme.fontMicro
                    elide: Text.ElideRight
                }
                QText {
                    x: parent.width * 0.46
                    width: parent.width * 0.16
                    anchors.verticalCenter: parent.verticalCenter
                    text: modelData.expected
                    color: theme.muted
                    font.pixelSize: theme.fontMicro
                    font.family: "monospace"
                    elide: Text.ElideMiddle
                }
                QText {
                    x: parent.width * 0.63
                    width: parent.width * 0.16
                    anchors.verticalCenter: parent.verticalCenter
                    text: modelData.found
                    color: modelData.verdict === "modified" ? theme.danger : theme.secondary
                    font.pixelSize: theme.fontMicro
                    font.family: "monospace"
                    elide: Text.ElideMiddle
                }
                QText {
                    x: parent.width * 0.80
                    width: parent.width * 0.19
                    anchors.verticalCenter: parent.verticalCenter
                    text: modelData.verdict + " · " + modelData.origin
                    color: modelData.verdict === "match" ? theme.success
                           : modelData.verdict === "modified" ? theme.danger : theme.muted
                    font.pixelSize: theme.fontMicro
                    elide: Text.ElideRight
                }
            }
        }
    }

    QText {
        objectName: "adoptionNotice"
        x: 24
        y: 414
        width: parent.width - 260
        text: "Adopt writes a receipt only — no install, no service start, no MICOM grants."
        color: theme.secondary
        font.pixelSize: theme.fontMicro
        elide: Text.ElideRight
    }

    ScourgeButton {
        objectName: "adoptionBlockedButton"
        x: 24
        y: 450
        width: parent.width - 260
        height: theme.primaryButtonHeight
        label: root.adoption.blocked
               ? "Adopt blocked — " + (root.adoption.stopReason || "verification failed")
               : "Adopt " + (root.adoption.managedCount || "") + " verified files"
        variant: root.adoption.blocked ? "danger" : "primary"
        enabled: !root.adoption.blocked && !root.locked
        onClicked: root.adoptClicked()
    }
    ScourgeButton {
        x: parent.width - 212
        y: 450
        width: 188
        height: theme.primaryButtonHeight
        label: "Close"
        variant: "secondary"
        onClicked: root.backClicked()
    }
}
