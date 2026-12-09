// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock QText component. This is not OEM code: a
// plain Text carrying the two extra properties the installed package QML
// binds (textBold; lineCount is native to Text).
import QtQuick 6.0

Text {
    property bool textBold: false
    font.bold: textBold
    color: "#e6edf5"
}
