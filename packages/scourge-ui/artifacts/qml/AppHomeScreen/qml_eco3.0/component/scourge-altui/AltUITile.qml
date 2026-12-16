// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

// Alpha AltUI launcher tile. Temporary tile on the stock home; tapping opens
// the platform-managed alternate grid.
Item {
    id: root
    signal clicked()

    Item { id: labelAnchor; x: parent.width / 2; y: 150; width: 1; height: 1 }

    QText {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: labelAnchor.bottom
        anchors.verticalCenterOffset: 38
        width: parent.width - 10
        horizontalAlignment: Text.AlignHCenter
        text: "AltUI"
        font.pixelSize: 39
        lineHeightMode: Text.FixedHeight
        lineHeight: 39
        wrapMode: Text.Wrap
    }

    Item {
        id: icon
        anchors.horizontalCenter: parent.horizontalCenter
        y: 51
        width: 99
        height: 99
        Rectangle {
            anchors.fill: parent
            radius: 20
            color: AppHomeModel.dayLightSuffix === "#GUI_DAY" ? "#eef3f6" : "#1b2027"
            border.width: 1
            border.color: AppHomeModel.dayLightSuffix === "#GUI_DAY" ? "#c5d5de" : "#303a44"
            Text {
                anchors.centerIn: parent
                text: "A"
                font.pixelSize: 52
                font.bold: true
                font.family: "HKMC_FONT_B"
                color: "#07a8df"
            }
        }
    }

    QEnlargedMouseArea {
        anchors.fill: parent
        onReleased: {
            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
            root.clicked()
        }
    }
}
