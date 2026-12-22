// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// WIP source-only Connect page shell. Integrators supply read-only plain-text models.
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
            id: headerRow
            property int gap: 12
            width: parent.width; height: 52; spacing: gap
            Text { width: 120; text: "Connect"; textFormat: Text.PlainText; color: "#f4c542"; font.pixelSize: 28; anchors.verticalCenter: parent.verticalCenter }
            Text { text: root.statusText; textFormat: Text.PlainText; color: "#d7e0ea"; font.pixelSize: 17; anchors.verticalCenter: parent.verticalCenter; elide: Text.ElideRight; width: Math.max(100, headerRow.width - 120 - 132 - 148 - 3 * headerRow.gap) }
            Rectangle {
                width: 132; height: 48; radius: 6; anchors.verticalCenter: parent.verticalCenter
                color: refreshMouse.pressed ? "#8a6a1c" : (root.refreshing ? "#4a4e54" : "#3b4652")
                Text { anchors.centerIn: parent; text: root.refreshing ? "Refreshing…" : "Refresh"; textFormat: Text.PlainText; color: "white"; font.pixelSize: 16 }
                MouseArea {
                    id: refreshMouse; objectName: "refreshButton"; anchors.fill: parent; enabled: !root.refreshing
                    onClicked: { root.refreshing = true; root.refreshRequested() }
                }
            }
            Rectangle {
                width: 148; height: 48; radius: 6; anchors.verticalCenter: parent.verticalCenter
                color: technicalMouse.pressed ? "#8a6a1c" : (root.technical ? "#66521d" : "#3b4652")
                border.width: 1
                border.color: root.technical ? "#f4c542" : "#68727d"
                Text { anchors.centerIn: parent; text: root.technical ? "Technical: On" : "Technical"; textFormat: Text.PlainText; color: "white"; font.pixelSize: 16 }
                MouseArea { id: technicalMouse; objectName: "technicalButton"; anchors.fill: parent; onClicked: root.technical = !root.technical }
            }
        }
        Text { id: overview; objectName: "overview"; visible: !root.technical; text: "Vehicle overview · information only"; textFormat: Text.PlainText; color: "#aeb7c2"; font.pixelSize: 15 }
        GridView {
            id: tiles
            objectName: "tiles"
            width: parent.width; height: Math.max(0, parent.height - headerRow.height - (root.technical ? 0 : overview.height) - (root.technical ? 1 : 2) * parent.spacing)
            model: root.actions; cellWidth: Math.max(220, Math.floor(width / Math.max(1, Math.floor(width / 260))))
            cellHeight: root.technical ? 190 : 174; interactive: true; clip: true
            delegate: Rectangle {
                property var action: modelData || ({})
                width: tiles.cellWidth - 12; height: tiles.cellHeight - 12; radius: 8
                color: "#30343a"; border.color: action.available ? "#527c62" : "#50545a"
                Column {
                    anchors.fill: parent; anchors.margins: 14; spacing: 7
                    Row { width: parent.width; spacing: 10
                        Text { id: iconText; objectName: "actionIcon"; text: action.icon || "●"; textFormat: Text.PlainText; color: "#f4c542"; font.pixelSize: 24; width: Math.min(implicitWidth, 36); elide: Text.ElideRight }
                        Text { objectName: "actionLabel"; text: action.label || "Vehicle status"; textFormat: Text.PlainText; color: "white"; font.pixelSize: 18; elide: Text.ElideRight; width: Math.max(0, parent.width - iconText.width - parent.spacing) }
                    }
                    Text { objectName: "actionStatus"; text: action.status || (action.available ? "Available" : "Unavailable"); textFormat: Text.PlainText; color: action.available ? "#b8dfc5" : "#c5c9ce"; font.pixelSize: 15; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; width: parent.width }
                    Text { objectName: "actionId"; visible: root.technical; text: "ID: " + (action.id || "unknown") + "   ·   Source: " + (action.source || "unknown"); textFormat: Text.PlainText; color: "#aeb7c2"; font.pixelSize: 12; elide: Text.ElideRight; width: parent.width }
                    Text { objectName: "actionUpdated"; visible: root.technical; text: "Updated: " + (action.updated || "unknown"); textFormat: Text.PlainText; color: "#aeb7c2"; font.pixelSize: 12; elide: Text.ElideRight; width: parent.width }
                }
            }
        }
    }
}
