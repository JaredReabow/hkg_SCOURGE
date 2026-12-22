// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE: test-only home composition.
// This is not the production Advanced QML and it patches nothing. It proves
// the two anchors a production integration needs:
//   1. AdapterContent in the y=90 .. 720 content band;
//   2. AdapterPageHost at y=90, height 630, z=2000.
// `surface` only changes the test label; the same adapter contract runs for
// the Advanced-home and All Apps test surfaces. The solid top strip stands in
// for the OEM status bar; the image gate asserts that nothing the adapter draws
// enters those top 90 rows.
import QtQuick 2.0

Item {
    id: root

    property var homeModel: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
    property string registrySource: "file:///rw_data/scourge/ui/registry.json"
    property string qmlRoot: "file:///app/share/AppHomeScreen/qml_eco3.0/"
    property string surface: "advanced"
    property bool allMenusHostAvailable: false
    property alias content: content
    property alias pageHost: pageHost
    width: 1280
    height: 720

    Rectangle {
        id: statusBarStandIn
        objectName: "statusBarStandIn"
        width: parent.width
        height: 90
        color: "#10262e"
        z: 500
    }

    Rectangle {
        id: homeBackdrop
        y: 90
        width: parent.width
        height: 630
        color: "#0b1115"

        Text {
            x: 12
            y: parent.height - 28
            text: root.surface === "allapps"
                  ? "ALL APPS — adapter test surface"
                  : "ADVANCED HOME — adapter test surface"
            color: "#38505a"
            font.pixelSize: 18
        }
    }

    AdapterContent {
        id: content
        objectName: "adapterContent"
        x: 0
        y: 90
        width: root.width
        height: 630
        registrySource: root.registrySource
        qmlRoot: root.qmlRoot
        allMenusHostAvailable: root.allMenusHostAvailable
        onTileActivated: function(entry) { pageHost.open(entry) }
    }

    AdapterPageHost {
        id: pageHost
        objectName: "adapterPageHost"
        x: 0
        homeModel: root.homeModel
    }

    Connections {
        target: content.registry
        onReloaded: pageHost.close()
    }
}
