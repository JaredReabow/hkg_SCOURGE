// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Popup card in the 678/972/1260 width classes, 100 ms fade-in, dim shield.
import QtQuick 2.0
import "../common"

Item {
    id: root
    anchors.fill: parent
    visible: false
    z: 5000
    property string title: ""
    property string body: ""
    property int cardWidth: 972
    property int cardHeight: 480
    property bool inputVisible: false
    property string inputPlaceholder: ""
    property string inputText: ""
    property string primaryLabel: "Close"
    property string secondaryLabel: ""
    property bool danger: false
    signal accepted()
    signal dismissed()
    signal inputEdited(string text)

    opacity: visible ? 1 : 0
    Behavior on opacity { NumberAnimation { duration: 100; easing.type: Easing.InOutQuad } }

    ScourgeTheme { id: theme }

    Rectangle {
        anchors.fill: parent
        color: theme.shield
    }
    MouseArea {
        anchors.fill: parent
        onClicked: root.dismissed()
    }

    Rectangle {
        id: card
        width: Math.min(root.cardWidth, root.width - 48)
        height: Math.min(root.cardHeight, root.height - 48)
        anchors.centerIn: parent
        radius: 12
        color: theme.surface
        border.width: 2
        border.color: root.danger ? theme.danger : theme.border

        MouseArea {
            anchors.fill: parent
            onClicked: {}
            onWheel: wheel.accepted = true
        }

        QText {
            objectName: "dialogTitle"
            x: 32
            y: 24
            width: parent.width - 64
            text: root.title
            color: root.danger ? theme.danger : theme.text
            font.pixelSize: theme.fontHeading
            font.bold: true
            elide: Text.ElideRight
        }

        QText {
            objectName: "dialogBody"
            x: 32
            y: 86
            width: parent.width - 64
            height: root.inputVisible ? 170 : parent.height - 230
            text: root.body
            color: theme.secondary
            font.pixelSize: theme.fontSmall
            lineHeightMode: Text.FixedHeight
            lineHeight: 33
            wrapMode: Text.WordWrap
        }

        Rectangle {
            id: inputBox
            visible: root.inputVisible
            x: 32
            y: parent.height - 178
            width: parent.width - 64
            height: theme.touchHeight
            color: theme.surfaceAlt
            border.width: 1
            border.color: theme.border
            radius: 6
            QText {
                anchors.left: parent.left
                anchors.leftMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                visible: input.text.length === 0
                text: root.inputPlaceholder
                color: theme.muted
                font.pixelSize: theme.fontSmall
            }
            TextInput {
                id: input
                anchors.fill: parent
                anchors.leftMargin: 16
                anchors.rightMargin: 16
                verticalAlignment: TextInput.AlignVCenter
                color: theme.text
                font.pixelSize: theme.fontSecondary
                font.family: "monospace"
                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                onTextChanged: {
                    if (text !== root.inputText) root.inputText = text
                    root.inputEdited(text)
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
                visible: root.secondaryLabel.length > 0
                width: 220
                height: theme.primaryButtonHeight
                label: root.secondaryLabel
                variant: "secondary"
                onClicked: root.dismissed()
            }
            ScourgeButton {
                objectName: "dialogPrimaryButton"
                width: 300
                height: theme.primaryButtonHeight
                label: root.primaryLabel
                variant: root.danger ? "danger" : "primary"
                onClicked: root.accepted()
            }
        }
    }
}
