// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock AppHomeModel singleton.
pragma Singleton
import QtQuick 2.0

QtObject {
    readonly property bool isWideScr: false
    property bool isAtOtherApp: false
    readonly property bool sysPopupShowing: false
    readonly property bool requestHomeByPP: false
    readonly property int currentScreen: 0
    readonly property int currentHomeAdvancedPageIdx: 0
    property string dayLightSuffix: "#GUI_DAY"
    property int textUpdate: 0
    signal buttonBackClicked()
}
