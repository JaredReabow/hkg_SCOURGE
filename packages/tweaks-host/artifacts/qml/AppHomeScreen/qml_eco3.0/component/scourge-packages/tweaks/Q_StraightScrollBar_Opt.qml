// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Package-local vertical scrollbar. The car's AppHomeScreen tree does not
// ship Q_StraightScrollBar_Opt, so the Tweaks page carries this first-party
// fallback with the same list-bound API. Colors come from HomeThemeHelper.
import QtQuick 2.0

Item {
    id: root
    property real heightSet: 0
    property real listContentY: 0
    property real listContentHeight: 0
    property real listHeight: 0
    property real yPos: 0

    readonly property real thumbHeight: listContentHeight > 0
                                        ? Math.max(30, listHeight
                                                   / listContentHeight * height)
                                        : height
    readonly property real maxScroll: Math.max(0,
                                               listContentHeight - listHeight)
    readonly property real thumbY: maxScroll > 0
                                   ? Math.min(height - thumbHeight,
                                              listContentY / maxScroll
                                              * (height - thumbHeight))
                                   : 0

    Rectangle {
        anchors.fill: parent
        color: HomeThemeHelper.disableTextColor
        opacity: 0.3
    }

    Rectangle {
        width: parent.width
        y: root.thumbY
        height: Math.min(root.height, root.thumbHeight)
        color: HomeThemeHelper.normalContentTextColor
    }
}
