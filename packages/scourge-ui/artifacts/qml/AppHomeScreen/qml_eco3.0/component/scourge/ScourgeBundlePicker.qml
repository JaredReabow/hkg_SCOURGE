// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// On-screen bundle picker. The car has no usable OSK in the vendor shell, so
// the owner browses the unit's folders instead of typing a path. The selected
// directory is only a proposal: the manager opens and verifies it before any
// plan or consent is shown.
import QtQuick 2.0
import Qt.labs.folderlistmodel 2.1
import "../common"

Item {
    id: root
    anchors.fill: parent
    visible: false
    z: 5000

    property string reason: ""
    property string startPath: "/media"
    property string path: startPath
    property bool allowUnsigned: false

    signal picked()
    signal cancelled()

    ScourgeTheme { id: theme }

    onVisibleChanged: {
        if (visible) {
            path = startPath
            allowUnsigned = false
        }
    }

    function localPath(value) {
        var text = String(value)
        if (text.indexOf("file://") === 0) text = text.substring(7)
        try { text = decodeURIComponent(text) } catch (e) {}
        return text
    }

    function encodePath(value) {
        var parts = String(value).split("/")
        var out = []
        for (var i = 0; i < parts.length; i++) out.push(encodeURIComponent(parts[i]))
        return out.join("/")
    }

    function parentPath(value) {
        var text = String(value)
        while (text.length > 1 && text.charAt(text.length - 1) === "/")
            text = text.substring(0, text.length - 1)
        var slash = text.lastIndexOf("/")
        return slash <= 0 ? "/" : text.substring(0, slash)
    }

    function enter(url) {
        var target = localPath(url)
        if (target.length > 0) root.path = target
    }

    Rectangle {
        anchors.fill: parent
        color: theme.shield
    }
    MouseArea {
        anchors.fill: parent
        onClicked: root.cancelled()
    }

    Rectangle {
        id: card
        width: Math.min(1260, root.width - 48)
        height: Math.min(630, root.height - 48)
        anchors.centerIn: parent
        radius: 12
        color: theme.surface
        border.width: 2
        border.color: theme.border

        MouseArea {
            anchors.fill: parent
            onClicked: {}
            onWheel: wheel.accepted = true
        }

        QText {
            objectName: "bundlePickerTitle"
            x: 32; y: 14; width: parent.width - 64
            text: "Choose a bundle folder"
            color: theme.text
            font.pixelSize: theme.fontHeading
            font.bold: true
            elide: Text.ElideRight
        }
        QText {
            x: 32; y: 62; width: parent.width - 64
            text: root.reason
            color: theme.secondary
            font.pixelSize: theme.fontSmall
            elide: Text.ElideRight
        }

        Rectangle {
            x: 32; y: 96; width: parent.width - 64; height: 46
            radius: 6; color: theme.surfaceAlt
            border.width: 1; border.color: theme.border
            QText {
                objectName: "bundlePickerPath"
                x: 14; anchors.verticalCenter: parent.verticalCenter
                width: parent.width - 28
                text: root.path
                color: theme.text
                font.pixelSize: theme.fontSmall
                font.family: "monospace"
                elide: Text.ElideMiddle
            }
        }

        Row {
            x: 32; y: 150; spacing: 10; height: 46
            ScourgeButton { objectName: "bundleUp"; width: 110; height: 46; compact: true; label: "Up"
                            onClicked: root.path = root.parentPath(root.path) }
            ScourgeButton { width: 120; height: 46; compact: true; label: "Media"
                            onClicked: root.path = "/media" }
            ScourgeButton { width: 110; height: 46; compact: true; label: "Mnt"
                            onClicked: root.path = "/mnt" }
            ScourgeButton { width: 120; height: 46; compact: true; label: "Data"
                            onClicked: root.path = "/rw_data" }
            ScourgeButton { width: 110; height: 46; compact: true; label: "Tmp"
                            onClicked: root.path = "/tmp" }
            ScourgeButton { width: 110; height: 46; compact: true; label: "Root"
                            onClicked: root.path = "/" }
        }

        Rectangle {
            x: 32; y: 204; width: parent.width - 64; height: 186
            radius: 6; color: theme.surfaceAlt
            border.width: 1; border.color: theme.border
            clip: true

            ListView {
                id: list
                anchors.fill: parent
                anchors.margins: 1
                clip: true
                model: folderModel
                delegate: Rectangle {
                    objectName: "bundleRow" + index
                    width: list.width
                    height: 44
                    color: rowMouse.pressed && fileIsDir
                           ? theme.surfacePressed : "transparent"
                    QText {
                        x: 14; anchors.verticalCenter: parent.verticalCenter
                        width: parent.width - 28
                        text: (fileIsDir ? "› " : "   ") + fileName
                        color: fileIsDir ? theme.text : theme.muted
                        font.pixelSize: theme.fontSmall
                        elide: Text.ElideRight
                    }
                    MouseArea {
                        id: rowMouse
                        anchors.fill: parent
                        onClicked: {
                            if (fileIsDir) root.enter(folderModel.get(index, "filePath"))
                        }
                    }
                }
            }
            QText {
                anchors.centerIn: parent
                visible: folderModel.count === 0
                text: "Empty folder — use Up or a root"
                color: theme.muted
                font.pixelSize: theme.fontSmall
            }
        }

        Rectangle {
            id: toggleRow
            objectName: "dialogToggle"
            x: 32; y: 398; width: parent.width - 64; height: 90
            radius: 6; color: theme.surfaceAlt
            border.width: 1
            border.color: root.allowUnsigned ? theme.warning : theme.border

            Rectangle {
                x: 16; anchors.verticalCenter: parent.verticalCenter
                width: theme.checkboxSize - 12; height: theme.checkboxSize - 12
                radius: 4; color: "transparent"
                border.width: 2
                border.color: root.allowUnsigned ? theme.warning : theme.muted
                Rectangle {
                    visible: root.allowUnsigned
                    anchors.centerIn: parent
                    width: 18; height: 18; radius: 2
                    color: theme.warning
                }
            }
            QText {
                objectName: "dialogToggleLabel"
                x: 16 + theme.checkboxSize; y: 6
                width: parent.width - 48 - theme.checkboxSize
                text: "Allow an unsigned bundle"
                color: theme.text
                font.pixelSize: theme.fontSmall
                font.bold: true
                elide: Text.ElideRight
            }
            QText {
                objectName: "dialogToggleDetail"
                x: 16 + theme.checkboxSize; y: 34
                width: parent.width - 48 - theme.checkboxSize
                height: 50
                text: "Unsigned is a hard warning, local testing only. The manager still raises its own H1 for the unsigned trust, and this permission is never sent unless you tick it."
                color: root.allowUnsigned ? theme.warning : theme.muted
                font.pixelSize: theme.fontMicro
                wrapMode: Text.WordWrap
                elide: Text.ElideRight
            }
            MouseArea {
                anchors.fill: parent
                onClicked: root.allowUnsigned = !root.allowUnsigned
            }
        }

        Row {
            anchors.right: parent.right
            anchors.rightMargin: 32
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 14
            spacing: 12
            ScourgeButton {
                objectName: "bundleCancel"
                width: 220; height: theme.primaryButtonHeight
                label: "Cancel"; variant: "secondary"
                onClicked: root.cancelled()
            }
            ScourgeButton {
                objectName: "bundlePickerUse"
                width: 300; height: theme.primaryButtonHeight
                label: "Use this folder"
                variant: "primary"
                onClicked: root.picked()
            }
        }
    }

    FolderListModel {
        id: folderModel
        objectName: "bundleFolderModel"
        folder: "file://" + root.encodePath(root.path)
        showDirs: true
        showFiles: false
        sortField: FolderListModel.Name
        sortReversed: false
    }
}
