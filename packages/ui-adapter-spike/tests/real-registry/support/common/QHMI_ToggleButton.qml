// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock toggle button. Not OEM code: the installed
// Reboot page binds the label and emits btnRelease on press.
import QtQuick 6.0

Rectangle {
    property string label: ""
    property int labelSize: 30
    property color labelColor: "#e6edf5"
    signal btnRelease()

    radius: 6
    color: "#243642"
    border.color: "#1e5b6c"

    Text {
        anchors.centerIn: parent
        text: parent.label
        color: parent.labelColor
        font.pixelSize: parent.labelSize
    }

    MouseArea {
        anchors.fill: parent
        onClicked: parent.btnRelease()
    }
}
