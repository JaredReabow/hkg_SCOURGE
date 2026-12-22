// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SCOURGE_UI_PAYLOAD_V1
import QtQuick 2.0
import "common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    width: 306
    height: 249
    property bool pressActive: false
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
        source: "file:///app/share/AppHomeScreen/scourge/scourge_icon_n.png"
    }

    QText {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: icon.bottom
        anchors.verticalCenterOffset: 38
        text: "SCOURGE"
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
            }
            root.pressActive = false
        }
    }
}
