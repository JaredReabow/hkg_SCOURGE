// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Shared tokens for the SCOURGE full-screen overlay.
//
// Palette policy: stock text/accent roles come from HomeThemeHelper when the
// vendor host provides it. The SCOURGE surface colours below are a documented
// fallback shim for (a) the Qt offscreen test and (b) hosts without the helper.
// No other SCOURGE QML file carries literal colours.
//
// Type and geometry follow docs/ui/tokens.md and the consensus UX:
// header 90 + body 540, rail 336/300, rows 108, primary buttons 78,
// body 39 / secondary 33, popup widths 678/972/1260, motion 150/100 ms.
import QtQuick 2.0
import "prefs"

QtObject {
    id: theme

    property bool stockNight: {
        if (typeof AppHomeModel === "undefined") return true
        if (AppHomeModel.dayLightSuffix === undefined) return true
        return AppHomeModel.dayLightSuffix !== "#GUI_DAY"
    }
    property bool night: ScourgePrefs.themeMode === "night" ? true
                       : ScourgePrefs.themeMode === "day" ? false : stockNight

    function role(name, fallback) {
        // Manual day/night is a SCOURGE-surface override; the stock helper's
        // text roles describe the stock shell, not this palette.
        if (ScourgePrefs.themeMode !== "stock") return fallback
        if (typeof HomeThemeHelper === "undefined") return fallback
        var value = HomeThemeHelper[name]
        if (value === undefined || value === null || value === "") return fallback
        return value
    }

    // Typography (docs/ui/tokens.md §6).
    property int fontTitle: Math.round(48 * ScourgePrefs.textScale)
    property int fontHeading: Math.round(42 * ScourgePrefs.textScale)
    property int fontBody: Math.round(39 * ScourgePrefs.textScale)
    property int fontSecondary: Math.round(33 * ScourgePrefs.textScale)
    property int fontCaption: Math.round(27 * ScourgePrefs.textScale)
    property int fontSmall: Math.round(24 * ScourgePrefs.textScale)
    property int fontMicro: Math.round(21 * ScourgePrefs.textScale)

    // Geometry.
    property int headerHeight: 90
    property int bodyHeight: 540
    property int topBarHeight: 60
    property int footerHeight: 90
    property int rowHeight: 108
    property int consentRowHeight: 78
    property int primaryButtonHeight: 78
    property int touchHeight: 54
    property int checkboxSize: 44
    property int systemStripHeight: 54
    property int quickActionHeight: 48
    property int popupMin: 678
    property int popupMid: 972
    property int popupMax: 1260

    // Motion (docs/ui/tokens.md §7).
    property int motionPage: 150
    property int motionPopup: 100
    property int holdMs: 650
    property int terminalIdleMs: 300000

    function railWidthFor(totalWidth) {
        return totalWidth >= 1600 ? 336 : 300
    }

    // Fallback shim: eco3.0 day/night anchors plus SCOURGE state surfaces.
    property color bg: night ? "#060a10" : "#eef3f6"
    property color header: night ? "#0b1118" : "#ffffff"
    property color rail: night ? "#0a0f15" : "#e8eef2"
    property color surface: night ? "#101922" : "#ffffff"
    property color surfaceAlt: night ? "#16222d" : "#f1f6f8"
    property color surfacePressed: night ? "#1b2b38" : "#e2edf3"
    property color selected: night ? "#173247" : "#d8edf7"
    property color border: night ? "#22313d" : "#c5d5de"
    property color divider: night ? "#1a2731" : "#dce6eb"
    property color text: role("normalTextColor", night ? "#b6c1c8" : "#62797f")
    property color secondary: role("normalContentTextColor", night ? "#8aa0ac" : "#4d626b")
    property color muted: night ? "#62797f" : "#6a7f87"
    property color accent: role("pressTextColor", "#07a8df")
    property color onAccent: night ? "#04151d" : "#ffffff"
    property color accentSoft: night ? "#0d3a4d" : "#d3edf8"
    property color success: night ? "#3ddc97" : "#0a7d5a"
    property color successSoft: night ? "#123b2f" : "#d9f2e8"
    property color warning: night ? "#f0b45a" : "#a86400"
    property color warningSoft: night ? "#4a3518" : "#f8e9cf"
    property color danger: night ? "#ff6b6b" : "#c62828"
    property color dangerSoft: night ? "#4a1f24" : "#f6dcdc"
    property color disabled: night ? "#4e4e4e" : "#8a9aa2"
    property color shield: "#99000000"
    property color overlayDim: night ? "#b3000000" : "#66000000"

    function stateLabel(pkg) {
        if (!pkg) return "unknown"
        if (pkg.state === "deprecated") return "[deprecated]"
        if (pkg.state === "legacy") return "[legacy install]"
        if (pkg.adopted) return "[installed] [adopted]"
        if (pkg.protected) return "[installed] [protected]"
        return "[installed]"
    }

    function stateTone(pkg) {
        if (!pkg) return "neutral"
        if (pkg.state === "deprecated") return "danger"
        if (pkg.state === "legacy") return "warning"
        if (pkg.protected) return "neutral"
        return "accent"
    }

    function trustLabel(trust) {
        if (trust === "owner-key") return "[owner key]"
        if (trust === "image-baked") return "[image-baked]"
        if (trust === "unverified") return "[unverified]"
        if (trust === "signed") return "[signed]"
        return "[unknown]"
    }

    function trustTone(trust) {
        if (trust === "unverified") return "danger"
        if (trust === "image-baked") return "warning"
        if (trust === "owner-key") return "success"
        return "accent"
    }

    function levelTone(level) {
        if (level === "error") return "danger"
        if (level === "warn") return "warning"
        return "neutral"
    }

    function levelColor(level) {
        if (level === "error") return theme.danger
        if (level === "warn") return theme.warning
        if (level === "debug") return theme.muted
        return theme.secondary
    }
}
