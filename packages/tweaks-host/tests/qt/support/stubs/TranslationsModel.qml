// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock TranslationsModel singleton. Only one string
// is translated, on textUpdate == 1, so the page test can prove the lookup and
// the AppHomeModel.textUpdate re-evaluation without claiming a real ts catalog.
pragma Singleton
import QtQuick 2.0

QtObject {
    function getDefineLocalize(label) {
        if (AppHomeModel.textUpdate === 1) {
            if (label === "Close") return "Schließen"
            if (label === "setting") return "Einstellung"
            if (label === "settings") return "Einstellungen"
            if (label === "action") return "Aktion"
            if (label === "actions") return "Aktionen"
        }
        return label
    }
}
