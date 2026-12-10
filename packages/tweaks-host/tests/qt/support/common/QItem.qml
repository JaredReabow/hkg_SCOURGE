// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock QItem touch base. It mirrors the documented
// contract used by the Tweaks controls: press state, slide-off cancel, 650 ms
// press-and-hold, a release signal and beep gating. The product component is
// shipped by AppHomeScreen; no vendor code is copied.
import QtQuick 2.0
import ScourgeStubs 1.0

Item {
    id: root
    property int groupID: -1
    property int indexFocus: -1
    property bool mousePressed: false
    property bool mousePresseLong: false
    property bool forceFocus: false
    property bool usingBeepSound: false

    signal itemIsFocused()
    signal pressed()
    signal released()
    signal released_sata(var data)
    signal released_contentY(var data)
    signal pressAndHold()
    signal canceled()

    function isPressed() { return root.mousePressed }
    function itemPressed() { root.mousePressed = true; root.pressed() }
    function itemReleased() {
        if (!root.mousePressed) return
        root.mousePressed = false
        root.released()
        if (root.usingBeepSound)
            QML_Handler.qmlSendEvtKey(0)
    }
    function itemCanceled() {
        if (!root.mousePressed) return
        root.mousePressed = false
        root.canceled()
    }
    function itemPressAndHold() {
        root.mousePresseLong = true
        root.pressAndHold()
    }

    MouseArea {
        id: area
        anchors.fill: parent
        enabled: root.enabled
        preventStealing: true
        onPressed: root.itemPressed()
        onPositionChanged: if (root.mousePressed && !containsMouse) root.itemCanceled()
        onReleased: if (containsMouse) root.itemReleased()
        onCanceled: root.itemCanceled()
    }

    Timer {
        interval: 650
        running: root.mousePressed
        repeat: false
        onTriggered: if (root.mousePressed) root.itemPressAndHold()
    }
}
