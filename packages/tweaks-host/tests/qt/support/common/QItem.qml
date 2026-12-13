// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub matching the car's base-only QItem: press/focus state,
// signals and the item* functions. It deliberately has no MouseArea, timer or
// beep, so a product control that relies on the base for input or sound fails
// here the same way it would on the unit. The product component is shipped by
// AppHomeScreen; no vendor code is copied.
import QtQuick 2.0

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
    signal released_sdata(var data)
    signal released_contentY(var data)
    signal pressAndHold()
    signal canceled()

    function isPressed() { return root.mousePressed }
    function itemPressed() { root.mousePressed = true; root.pressed() }
    function itemReleased() {
        if (!root.mousePressed) return
        root.mousePressed = false
        root.released()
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

    onXChanged: root.mousePressed = false
    onYChanged: root.mousePressed = false
}
