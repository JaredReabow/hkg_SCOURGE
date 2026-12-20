// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Source-only public Connect page shell. Integrators supply read-only models.
import QtQuick 2.0

Item {
    id: root
    property string statusText: "Vehicle status unavailable"
    property var actions: []
    property bool technical: false
    property bool refreshing: false
    signal refreshRequested()

    Rectangle { anchors.fill: parent; color: "#202124" }
    Column {
        anchors.fill: parent; anchors.margins: 20; spacing: 12
        Row {
            id: header
            property int gap: 12
            width: parent.width; height: 52; spacing: gap
            Text { width: 120; text: "Connect"; color: "#f4c542"; font.pixelSize: 28; anchors.verticalCenter: parent.verticalCenter }
            Text { text: root.statusText; color: "#d7e0ea"; font.pixelSize: 17; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight; width: Math.max(100, header.width - 120 - 132 - 148 - 3 * header.gap) }
            Rectangle {
                width: 132; height: 48; radius: 6; anchors.verticalCenter: parent.verticalCenter
                color: refreshMouse.pressed ? "#8a6a1c" : (root.refreshing ? "#4a4e54" : "#3b4652")
                Text { anchors.centerIn: parent; text: root.refreshing ? "Refreshing…" : "Refresh"; color: "white"; font.pixelSize: 16 }
                MouseArea {
                    id: refreshMouse; anchors.fill: parent; enabled: !root.refreshing
                    onClicked: { root.refreshing = true; root.refreshRequested() }
                }
            }
            Rectangle {
                width: 148; height: 48; radius: 6; anchors.verticalCenter: parent.verticalCenter
                color: technicalMouse.pressed ? "#8a6a1c" : (root.technical ? "#66521d" : "#3b4652")
                border.color: root.technical ? "#f4c542" : "#68727d"
                Text { anchors.centerIn: parent; text: root.technical ? "Technical: On" : "Technical"; color: "white"; font.pixelSize: 16 }
                MouseArea { id: technicalMouse; anchors.fill: parent; onClicked: root.technical = !root.technical }
            }
        }
        Text { id: overview; visible: !root.technical; text: "Vehicle overview · information only"; color: "#aeb7c2"; font.pixelSize: 15 }
        GridView {
            id: tiles
            width: parent.width; height: Math.max(0, parent.height - header.height - (root.technical ? 0 : overview.height) - 2 * parent.spacing)
            model: root.actions; cellWidth: Math.max(220, Math.floor(width / Math.max(1, Math.floor(width / 260))))
            cellHeight: root.technical ? 142 : 174; interactive: true; clip: true
            delegate: Rectangle {
                width: tiles.cellWidth - 12; height: tiles.cellHeight - 12; radius: 8
                color: "#30343a"; border.color: modelData.available ? "#527c62" : "#50545a"
                Column {
                    anchors.fill: parent; anchors.margins: 14; spacing: 7
                    Row { spacing: 10
                        Text { text: modelData.icon || "●"; color: "#f4c542"; font.pixelSize: 24 }
                        Text { text: modelData.label || "Vehicle status"; color: "white"; font.pixelSize: 18; elide: Text.ElideRight; width: tiles.cellWidth - 85 }
                    }
                    Text { text: modelData.status || (modelData.available ? "Available" : "Unavailable"); color: modelData.available ? "#b8dfc5" : "#c5c9ce"; font.pixelSize: 15; wrapMode: Text.Wrap; maximumLineCount: 2 }
                    Text { visible: root.technical; text: "ID: " + (modelData.id || "unknown") + "   ·   Source: " + (modelData.source || "unknown"); color: "#aeb7c2"; font.pixelSize: 12; elide: Text.ElideRight; width: parent.width }
                    Text { visible: root.technical; text: "Updated: " + (modelData.updated || "unknown"); color: "#aeb7c2"; font.pixelSize: 12 }
                }
            }
        }
    }
}
