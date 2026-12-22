// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Minimal docs/25 page fixture: only requested/open()/close() and its own
// visibility. It has no adapter-private entry/pageHost and no qmlGeneration,
// so the host must drive it through the contract hooks alone.
import QtQuick 2.0

Item {
    id: root

    property bool requested: false
    property int openCount: 0
    property int closeCount: 0

    visible: requested

    function open() {
        openCount += 1
        requested = true
    }

    function close() {
        closeCount += 1
        requested = false
    }

    Rectangle {
        anchors.fill: parent
        color: "#0e151a"
    }

    Text {
        objectName: "pageContractTitle"
        x: 33
        y: 28
        text: "Contract page"
        color: "#f2f5f8"
        font.pixelSize: 42
        font.bold: true
    }

    Text {
        objectName: "pageContractCounts"
        x: 33
        y: 100
        text: "opens " + root.openCount + " closes " + root.closeCount
        color: "#7fd7ea"
        font.pixelSize: 26
    }
}
