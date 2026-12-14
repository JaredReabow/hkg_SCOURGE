// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline stand-in for the AppHomeScreen context property. The production
// adapter reads only foreground, page and driving state from it.
pragma Singleton
import QtQuick 6.0

QtObject {
    property bool isAtOtherApp: false
    property bool sysPopupShowing: false
    property bool requestHomeByPP: false
    property bool drivingRestriction: false
    property int currentScreen: 0
    property int currentHomeAdvancedPageIdx: 0

    signal buttonBackClicked()

    function raiseBack() {
        buttonBackClicked()
    }
}
