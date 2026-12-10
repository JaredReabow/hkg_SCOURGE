// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock HomeThemeHelper singleton. The product
// switches these roles at runtime; the stub follows AppHomeModel.dayLightSuffix
// so the page can be checked over both stock surfaces. Values are the documented
// ECO3 day records (docs/ui/tokens.md §4) and the night KMC text pair.
pragma Singleton
import QtQuick 2.0

QtObject {
    readonly property bool night: AppHomeModel.dayLightSuffix === "#GUI_NIGHT"
    readonly property color normalTextColor: night ? "#b6c1c8" : "#62797f"
    readonly property color normalContentTextColor: night ? "#b6c1c8" : "#6c858d"
    readonly property color pressTextColor: "#07a8df"
    readonly property color selectedTextColor: "#07a8df"
    readonly property color disableTextColor: night ? "#6f828c" : "#9e9e9e"
}
