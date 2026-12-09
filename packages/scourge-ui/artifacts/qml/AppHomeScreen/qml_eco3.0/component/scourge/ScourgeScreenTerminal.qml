// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Terminal tool under Diagnostics: acknowledgement + 650 ms hold, fixed-pitch
// console, 5-minute idle close (owned by the page), no full-screen TUI claim.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "terminalScreen"
    property bool open: false
    property bool acknowledged: false
    property double holdProgress: 0
    property string text: ""
    property string sessionId: "local"
    property string notice: ""
    property bool wide: true
    signal acknowledgeToggled()
    signal holdStarted()
    signal holdEnded()
    signal sendLine(string line)
    signal sendKey(string key)
    signal closeRequested()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    // Gate -----------------------------------------------------------------
    Item {
        objectName: "terminalGate"
        visible: !root.open
        width: parent.width
        height: parent.height

        Rectangle {
            width: Math.min(root.wide ? 972 : 678, root.width - 48)
            height: root.wide ? 420 : 500
            anchors.centerIn: parent
            radius: 12
            color: theme.surface
            border.width: 2
            border.color: theme.warning

            QText {
                x: 32
                y: 24
                width: parent.width - 64
                text: "Owner root shell"
                color: theme.text
                font.pixelSize: theme.fontHeading
                font.bold: true
            }
            QText {
                x: 32
                y: 78
                width: parent.width - 64
                height: root.wide ? 120 : 200
                text: "The command console runs as root. It opens only with this acknowledgement and a 650 ms hold. The manager re-checks the Park server-side; this screen is not the authorization. It closes on leaving Diagnostics, foreground loss, Home/Star, a system popup or 5 minutes idle."
                color: theme.secondary
                font.pixelSize: theme.fontSmall
                lineHeightMode: Text.FixedHeight
                lineHeight: 30
                wrapMode: Text.WordWrap
            }

            Item {
                x: 32
                y: root.wide ? 206 : 292
                width: parent.width - 64
                height: 54
                Rectangle {
                    id: ackBox
                    objectName: "terminalAck"
                    x: 0
                    anchors.verticalCenter: parent.verticalCenter
                    width: theme.checkboxSize
                    height: theme.checkboxSize
                    radius: 6
                    color: root.acknowledged ? theme.accent : theme.surfaceAlt
                    border.width: 2
                    border.color: root.acknowledged ? theme.accent : theme.muted
                    QText {
                        anchors.centerIn: parent
                        visible: root.acknowledged
                        text: "✓"
                        color: theme.onAccent
                        font.pixelSize: theme.fontSecondary
                        font.bold: true
                    }
                }
                QText {
                    x: 60
                    width: parent.width - 60
                    anchors.verticalCenter: parent.verticalCenter
                    text: "I understand this is a root console and will use it only while parked."
                    color: theme.text
                    font.pixelSize: theme.fontMicro
                    wrapMode: Text.WordWrap
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: root.acknowledgeToggled()
                }
            }

            Rectangle {
                id: holdButton
                objectName: "terminalHoldButton"
                x: 32
                y: root.wide ? 280 : 366
                width: 440
                height: theme.primaryButtonHeight
                radius: 10
                color: root.acknowledged ? theme.surfacePressed : theme.surfaceAlt
                border.width: 2
                border.color: root.acknowledged ? theme.warning : theme.border
                opacity: root.acknowledged ? 1 : 0.6
                Rectangle {
                    width: parent.width * root.holdProgress
                    height: parent.height
                    radius: parent.radius
                    color: theme.warningSoft
                }
                QText {
                    anchors.centerIn: parent
                    text: root.holdProgress > 0 ? "Keep holding…"
                          : "Hold to open console · 650 ms"
                    color: root.acknowledged ? theme.warning : theme.muted
                    font.pixelSize: theme.fontSecondary
                    font.bold: true
                }
                MouseArea {
                    anchors.fill: parent
                    enabled: root.acknowledged
                    onPressed: root.holdStarted()
                    onReleased: root.holdEnded()
                    onCanceled: root.holdEnded()
                }
            }

            QText {
                x: 32
                y: root.wide ? 370 : 456
                width: parent.width - 64
                text: "Command console — full-screen TUI apps not supported."
                color: theme.muted
                font.pixelSize: theme.fontMicro
                elide: Text.ElideRight
            }
        }
    }

    // Open console ---------------------------------------------------------
    Item {
        visible: root.open
        width: parent.width
        height: parent.height

        Rectangle {
            width: parent.width
            height: 54
            color: theme.surfaceAlt
            QText {
                x: 24
                anchors.verticalCenter: parent.verticalCenter
                text: "ROOT SHELL · session " + root.sessionId
                color: theme.danger
                font.pixelSize: theme.fontMicro
                font.family: "monospace"
                font.bold: true
            }
            QText {
                anchors.right: closeButton.left
                anchors.rightMargin: 18
                anchors.verticalCenter: parent.verticalCenter
                text: "idle close 5:00"
                color: theme.muted
                font.pixelSize: theme.fontMicro
                font.family: "monospace"
            }
            ScourgeButton {
                id: closeButton
                anchors.right: parent.right
                anchors.rightMargin: 20
                anchors.verticalCenter: parent.verticalCenter
                width: 140
                height: 42
                compact: true
                label: "Close"
                variant: "secondary"
                onClicked: root.closeRequested()
            }
        }

        TextEdit {
            id: consoleView
            objectName: "terminalConsole"
            x: 24
            y: 66
            width: parent.width - 48
            height: 280
            readOnly: true
            text: root.text.length > 0 ? root.text : "$ "
            color: theme.text
            selectionColor: theme.accentSoft
            selectedTextColor: theme.text
            font.pixelSize: theme.fontSmall
            font.family: "monospace"
            wrapMode: TextEdit.NoWrap
            clip: true
            onTextChanged: cursorPosition = length
        }

        Rectangle {
            x: 24
            y: 354
            width: parent.width - 48
            height: theme.touchHeight
            color: theme.surface
            border.width: 1
            border.color: theme.accent
            radius: 6
            QText {
                visible: terminalInput.text.length === 0
                x: 14
                anchors.verticalCenter: parent.verticalCenter
                text: "$ command"
                color: theme.muted
                font.pixelSize: theme.fontSmall
                font.family: "monospace"
            }
            TextInput {
                id: terminalInput
                objectName: "terminalInput"
                anchors.fill: parent
                anchors.leftMargin: 14
                anchors.rightMargin: 110
                verticalAlignment: TextInput.AlignVCenter
                color: theme.text
                font.pixelSize: theme.fontSmall
                font.family: "monospace"
                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                onAccepted: {
                    root.sendLine(text)
                    text = ""
                }
            }
            QText {
                anchors.right: parent.right
                anchors.rightMargin: 14
                anchors.verticalCenter: parent.verticalCenter
                text: "Send ⏎"
                color: theme.accent
                font.pixelSize: theme.fontSmall
            }
            MouseArea {
                anchors.fill: parent
                onClicked: terminalInput.forceActiveFocus()
            }
        }

        Row {
            x: 24
            y: 416
            spacing: 4
            Repeater {
                model: ["Ctrl-C", "Tab", "Esc", "Up", "Down", "Left", "Right", "Back"]
                delegate: Rectangle {
                    width: 86
                    height: 38
                    radius: 6
                    color: keyMouse.pressed ? theme.surfacePressed : theme.surfaceAlt
                    border.width: 1
                    border.color: theme.border
                    QText {
                        anchors.centerIn: parent
                        text: modelData
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                    }
                    MouseArea {
                        id: keyMouse
                        anchors.fill: parent
                        onClicked: root.sendKey(modelData)
                    }
                }
            }
        }

        Flow {
            x: 24
            y: 466
            width: parent.width - 48
            spacing: 3
            Repeater {
                model: "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789 _-./".split("")
                delegate: Rectangle {
                    width: modelData === " " ? 70 : (root.wide ? 36 : 30)
                    height: 30
                    radius: 4
                    color: letterMouse.pressed ? theme.surfacePressed : theme.surface
                    border.width: 1
                    border.color: theme.border
                    QText {
                        anchors.centerIn: parent
                        text: modelData === " " ? "space" : modelData
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                    }
                    MouseArea {
                        id: letterMouse
                        anchors.fill: parent
                        onClicked: root.sendKey(modelData)
                    }
                }
            }
        }
    }
}
