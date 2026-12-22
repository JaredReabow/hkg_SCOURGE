// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property string mode: "permissioned"
    property string vehicleState: "unknown"
    property bool jobVisible: false
    property string jobText: ""
    property bool jobUnseen: false
    property bool wide: true
    signal closeClicked()
    signal jobClicked()

    width: parent.width
    height: theme.headerHeight
    color: theme.header

    ScourgeTheme { id: theme }

    property string vehicleText: vehicleState === "parked"
                                  ? "Parked · gear P"
                                  : vehicleState === "moving"
                                    ? "Vehicle moving — changes locked"
                                    : "Vehicle state unknown — changes locked"
    property string vehicleTone: vehicleState === "parked" ? "success"
                                 : vehicleState === "moving" ? "warning" : "danger"
    property color vehicleBg: vehicleTone === "success" ? theme.successSoft
                              : vehicleTone === "warning" ? theme.warningSoft : theme.dangerSoft
    property color vehicleFg: vehicleTone === "success" ? theme.success
                              : vehicleTone === "warning" ? theme.warning : theme.danger

    QText {
        id: title
        x: 24
        anchors.verticalCenter: parent.verticalCenter
        text: "SCOURGE"
        color: theme.text
        font.pixelSize: theme.fontHeading
        font.bold: true
        font.letterSpacing: 2
    }

    QText {
        visible: root.wide
        anchors.left: title.right
        anchors.leftMargin: 18
        anchors.verticalCenter: parent.verticalCenter
        text: "Package platform · V0.8/dev"
        color: theme.muted
        font.pixelSize: theme.fontCaption
    }

    Row {
        anchors.right: closeButton.left
        anchors.rightMargin: 18
        anchors.verticalCenter: parent.verticalCenter
        spacing: 12

        Rectangle {
            visible: root.mode === "root"
            width: 120
            height: 54
            radius: 27
            color: theme.dangerSoft
            border.width: 1
            border.color: theme.danger
            QText {
                anchors.centerIn: parent
                text: "ROOT MODE"
                color: theme.danger
                font.pixelSize: theme.fontMicro
                font.bold: true
            }
        }

        Rectangle {
            id: vehicleChip
            width: 430
            height: 54
            radius: 27
            color: root.vehicleBg
            border.width: 1
            border.color: root.vehicleFg
            Rectangle {
                x: 16
                anchors.verticalCenter: parent.verticalCenter
                width: 12
                height: 12
                radius: 6
                color: root.vehicleFg
            }
            QText {
                objectName: "vehicleChipText"
                x: 38
                width: parent.width - 54
                anchors.verticalCenter: parent.verticalCenter
                text: root.vehicleText
                color: root.vehicleFg
                font.pixelSize: theme.fontSmall
                elide: Text.ElideRight
            }
        }

        Rectangle {
            id: jobChip
            visible: root.jobVisible
            width: 260
            height: 54
            radius: 27
            color: root.jobUnseen ? theme.warningSoft : theme.accentSoft
            border.width: 1
            border.color: root.jobUnseen ? theme.warning : theme.accent
            Rectangle {
                x: 16
                anchors.verticalCenter: parent.verticalCenter
                width: 12
                height: 12
                radius: 6
                color: root.jobUnseen ? theme.warning : theme.accent
            }
            QText {
                objectName: "jobChipText"
                x: 38
                width: parent.width - 54
                anchors.verticalCenter: parent.verticalCenter
                text: root.jobText
                color: root.jobUnseen ? theme.warning : theme.accent
                font.pixelSize: theme.fontSmall
                elide: Text.ElideRight
            }
            MouseArea {
                anchors.fill: parent
                onClicked: root.jobClicked()
            }
        }
    }

    Rectangle {
        id: closeButton
        width: 132
        height: 54
        anchors.right: parent.right
        anchors.rightMargin: 16
        anchors.verticalCenter: parent.verticalCenter
        radius: 10
        color: closeArea.pressed ? theme.surfacePressed : theme.surfaceAlt
        border.width: 1
        border.color: theme.border
        QText {
            anchors.centerIn: parent
            text: "Close"
            color: theme.text
            font.pixelSize: theme.fontCaption
        }
        MouseArea {
            id: closeArea
            anchors.fill: parent
            onClicked: root.closeClicked()
        }
    }

    Rectangle {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: 1
        color: theme.border
    }
}
