// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0

Item {
    id: root
    width: parent !== null ? parent.width : 1920
    height: parent !== null ? parent.height : 630
    visible: false
    clip: true
    property bool opened: false
    property bool closing: false
    property int qmlGeneration: 1
    signal closeRequested()

    function open() {
        if (opened) return
        opened = true; visible = true
        if (loader.item && !loader.item.requested && typeof loader.item.open === "function")
            loader.item.open()
    }
    function close() {
        if (closing || (!opened && !visible)) return
        closing = true
        if (loader.item && loader.item.requested) loader.item.close()
        opened = false; visible = false
        closing = false
    }
    function requestClose() {
        if (closing || (!opened && !visible)) return
        closeRequested()
        close()
    }
    function closed() { return !opened }

    Rectangle { anchors.fill: parent; color: "#111216" }
    Loader {
        id: loader
        anchors.fill: parent
        active: root.opened
        source: "/app/share/scourge/packages/weather/WeatherPage.qml"
        onLoaded: {
            if (!item) return
            if (item.closed !== undefined) item.closed.connect(root.requestClose)
            if (root.opened && !item.requested && typeof item.open === "function") item.open()
        }
    }
    Text {
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        anchors.rightMargin: 32
        anchors.bottomMargin: 10
        text: "By github.com/JaredReabow"
        color: "#8F949E"
        font.pixelSize: 15
    }
}
