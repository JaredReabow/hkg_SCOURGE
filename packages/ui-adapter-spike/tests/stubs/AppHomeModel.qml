// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline stand-in for the AppHomeScreen context property. The adapter only
// reads the foreground state used by the page contract.
pragma Singleton
import QtQuick 2.0

QtObject {
    property bool isAtOtherApp: false
    property int currentScreen: 0
    property int currentHomeAdvancedPageIdx: 0
    property bool requestHomeByPP: false
    property bool sysPopupShowing: false

    signal buttonBackClicked()

    function raiseBack() {
        buttonBackClicked()
    }
}
