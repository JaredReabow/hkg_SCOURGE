// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Contract page that opts into the generation handshake. Its manifest
// publishes generation 2 while this file declares 1, so the host must keep
// it closed and report activation pending.
import QtQuick 2.0

Item {
    id: root

    property int qmlGeneration: 1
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
        text: "Contract page gen 1"
        color: "#f2f5f8"
        font.pixelSize: 42
        font.bold: true
    }
}
