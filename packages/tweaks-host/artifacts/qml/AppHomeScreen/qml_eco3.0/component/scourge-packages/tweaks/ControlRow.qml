// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "../../common"

Item {
    id: root
    height: control && control.kind === "action" ? 104 : 112

    signal valueEdited(var value)
    signal actionRun()

    property var control: null
    property var value: undefined

    function delegateFor(kind) {
        if (kind === "toggle") return "Toggle.qml"
        if (kind === "slider") return "Slider.qml"
        if (kind === "select") return "Select.qml"
        if (kind === "timezone") return "Timezone.qml"
        if (kind === "action") return "Action.qml"
        return ""
    }

    Rectangle {
        anchors.fill: parent
        radius: 14
        color: "#1B1B1B"
        border.color: "#333333"
        border.width: 1
    }

    QText {
        id: title
        x: 20; y: 12
        width: parent.width - 250
        text: root.control ? root.control.title : ""
        font.pixelSize: 26
        textBold: true
        color: "#FFFFFF"
        elide: Text.ElideRight
    }

    QText {
        x: 20; y: 46
        width: parent.width - 250
        text: root.control && root.control.description ? root.control.description : ""
        font.pixelSize: 17
        color: "#B0B0B0"
        wrapMode: Text.WordWrap
        maximumLineCount: 2
        elide: Text.ElideRight
    }

    onValueChanged: if (loader.item && control && control.kind !== "action") loader.item.value = value
    onControlChanged: if (loader.item) { loader.item.control = control; if (control && control.kind !== "action") loader.item.value = value }

    Loader {
        id: loader
        anchors.right: parent.right
        anchors.rightMargin: 20
        anchors.verticalCenter: parent.verticalCenter
        source: root.control ? "controls/" + root.delegateFor(root.control.kind) : ""
        onLoaded: {
            item.row = root
            item.control = root.control
            if (root.control && root.control.kind !== "action")
                item.value = root.value
        }
    }
}
