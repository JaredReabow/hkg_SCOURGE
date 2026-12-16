// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

// Alpha AltUI return tile: closes AltUI and shows the stock Home screen.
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
        text: "Home"
        font.pixelSize: 39
        lineHeightMode: Text.FixedHeight
        lineHeight: 39
        wrapMode: Text.Wrap
    }

    Item {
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
            Canvas {
                anchors.fill: parent
                onPaint: {
                    var ctx = getContext("2d")
                    ctx.strokeStyle = "#07a8df"
                    ctx.lineWidth = 9
                    ctx.lineCap = "round"
                    ctx.lineJoin = "round"
                    ctx.beginPath()
                    ctx.moveTo(74, 50)
                    ctx.lineTo(26, 50)
                    ctx.moveTo(26, 50)
                    ctx.lineTo(43, 33)
                    ctx.moveTo(26, 50)
                    ctx.lineTo(43, 67)
                    ctx.stroke()
                }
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
