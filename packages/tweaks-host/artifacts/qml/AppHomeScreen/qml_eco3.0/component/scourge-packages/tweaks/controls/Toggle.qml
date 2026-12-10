// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Boolean control on the stock QItem touch base: press state, slide-off
// cancel and beep come from the base; the visual is the stock check icon
// (co_btn_check_{on,off}_{n,p,d}), not a hand-drawn pill. Day/night comes from
// Q_ThemeImage and the theme palette from HomeThemeHelper.
import QtQuick 2.0
import "../../../common"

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

    onReleased: if (root.row) root.row.commit(!root.value)
}
