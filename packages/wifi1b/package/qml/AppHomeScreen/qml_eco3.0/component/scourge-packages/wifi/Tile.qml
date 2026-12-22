// WIFI_PACKAGE_260128
// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../../../component/common"
import HMIEVENTS 1.0
import AppHome_Enum 1.0

Item {
    id: root
    signal clicked()
    signal activated()
    property int qmlGeneration: 1
    property string qmlBuild: "wifi-0.9.0"
    property string title: "WiFi"
    property string subtitle: "WiFi"
    property string glyph: "W"

    Q_ThemeImage {
        id: bg
        anchors.centerIn: parent
        themeSource: mouseArea.pressed ? defineModel.home_bg_icon_p : defineModel.home_bg_icon_n
    }

    Image {
        id: icon
        anchors.top: parent.top
        anchors.topMargin: 51
        anchors.horizontalCenter: parent.horizontalCenter
        width: 99
        height: 99
        smooth: true
        source: "file:///app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/assets/wifi_icon_n.png"
    }

    // Let QText use HomeThemeHelper.normalTextColor.  A hardcoded white
    // label is invisible on the light home-screen theme.
    QText {
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.verticalCenter: icon.bottom
        anchors.verticalCenterOffset: 38
        text: "WiFi"
        font.pixelSize: 39
        horizontalAlignment: Text.AlignHCenter
    }

    MouseArea {
        id: mouseArea
        anchors.fill: parent
        onClicked: { root.clicked(); root.activated() }
    }
}
