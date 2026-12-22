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
    property bool toggleVisible: false
    property string toggleLabel: ""
    property string toggleDetail: ""
    property bool toggleChecked: false
    property string primaryLabel: "Close"
    property string secondaryLabel: ""
    property bool danger: false
    signal accepted()
    signal dismissed()
    signal inputEdited(string text)
    // One-way: the owner's click asks the page to change its state; the
    // checkbox itself only renders `toggleChecked`, so a stale dialog can
    // never show a permission the page did not grant.
    signal toggleClicked(bool checked)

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

        Flickable {
            id: bodyScroll
            objectName: "dialogBodyScroll"
            x: 32
            y: 86
            width: parent.width - 64
            height: root.inputVisible ? (root.toggleVisible ? 140 : 170)
                                      : parent.height - 230
            contentWidth: width
            contentHeight: bodyText.height
            clip: true
            interactive: contentHeight > height
            flickableDirection: Flickable.VerticalFlick
            boundsBehavior: Flickable.StopAtBounds

            QText {
                id: bodyText
                objectName: "dialogBody"
                x: 0
                y: 0
                width: bodyScroll.width
                height: Math.max(bodyScroll.height, contentHeight)
                text: root.body
                color: theme.secondary
                font.pixelSize: theme.fontSmall
                lineHeightMode: Text.FixedHeight
                lineHeight: 33
                wrapMode: Text.WordWrap
            }
        }

        Rectangle {
            id: toggleRow
            objectName: "dialogToggle"
            visible: root.toggleVisible
            x: 32
            y: bodyScroll.y + bodyScroll.height + 8
            width: parent.width - 64
            height: 96
            radius: 6
            color: theme.surfaceAlt
            border.width: 1
            border.color: root.toggleChecked ? theme.warning : theme.border

            Rectangle {
                id: checkBox
                anchors.left: parent.left
                anchors.leftMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                width: theme.checkboxSize - 12
                height: theme.checkboxSize - 12
                radius: 4
                color: "transparent"
                border.width: 2
                border.color: root.toggleChecked ? theme.warning : theme.muted
                Rectangle {
                    visible: root.toggleChecked
                    anchors.centerIn: parent
                    width: 18
                    height: 18
                    radius: 2
                    color: theme.warning
                }
            }

            QText {
                objectName: "dialogToggleLabel"
                x: 16 + checkBox.width + 16
                y: 12
                width: parent.width - 48 - checkBox.width
                text: root.toggleLabel
                color: theme.text
                font.pixelSize: theme.fontSmall
                font.bold: true
                elide: Text.ElideRight
            }
            QText {
                objectName: "dialogToggleDetail"
                x: 16 + checkBox.width + 16
                y: 44
                width: parent.width - 48 - checkBox.width
                height: 44
                text: root.toggleDetail
                color: root.toggleChecked ? theme.warning : theme.muted
                font.pixelSize: theme.fontMicro
                wrapMode: Text.WordWrap
                elide: Text.ElideRight
            }

            MouseArea {
                anchors.fill: parent
                onClicked: root.toggleClicked(!root.toggleChecked)
            }
        }

        Rectangle {
            id: inputBox
            visible: root.inputVisible
            x: 32
            y: root.toggleVisible ? toggleRow.y + toggleRow.height + 8
                                  : parent.height - 178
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
