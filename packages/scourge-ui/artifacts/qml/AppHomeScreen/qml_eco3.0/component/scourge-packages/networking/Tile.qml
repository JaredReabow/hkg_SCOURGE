// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Adapter tile for the Networking host. The host owns placement, focus and
// the page Loader; this file only renders and emits activated().
import QtQuick 2.0
import "../../common"
import HMIEVENTS 1.0

Item {
    id: root
    property int qmlGeneration: 1
    width: 306
    height: 249
    signal activated()
    property bool pressActive: false

    Q_ThemeImage {
        id: bg
        anchors.centerIn: parent
        themeSource: mouseArea.pressed && root.pressActive
                     ? defineModel.home_bg_icon_p : defineModel.home_bg_icon_n
    }

    Image {
        id: icon
        objectName: "networkingTileIcon"
        anchors.top: parent.top
        anchors.topMargin: 51
        anchors.horizontalCenter: parent.horizontalCenter
        width: 99
        height: 99
        smooth: true
        source: Qt.resolvedUrl("assets/networking_icon_n.png")
    }

    QText {
        id: label
        objectName: "networkingTileLabel"
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: icon.bottom
        anchors.verticalCenterOffset: 38
        width: parent.width - 24
        text: "Networking"
        font.pixelSize: 39
        horizontalAlignment: Text.AlignHCenter
        elide: Text.ElideRight
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        onPressed: root.pressActive = true
        onPositionChanged: if (!containsMouse) root.pressActive = false
        onReleased: {
            if (root.pressActive) {
                if (typeof QML_Handler !== "undefined"
                        && typeof HMIEVENTS !== "undefined") {
                    QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                }
                root.activated()
            }
            root.pressActive = false
        }
        onCanceled: root.pressActive = false
    }
}
