// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Test composition mirroring the production Advanced-home insertion:
// registry + layout at the root, one AdapterLane beside each OEM page at the
// y=90 content band origin, and the page host above the home.
import QtQuick 6.0
import "component/scourge-adapter"
import "stubs"

Item {
    id: root

    width: 1920
    height: 720

    property string registrySource: ""
    property string layoutSource: ""
    property string qmlRoot: ""
    property bool allAppsHostAvailable: false
    property int currentPage: 1
    property int originX: width >= 1800 ? 42 : 28
    property int originY: 0
    property alias registry: adapterRegistry
    property alias layout: adapterLayout
    property alias lane1: lane1
    property alias lane2: lane2
    property alias lane3: lane3
    property alias pageHost: pageHost

    AdapterRegistry {
        id: adapterRegistry
        source: root.registrySource
        qmlRoot: root.qmlRoot
        pollInterval: 100
    }

    AdapterLayout {
        id: adapterLayout
        source: root.layoutSource
        pollInterval: 100
    }

    Rectangle {
        y: 90
        width: parent.width
        height: 630
        color: "#0b1115"
    }

    AdapterLane {
        id: lane1
        x: 0
        y: 90
        width: root.width
        height: 630
        visible: root.currentPage === 1
        pageNumber: 1
        columns: root.width >= 1800 ? 6 : 4
        cellWidth: 306
        cellHeight: 249
        originX: root.originX
        originY: root.originY
        bandHeight: 630
        allAppsHostAvailable: root.allAppsHostAvailable
        registry: adapterRegistry
        layout: adapterLayout
        onTileActivated: pageHost.open(entry)
    }

    AdapterLane {
        id: lane2
        x: 0
        y: 90
        width: root.width
        height: 630
        visible: root.currentPage === 2
        pageNumber: 2
        columns: root.width >= 1800 ? 6 : 4
        cellWidth: 306
        cellHeight: 249
        originX: root.originX
        originY: root.originY
        bandHeight: 630
        allAppsHostAvailable: root.allAppsHostAvailable
        registry: adapterRegistry
        layout: adapterLayout
        onTileActivated: pageHost.open(entry)
    }

    AdapterLane {
        id: lane3
        x: 0
        y: 90
        width: root.width
        height: 630
        visible: root.currentPage === 3
        pageNumber: 3
        columns: root.width >= 1800 ? 6 : 4
        cellWidth: 306
        cellHeight: 249
        originX: root.originX
        originY: root.originY
        bandHeight: 630
        allAppsHostAvailable: root.allAppsHostAvailable
        registry: adapterRegistry
        layout: adapterLayout
        onTileActivated: pageHost.open(entry)
    }

    AdapterPageHost {
        id: pageHost
        x: 0
        homeModel: AppHomeModel
    }

    // Production wiring: a reload or a fail-closed registry/layout state
    // closes the page instead of leaving it above an empty home surface.
    Connections {
        target: adapterRegistry
        onReloaded: pageHost.close()
        onReadyChanged: if (!adapterRegistry.ready) pageHost.close()
        onErrorChanged: if (adapterRegistry.error.length > 0) pageHost.close()
    }

    Connections {
        target: adapterLayout
        onReloaded: pageHost.close()
        onReadyChanged: if (!adapterLayout.ready) pageHost.close()
        onErrorChanged: if (adapterLayout.error.length > 0) pageHost.close()
    }
}
