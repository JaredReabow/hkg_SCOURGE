// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import HMIEVENTS 1.0
import "../../common"

Item {
    id: root
    property int qmlGeneration: 1
    property bool pressActive: false
    signal activated()

    Q_ThemeImage {
        anchors.fill: parent
        themeSource: mouseArea.pressed && root.pressActive
                     ? defineModel.home_bg_icon_p : defineModel.home_bg_icon_n
    }
    Text {
        anchors.centerIn: parent
        text: "☀"
        color: "#E6BB55"
        font.pixelSize: 78
    }
    QText {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.top: parent.verticalCenter
        anchors.topMargin: 42
        text: "Weather"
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
            }
            root.pressActive = false
        }
        onCanceled: root.pressActive = false
    }
}
