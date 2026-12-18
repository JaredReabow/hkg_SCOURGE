// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE fixture: a packaged tile that declares its own presentation while the
// manifest entry carries no subtitle/glyph override.
import QtQuick 2.0

Item {
    id: root

    signal activated()

    property int qmlGeneration: 1
    property string title: "Packaged title"
    property string subtitle: "Experimental"
    property string glyph: "X"
    property bool pressActive: false

    Rectangle {
        anchors.fill: parent
        radius: 10
        color: root.pressActive ? "#243642" : "#19252c"
    }

    Text {
        anchors.centerIn: parent
        text: root.glyph
        color: "#7fd7ea"
        font.pixelSize: 40
        font.bold: true
    }

    MouseArea {
        anchors.fill: parent
        onPressed: root.pressActive = true
        onReleased: {
            if (root.pressActive && containsMouse)
                root.activated()
            root.pressActive = false
        }
    }
}
