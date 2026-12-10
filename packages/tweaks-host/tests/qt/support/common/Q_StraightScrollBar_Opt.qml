// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock straight scrollbar: same API, drawn thumb.
import QtQuick 2.0

Rectangle {
    property real heightSet: 0
    property real listContentY: 0
    property real listContentHeight: 0
    property real listHeight: 0
    property real yPos: 0
    color: "#22303a"

    Rectangle {
        width: parent.width
        radius: 7
        color: "#6c858d"
        y: parent.listContentHeight > 0
           ? Math.max(0, parent.listContentY / parent.listContentHeight
                        * parent.height)
           : 0
        height: parent.listContentHeight > 0
                ? Math.min(parent.height,
                           Math.max(30, parent.listHeight
                                       / parent.listContentHeight
                                       * parent.height))
                : parent.height
    }
}
