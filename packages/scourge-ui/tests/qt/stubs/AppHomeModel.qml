// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
pragma Singleton
import QtQuick 6.0

QtObject {
    property bool isWideScr: false
    property bool isAtOtherApp: false
    property bool sysPopupShowing: false
    property bool requestHomeByPP: false
    property string dayLightSuffix: "#GUI_NIGHT"
    property bool drivingRestriction: false
    property int currentScreen: 0
    property int currentHomeAdvancedPageIdx: 0
    signal buttonBackClicked()
}
