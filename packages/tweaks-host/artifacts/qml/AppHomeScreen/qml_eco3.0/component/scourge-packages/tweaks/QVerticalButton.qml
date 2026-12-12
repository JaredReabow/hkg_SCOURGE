// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Package-local 3-slice popup panel. The car's AppHomeScreen tree does not
// ship QVerticalButton, so the Tweaks page carries this first-party fallback:
// top/middle/bottom Q_ThemeImage slices with the stock label API. Theme and
// sizes come from HomeThemeHelper/ConstantModel callers; no palette here.
import QtQuick 2.0
import "../../common"

Item {
    id: root
    property var topImages: []
    property var middleImages: []
    property var botImages: []
    property string label: ""
    property int labelSize: 39
    property color labelColor: HomeThemeHelper.normalTextColor
    property int labelYOffset: 0

    readonly property int sliceHeight: Math.min(30, height / 3)

    Q_ThemeImage {
        id: topSlice
        width: parent.width
        height: root.sliceHeight
        themeSource: root.topImages.length > 0 ? root.topImages[0] : ""
        fillMode: Image.Stretch
    }

    Q_ThemeImage {
        anchors.top: topSlice.bottom
        anchors.bottom: bottomSlice.top
        width: parent.width
        themeSource: root.middleImages.length > 0
                     ? root.middleImages[0] : ""
        fillMode: Image.Stretch
    }

    Q_ThemeImage {
        id: bottomSlice
        anchors.bottom: parent.bottom
        width: parent.width
        height: root.sliceHeight
        themeSource: root.botImages.length > 0 ? root.botImages[0] : ""
        fillMode: Image.Stretch
    }

    QText {
        anchors.centerIn: parent
        anchors.verticalCenterOffset: root.labelYOffset
        text: root.label
        visible: root.label !== ""
        font.pixelSize: root.labelSize
        color: root.labelColor
    }
}
