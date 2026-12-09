// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// WIP: Networking tile for the package-platform adapter. The host owns
// placement, focus and the page Loader; this file only renders and emits
// activated().
import QtQuick 2.0
import "../../common"

Item {
    id: root
    property int qmlGeneration: 1
    width: 306
    height: 249

    signal activated()
    property string label: "Networking"
    property bool pressActive: false

    Q_ThemeImage {
        anchors.centerIn: parent
        themeSource: mouseArea.pressed && root.pressActive
                     ? defineModel.home_bg_icon_p : defineModel.home_bg_icon_n
    }

    QText {
        anchors.top: parent.top
        anchors.topMargin: 64
        anchors.horizontalCenter: parent.horizontalCenter
        text: "\u21c4"
        font.pixelSize: 72
        color: "#d5e2ea"
    }

    QText {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: parent.verticalCenter
        anchors.verticalCenterOffset: 30
        text: root.label
        font.pixelSize: 39
        horizontalAlignment: Text.AlignHCenter
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        onPressed: root.pressActive = true
        onPositionChanged: if (!containsMouse) root.pressActive = false
        onReleased: {
            if (root.pressActive)
                root.activated()
            root.pressActive = false
        }
        onCanceled: root.pressActive = false
    }
}
