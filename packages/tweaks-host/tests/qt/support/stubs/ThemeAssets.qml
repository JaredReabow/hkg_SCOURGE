// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock defineModel image table. The page names
// defineModel.<key> in the product; prepare_qml.py renames that identifier
// here because a QML singleton cannot be named with a lower-case type name.
pragma Singleton
import QtQuick 2.0

QtObject {
    readonly property string co_bg_list_line_m: "stub://list-line"
    readonly property string home_bg_icon_n: "stub://tile-normal"
    readonly property string home_bg_icon_p: "stub://tile-press"
    readonly property string co_btn_check_on_n: "stub://check-on"
    readonly property string co_btn_check_on_p: "stub://check-on-press"
    readonly property string co_btn_check_on_d: "stub://check-on-disabled"
    readonly property string co_btn_check_off_n: "stub://check-off"
    readonly property string co_btn_check_off_p: "stub://check-off-press"
    readonly property string co_btn_check_off_d: "stub://check-off-disabled"
    readonly property string co_bg_popup_mid_t: "stub://popup-top"
    readonly property string co_bg_popup_mid_m: "stub://popup-middle"
    readonly property string co_bg_popup_mid_b: "stub://popup-bottom"
}
