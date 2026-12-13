// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Boolean control on the stock QItem base. The car's QItem is only a state
// and signal base, so this control supplies its own hit area: press/cancel
// drive itemPressed/itemCanceled, release commits and plays the stock beep.
// The visual is the stock check icon (co_btn_check_{on,off}_{n,p,d}), not a
// hand-drawn pill. Day/night comes from Q_ThemeImage.
import QtQuick 2.0
import "../../../common"
import HMIEVENTS 1.0

QItem {
    id: root
    width: 108
    height: 108
    property var row: null
    property var control: null
    property bool value: false
    property bool busy: false

    usingBeepSound: true
    enabled: !busy
    Accessible.role: Accessible.CheckBox
    Accessible.name: control ? control.title : "Toggle"
    Accessible.checked: value

    Q_ThemeImage {
        id: check
        anchors.centerIn: parent
        width: 56
        height: 56
        themeSource: root.value
                     ? (root.busy || !root.enabled
                        ? defineModel.co_btn_check_on_d
                        : (root.mousePressed
                           ? defineModel.co_btn_check_on_p
                           : defineModel.co_btn_check_on_n))
                     : (root.busy || !root.enabled
                        ? defineModel.co_btn_check_off_d
                        : (root.mousePressed
                           ? defineModel.co_btn_check_off_p
                           : defineModel.co_btn_check_off_n))
    }

    MouseArea {
        objectName: "tweaksToggleInput"
        anchors.fill: parent
        enabled: root.enabled
        preventStealing: true
        onPressed: root.itemPressed()
        onPositionChanged: if (root.mousePressed && !containsMouse)
                               root.itemCanceled()
        onReleased: {
            if (!root.mousePressed) return
            if (!containsMouse) {
                root.itemCanceled()
                return
            }
            root.itemReleased()
            if (root.usingBeepSound)
                QML_Handler.qmlSendEvtKey(
                    HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
        }
        onCanceled: root.itemCanceled()
    }

    onReleased: if (root.row) root.row.commit(!root.value)
}
