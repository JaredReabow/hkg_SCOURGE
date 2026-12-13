// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock Q_ThemeImage component. Not OEM code: the
// package tiles only bind themeSource and expect the Advanced-home cell size.
import QtQuick 6.0

Rectangle {
    property string themeSource: ""
    property int fillMode: Image.Stretch
    width: 306
    height: 249
    color: "#1d2731"
}
