// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Page-chrome localization helper. The vendor TranslationsModel resolves a
// dynamic source string through getDefineLocalize(); unknown sources fall back
// to the English label so the page never renders blank. Reading textUpdate in
// the same call makes every binding that calls tr() re-evaluate on a language
// change, which is the stock + AppHomeModel.textUpdate idiom.
pragma Singleton
import QtQuick 2.0

QtObject {
    // A singleton property, not only a direct read in the function, so a
    // caller binding records the dependency and re-evaluates on a language
    // change.
    // Keep the vendor counter type (int or string); only its change matters.
    readonly property var textTick: typeof AppHomeModel !== "undefined"
                                     ? AppHomeModel.textUpdate : 0

    function tr(label) {
        var tick = textTick
        if (tick < 0) tick = 0
        if (typeof TranslationsModel === "undefined"
                || TranslationsModel.getDefineLocalize === undefined)
            return label
        var translated = TranslationsModel.getDefineLocalize(label)
        return translated !== undefined && translated !== null
               && String(translated).length > 0 ? translated : label
    }
}
