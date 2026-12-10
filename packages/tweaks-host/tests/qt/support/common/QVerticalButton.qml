// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock QVerticalButton 3-slice panel. The Tweaks
// picker and confirm card use it as the popup background only.
import QtQuick 2.0

Item {
    id: root
    property var topImages: []
    property var middleImages: []
    property var botImages: []
    property string label: ""
    property int labelSize: 39
    property color labelColor: "#62797f"
    property int labelYOffset: 0
    property real btnWidth: width
    property real btnHeight: height
    property real sourceX: 0
    property real sourceY: 0

    Rectangle {
        anchors.fill: parent
        color: "#1b2a33"
        border.color: "#3d5560"
    }

    QText {
        anchors.centerIn: parent
        text: root.label
        font.pixelSize: root.labelSize
        color: root.labelColor
    }
}
