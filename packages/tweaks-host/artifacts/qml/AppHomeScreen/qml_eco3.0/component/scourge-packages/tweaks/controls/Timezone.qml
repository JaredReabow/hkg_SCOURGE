// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../../../common"

Item {
    id: root
    width: 340
    height: 56
    property var row: null
    property var control: null
    property string value: ""

    function options() {
        if (!root.control) return []
        if (root.control.options) return root.control.options
        if (root.control.zones) return root.control.zones
        return []
    }

    function cycle() {
        var opts = options()
        if (!opts.length) return
        var idx = 0
        for (var i = 0; i < opts.length; i++) {
            var id = typeof opts[i] === "string" ? opts[i] : opts[i].id
            if (id === root.value) idx = i
        }
        var next = typeof opts[(idx + 1) % opts.length] === "string"
                   ? opts[(idx + 1) % opts.length]
                   : opts[(idx + 1) % opts.length].id
        if (root.row) root.row.valueEdited(next)
    }

    Rectangle {
        anchors.fill: parent
        radius: 8
        color: area.pressed ? "#444444" : "#2A2A2A"
        border.color: "#555555"
    }

    QText {
        anchors.centerIn: parent
        width: parent.width - 20
        text: root.value + "  ▾"
        font.pixelSize: 20
        color: "#FFFFFF"
        elide: Text.ElideMiddle
    }

    MouseArea { id: area; anchors.fill: parent; onClicked: root.cycle() }
}
