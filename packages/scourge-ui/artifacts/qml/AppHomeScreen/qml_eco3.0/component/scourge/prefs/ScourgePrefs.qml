// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Shared UI preferences for the SCOURGE overlay. A QML singleton so every
// ScourgeTheme instance (page and components) follows one live setting.
pragma Singleton
import QtQuick 2.0

QtObject {
    // "stock" follows the head unit's day/night; "day"/"night" override the
    // SCOURGE surface palette only (the stock shell is untouched).
    property string themeMode: "stock"
    // 1.0 is the documented 39/33 body/secondary size.
    property real textScale: 1.0

    readonly property string themeLabel:
        themeMode === "day" ? "Day" : themeMode === "night" ? "Night" : "Follow stock"
    readonly property string textSizeLabel:
        textScale < 0.95 ? "Small" : textScale > 1.05 ? "Large" : "Stock"

    function cycleTheme() {
        themeMode = themeMode === "stock" ? "day"
                  : themeMode === "day" ? "night" : "stock"
    }
    function cycleTextSize() {
        textScale = textScale < 0.95 ? 1.0 : textScale < 1.05 ? 1.15 : 0.85
    }
}
