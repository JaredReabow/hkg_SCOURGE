// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// WIP passive adapter page for the Connect package skeleton.
// AdapterPageHost owns y=90/h=630, visibility, focus and the input shield.
import QtQuick 2.0

Item {
    id: root
    property int qmlGeneration: 1
    property var entry: null
    property var pageHost: null
    property string statusText: "Vehicle status unavailable"
    property var actions: []
    property alias refreshing: connectPage.refreshing
    signal closeRequested()
    signal refreshRequested()

    ConnectPage {
        id: connectPage
        anchors.fill: parent
        statusText: root.statusText
        actions: root.actions
        onRefreshRequested: root.refreshRequested()
    }
}
