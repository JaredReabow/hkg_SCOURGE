// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Adapter tile contract: host calls activate(); no shared HomeScreen patch.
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
    readonly property bool dayMode: typeof AppHomeModel === "undefined"
                                    || AppHomeModel.dayLightSuffix === "#GUI_DAY"

    Accessible.role: Accessible.Button
    Accessible.name: TweaksText.tr("Tweaks")

    Q_ThemeImage {
        id: bg
        anchors.centerIn: parent
        themeSource: mouseArea.pressed && root.pressActive
                     ? defineModel.home_bg_icon_p : defineModel.home_bg_icon_n
    }

    Image {
        id: icon
        objectName: "tweaksTileIcon"
        anchors.top: parent.top
        anchors.topMargin: 51
        anchors.horizontalCenter: parent.horizontalCenter
        width: 99
        height: 99
        smooth: true
        source: root.dayMode ? "assets/tweaks_icon_d.png"
                             : "assets/tweaks_icon_n.png"
    }

    QText {
        id: label
        objectName: "tweaksTileLabel"
        anchors.top: icon.bottom
        anchors.topMargin: 18
        anchors.horizontalCenter: parent.horizontalCenter
        width: parent.width - 24
        text: TweaksText.tr("Tweaks")
        font.pixelSize: ConstantModel.FONT_SIZE_39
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
                QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
                root.activated()
            }
            root.pressActive = false
        }
    }
}
