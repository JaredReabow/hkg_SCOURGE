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
    // Layout follows one vertical rhythm from console to controls to the
    // in-page QWERTY keyboard. When the stock OSK is up it is a bottom popup:
    // the keyboard hides and console + input + editing keys compress into the
    // ~250 px strip above it.
    property bool oskVisible: Qt.inputMethod.visible
    // True while the command field owns keyboard focus; the page uses this
    // (plus Qt.inputMethod.visible) to distinguish the stock OSK from other
    // system popups that must still close the root shell.
    property bool inputFocused: terminalInput.activeFocus
    property int marginX: 24
    property int consoleTop: 64
    property int editH: 40
    property int inputH: theme.touchHeight
    property int kbGap: 4
    property int kbKeyHeight: 44
    property int kbHeight: 4 * kbKeyHeight + 3 * kbGap
    property int kbTop: oskVisible ? 0 : height - 10 - kbHeight
    property int editY: oskVisible ? 220 : kbTop - 8 - editH
    property int inputY: oskVisible ? 156 : editY - 8 - inputH
    property int consoleHeight: oskVisible ? 84 : inputY - consoleTop - 8
    property int editGap: 4
    property int editKeyWidth: Math.min(120, Math.floor((width - 2 * marginX - 7 * editGap) / 8))
    property int kbKeyWidth: Math.min(88, Math.floor((width - 2 * marginX - 10 * kbGap) / 11))
    property int kbGridWidth: 11 * kbKeyWidth + 10 * kbGap
    signal acknowledgeToggled()
    signal holdStarted()
    signal holdEnded()
    signal sendLine(string line)
    signal sendKey(string key)
    signal closeRequested()
    signal oskToggleRequested()

    height: theme.bodyHeight
    onOpenChanged: if (!open) terminalInput.text = ""

    ScourgeTheme { id: theme }

    // ---- command-line editing -------------------------------------------
    // The command field is the line buffer; the shell receives the line once
    // on Enter/Send. Backspace and Left/Right edit the field natively,
    // Up/Down walk local command history, Tab inserts on the same line Enter
    // submits, and Esc/Ctrl-C or a Back on an empty field reach the PTY.
    property var history: []
    property int historyIndex: 0
    property string historyDraft: ""

    function pushHistory(line) {
        if (line.length === 0) return
        if (history.length === 0 || history[history.length - 1] !== line)
            history = history.concat([line])
        historyIndex = history.length
    }
    function historyPrev() {
        if (history.length === 0) return
        if (historyIndex >= history.length) historyDraft = terminalInput.text
        if (historyIndex > 0) historyIndex--
        terminalInput.text = history[historyIndex]
        terminalInput.cursorPosition = terminalInput.text.length
    }
    function historyNext() {
        if (historyIndex < history.length - 1) {
            historyIndex++
            terminalInput.text = history[historyIndex]
        } else {
            historyIndex = history.length
            terminalInput.text = historyDraft
        }
        terminalInput.cursorPosition = terminalInput.text.length
    }
    function insertText(s) {
        var pos = terminalInput.cursorPosition
        terminalInput.text = terminalInput.text.substring(0, pos) + s
                              + terminalInput.text.substring(pos)
        terminalInput.cursorPosition = pos + s.length
    }
    // The key caps show uppercase QWERTY labels; shell commands are
    // lowercase by default, like a phone keyboard.
    function insertKey(k) {
        if (k.length === 1 && k >= "A" && k <= "Z") root.insertText(k.toLowerCase())
        else root.insertText(k)
    }
    function deleteBack() {
        var pos = terminalInput.cursorPosition
        if (pos > 0) {
            terminalInput.text = terminalInput.text.substring(0, pos - 1)
                                  + terminalInput.text.substring(pos)
            terminalInput.cursorPosition = pos - 1
        } else if (terminalInput.text.length === 0) {
            root.sendKey("Back")
        }
    }
    function moveLeft() {
        if (terminalInput.cursorPosition > 0) terminalInput.cursorPosition--
    }
    function moveRight() {
        if (terminalInput.cursorPosition < terminalInput.text.length)
            terminalInput.cursorPosition++
    }
    function handleKey(key) {
        if (key === "Ctrl-C") {
            terminalInput.text = ""
            root.sendKey("Ctrl-C")
        } else if (key === "Tab") root.insertText("\t")
        else if (key === "Esc") root.sendKey("Esc")
        else if (key === "Up") root.historyPrev()
        else if (key === "Down") root.historyNext()
        else if (key === "Left") root.moveLeft()
        else if (key === "Right") root.moveRight()
        else if (key === "Back") root.deleteBack()
    }
    function submitInput() {
        var line = terminalInput.text
        root.pushHistory(line)
        terminalInput.text = ""
        root.sendLine(line)
    }
    // Pin the console to the newest output on whole-line boundaries so the
    // top visible row is never a clipped sliver of a glyph.
    function scrollConsoleToEnd() {
        var lines = root.text.length > 0 ? root.text.split("\n").length : 1
        var lineH = consoleView.contentHeight / Math.max(1, lines)
        if (lineH <= 0) {
            consoleFlick.contentY = Math.max(0, consoleFlick.contentHeight - consoleFlick.height)
            return
        }
        var visibleLines = Math.max(1, Math.floor(consoleFlick.height / lineH))
        consoleFlick.contentY = Math.max(0, consoleFlick.contentHeight - visibleLines * lineH)
    }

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
                text: "The command console runs as root. It opens only with this acknowledgement and a 650 ms hold. The manager re-checks the Park server-side; this screen is not the authorization. It closes on leaving Diagnostics, foreground loss, Home/Star, a system popup (except the on-screen keyboard while typing) or 5 minutes idle."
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
                        text: "X"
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
                id: sessionTitle
                x: root.marginX
                anchors.verticalCenter: parent.verticalCenter
                width: Math.max(0, idleHint.x - x - 16)
                text: "ROOT SHELL · session " + root.sessionId
                color: theme.danger
                font.pixelSize: theme.fontMicro
                font.family: "monospace"
                font.bold: true
                elide: Text.ElideRight
            }
            QText {
                id: idleHint
                anchors.right: oskButton.left
                anchors.rightMargin: 16
                anchors.verticalCenter: parent.verticalCenter
                text: "idle 5:00"
                color: theme.secondary
                font.pixelSize: theme.fontMicro
                font.family: "monospace"
            }
            ScourgeButton {
                id: oskButton
                objectName: "terminalOskButton"
                anchors.right: closeButton.left
                anchors.rightMargin: 10
                anchors.verticalCenter: parent.verticalCenter
                width: 148
                height: 42
                compact: true
                label: root.oskVisible ? "Hide KB" : "Show KB"
                variant: "secondary"
                onClicked: {
                    if (!root.oskVisible) terminalInput.forceActiveFocus()
                    root.oskToggleRequested()
                }
            }
            ScourgeButton {
                id: closeButton
                anchors.right: parent.right
                anchors.rightMargin: 20
                anchors.verticalCenter: parent.verticalCenter
                width: 112
                height: 42
                compact: true
                label: "Close"
                variant: "secondary"
                onClicked: root.closeRequested()
            }
        }

        Rectangle {
            id: consolePanel
            x: root.marginX
            y: root.consoleTop
            width: parent.width - 2 * root.marginX
            height: root.consoleHeight
            radius: 8
            color: theme.surface
            border.width: 1
            border.color: theme.border
            clip: true

            Flickable {
                id: consoleFlick
                anchors.fill: parent
                anchors.margins: 12
                contentWidth: consoleView.width
                contentHeight: consoleView.height
                clip: true
                interactive: true
                boundsBehavior: Flickable.StopAtBounds
                onHeightChanged: root.scrollConsoleToEnd()

                TextEdit {
                    id: consoleView
                    objectName: "terminalConsole"
                    width: consoleFlick.width
                    height: contentHeight
                    readOnly: true
                    selectByMouse: true
                    text: root.text.length > 0 ? root.text : "$ "
                    color: theme.text
                    selectionColor: theme.accentSoft
                    selectedTextColor: theme.text
                    font.pixelSize: theme.fontSmall
                    font.family: "monospace"
                    wrapMode: TextEdit.NoWrap
                    onTextChanged: {
                        cursorPosition = length
                        root.scrollConsoleToEnd()
                    }
                }
            }
        }

        Rectangle {
            x: root.marginX
            y: root.inputY
            width: parent.width - 2 * root.marginX
            height: root.inputH
            color: theme.surface
            border.width: terminalInput.activeFocus ? 2 : 1
            border.color: terminalInput.activeFocus ? theme.accent : theme.border
            radius: 8
            // Focus handle sits behind the TextInput so taps on the field
            // itself reach the input method; taps on the Send button strip
            // still focus the field.
            MouseArea {
                anchors.fill: parent
                onClicked: terminalInput.forceActiveFocus()
            }
            QText {
                visible: terminalInput.text.length === 0
                x: 14
                anchors.verticalCenter: parent.verticalCenter
                text: "$ command"
                color: theme.secondary
                font.pixelSize: theme.fontSmall
                font.family: "monospace"
            }
            TextInput {
                id: terminalInput
                objectName: "terminalInput"
                anchors.fill: parent
                anchors.leftMargin: 14
                anchors.rightMargin: 124
                verticalAlignment: TextInput.AlignVCenter
                color: theme.text
                font.pixelSize: theme.fontSmall
                font.family: "monospace"
                inputMethodHints: Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                onAccepted: root.submitInput()
                // Hardware-keyboard editing keys: Backspace and Left/Right are
                // left to the TextInput itself; Up/Down walk local history,
                // Tab inserts on the line and Esc/Ctrl-C reach the PTY.
                Keys.onPressed: {
                    if (event.key === Qt.Key_Tab) {
                        root.handleKey("Tab"); event.accepted = true
                    } else if (event.key === Qt.Key_Escape) {
                        root.handleKey("Esc"); event.accepted = true
                    } else if (event.key === Qt.Key_Up) {
                        root.handleKey("Up"); event.accepted = true
                    } else if (event.key === Qt.Key_Down) {
                        root.handleKey("Down"); event.accepted = true
                    } else if (event.key === Qt.Key_C && (event.modifiers & Qt.ControlModifier)) {
                        root.handleKey("Ctrl-C"); event.accepted = true
                    }
                }
            }
            // Explicit Send button for touch users (the OSK Enter key also
            // triggers onAccepted).
            Rectangle {
                id: sendButton
                objectName: "terminalSendButton"
                anchors.right: parent.right
                anchors.rightMargin: 6
                anchors.verticalCenter: parent.verticalCenter
                width: 104
                height: parent.height - 12
                radius: 6
                color: sendMouse.pressed ? theme.surfacePressed : theme.surfaceAlt
                border.width: 1
                border.color: theme.accent
                QText {
                    anchors.centerIn: parent
                    text: "Send"
                    color: theme.accent
                    font.pixelSize: theme.fontMicro
                    font.bold: true
                }
                MouseArea {
                    id: sendMouse
                    anchors.fill: parent
                    onClicked: root.submitInput()
                }
            }
        }

        Row {
            x: root.marginX
            y: root.editY
            spacing: root.editGap
            Repeater {
                model: ["Ctrl-C", "Tab", "Esc", "Up", "Down", "Left", "Right", "Back"]
                delegate: Rectangle {
                    width: root.editKeyWidth
                    height: root.editH
                    radius: 6
                    color: keyMouse.pressed ? theme.surfacePressed : theme.surface
                    border.width: 1
                    border.color: theme.border
                    QText {
                        anchors.centerIn: parent
                        width: parent.width - 8
                        horizontalAlignment: Text.AlignHCenter
                        elide: Text.ElideRight
                        text: modelData
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                        font.family: "monospace"
                    }
                    MouseArea {
                        id: keyMouse
                        anchors.fill: parent
                        onClicked: root.handleKey(modelData)
                    }
                }
            }
        }

        // In-page QWERTY keyboard, used until the stock OSK is raised.
        Item {
            id: keyboardPad
            objectName: "terminalKeyboard"
            visible: !root.oskVisible
            x: 0
            y: root.kbTop
            width: parent.width
            height: root.kbHeight

            Component {
                id: kbKeyDelegate
                Rectangle {
                    width: root.kbKeyWidth
                    height: root.kbKeyHeight
                    radius: 6
                    color: kbMouse.pressed ? theme.surfacePressed : theme.surface
                    border.width: 1
                    border.color: theme.border
                    QText {
                        anchors.centerIn: parent
                        text: modelData === " " ? "space" : modelData
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                        font.family: "monospace"
                    }
                    MouseArea {
                        id: kbMouse
                        anchors.fill: parent
                        onClicked: root.insertKey(modelData)
                    }
                }
            }

            Item {
                id: kbGrid
                width: root.kbGridWidth
                height: root.kbHeight
                anchors.horizontalCenter: parent.horizontalCenter

                Row {
                    y: 0
                    x: (kbGrid.width - (10 * root.kbKeyWidth + 9 * root.kbGap)) / 2
                    spacing: root.kbGap
                    Repeater {
                        model: "QWERTYUIOP".split("")
                        delegate: kbKeyDelegate
                    }
                }
                Row {
                    y: root.kbKeyHeight + root.kbGap
                    x: (kbGrid.width - (9 * root.kbKeyWidth + 8 * root.kbGap)) / 2
                    spacing: root.kbGap
                    Repeater {
                        model: "ASDFGHJKL".split("")
                        delegate: kbKeyDelegate
                    }
                }
                Row {
                    y: 2 * (root.kbKeyHeight + root.kbGap)
                    x: 0
                    spacing: root.kbGap
                    Repeater {
                        model: "ZXCVBNM_-./".split("")
                        delegate: kbKeyDelegate
                    }
                }
                Row {
                    y: 3 * (root.kbKeyHeight + root.kbGap)
                    x: 0
                    spacing: root.kbGap
                    Repeater {
                        model: "0123456789 ".split("")
                        delegate: kbKeyDelegate
                    }
                }
            }
        }
    }
}
