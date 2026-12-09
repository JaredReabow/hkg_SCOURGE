// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../../../common"

Item {
    id: root
    width: 300
    height: 56
    property var row: null
    property var control: null
    property string value: ""

    function options() {
        return root.control && root.control.options ? root.control.options : []
    }

    function labelFor(id) {
        var opts = options()
        for (var i = 0; i < opts.length; i++)
            if (opts[i].id === id) return opts[i].label || id
        return id
    }

    function cycle() {
        var opts = options()
        if (!opts.length) return
        var idx = 0
        for (var i = 0; i < opts.length; i++) if (opts[i].id === root.value) idx = i
        var next = opts[(idx + 1) % opts.length].id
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
        text: root.labelFor(root.value) + "  ▾"
        font.pixelSize: 22
        color: "#FFFFFF"
    }

    MouseArea { id: area; anchors.fill: parent; onClicked: root.cycle() }
}
