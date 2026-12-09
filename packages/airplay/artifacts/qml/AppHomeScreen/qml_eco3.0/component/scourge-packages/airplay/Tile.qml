// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// AIRPLAY_PLATFORM_TILE (WIP; car validation pending)
// TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware 260128 (EU).
//
// Package-platform adapter tile. The platform host owns placement, visibility,
// focus and the page Loader; this file only renders the tile and emits
// activated(). There is no HomeScreen patching and no page import here.
import QtQuick 2.0
import "../../common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    // The adapter owns cell geometry; the tile paints inside it. The manifest
    // has no explicit qml_generation member yet, so the effective generation
    // is the adapter default (1); test_scpkg.py enforces the match.
    property int qmlGeneration: 1
    property string qmlBuild: "airplay-0.1.0"
    property string title: "AirPlay"
    property string subtitle: "Experimental"
    property string glyph: "A"

    // Stable adapter contract: the host connects to activated() and opens
    // Page.qml itself. The title is a property so the host can use the
    // package display name, including the unsafe owner-override variant.
    signal activated()
    signal clicked()
    property bool pressActive: false

    Q_ThemeImage {
        anchors.centerIn: parent
        themeSource: mouseArea.pressed && root.pressActive
                     ? defineModel.home_bg_icon_p : defineModel.home_bg_icon_n
    }

    Image {
        anchors.top: parent.top
        anchors.topMargin: 51
        anchors.horizontalCenter: parent.horizontalCenter
        width: 99
        height: 99
        smooth: true
        source: mouseArea.pressed && root.pressActive
                ? "assets/airplay_icon_d.png"
                : "assets/airplay_icon_n.png"
    }

    QText {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 28
        text: root.title
        font.pixelSize: ConstantModel.FONT_SIZE_39
        horizontalAlignment: Text.AlignHCenter
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        onPressed: root.pressActive = true
        onPositionChanged: if (!containsMouse) root.pressActive = false
        onReleased: {
            if (root.pressActive) {
                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                root.clicked()
                root.activated()
            }
            root.pressActive = false
        }
        onCanceled: root.pressActive = false
    }
}
