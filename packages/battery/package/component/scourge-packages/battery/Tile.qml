// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Adapter-path Battery tile. The platform adapter owns x/y/width/height/z and
// visibility; this tile owns only its visual content and activation signal.
import QtQuick 2.0
import "../../common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    // Adapter handshake: must match the published qml_generation.
    property int qmlGeneration: 1
    // Fallbacks for the legacy bootstrap. The adapter sets the real geometry.
    width: 306
    height: 249
    // Stock interaction rules (styleguide §4): beep on release, and a
    // slide-off press cancels the click.
    property bool pressActive: false
    // Adapter contract. `clicked` remains for the migration bootstrap; a host
    // must connect one of the two, never both.
    signal activated()
    signal clicked()

    Q_ThemeImage {
        id: bg
        anchors.centerIn: parent
        themeSource: mouseArea.pressed && root.pressActive
                     ? defineModel.home_bg_icon_p : defineModel.home_bg_icon_n
    }

    Image {
        id: icon
        anchors.top: parent.top
        anchors.topMargin: 51
        anchors.horizontalCenter: parent.horizontalCenter
        width: 99
        height: 99
        smooth: true
        source: Qt.resolvedUrl("assets/battery_icon_n.png")
    }

    QText {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: icon.bottom
        anchors.verticalCenterOffset: 38
        text: "Battery"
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
                root.activated()
                root.clicked()
            }
            root.pressActive = false
        }
    }
}
