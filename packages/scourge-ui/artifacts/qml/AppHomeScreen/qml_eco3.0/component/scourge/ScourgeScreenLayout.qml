// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Layout: three fixed OEM pages, registry table slot/state/reason, free cells
// only, OEM tiles fixed, explicit All Apps fallback. No drag, no overflow page.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "layoutScreen"
    property var layout: ({})
    property bool wide: true
    property bool locked: false
    property bool preview: true
    signal rebuildClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property var pages: root.layout.pages || []
    property var registry: root.layout.registry || []
    property var fallback: root.layout.fallback || []

    Rectangle {
        width: parent.width
        height: 72
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        QText {
            x: 24
            y: 4
            text: "Layout — three fixed pages"
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
        QText {
            x: 24
            y: 44
            text: "OEM tiles fixed · placement managed by the registry · revision " + (root.layout.revision || "?")
            color: theme.secondary
            font.pixelSize: theme.fontMicro
        }
        ScourgeButton {
            objectName: "layoutRebuild"
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            width: 290
            height: theme.touchHeight
            compact: true
            label: root.preview ? "Rebuild preview…" : "Rebuild layout…"
            variant: "primary"
            enabled: !root.locked
            onClicked: root.rebuildClicked()
        }
    }

    Item {
        id: content
        y: 78
        width: parent.width
        height: theme.bodyHeight - 78

        // Wide: page previews on the left, registry table on the right.
        Item {
            visible: root.wide
            x: 24
            width: parent.width * 0.52 - 36
            height: parent.height

            Column {
                id: pageColumn
                objectName: "layoutPages"
                width: parent.width
                spacing: 8
                Repeater {
                    model: root.pages
                    delegate: Rectangle {
                        property var pageInfo: modelData
                        width: pageColumn.width
                        height: 132
                        color: theme.surface
                        border.width: 1
                        border.color: modelData.page === 1 ? theme.accent : theme.border
                        radius: 8
                        QText {
                            x: 12
                            y: 6
                            text: "Page " + modelData.page + "  ·  "
                                  + (modelData.freeKnown === false ? "manager placement"
                                     : modelData.free.length + " free")
                            color: theme.text
                            font.pixelSize: theme.fontMicro
                            font.bold: true
                        }
                        QText {
                            anchors.right: parent.right
                            anchors.rightMargin: 12
                            y: 6
                            text: "OEM fixed"
                            color: theme.muted
                            font.pixelSize: theme.fontMicro
                        }
                        Item {
                            x: 12
                            y: 32
                            width: parent.width - 24
                            height: 100
                            property int cellW: (width - 5 * 6) / 6
                            property int cellH: (height - 3 * 4) / 4
                            Repeater {
                                model: 24
                                delegate: Rectangle {
                                    x: (index % 6) * (parent.cellW + 6)
                                    y: Math.floor(index / 6) * (parent.cellH + 4)
                                    width: parent.cellW
                                    height: parent.cellH
                                    radius: 4
                                    color: pageInfo.freeKnown === false ? theme.surfaceAlt
                                           : pageInfo.free.indexOf(index) >= 0 ? "transparent" : theme.accentSoft
                                    border.width: 1
                                    border.color: pageInfo.freeKnown === false ? theme.border
                                                  : pageInfo.free.indexOf(index) >= 0 ? theme.border : theme.accent
                                    QText {
                                        anchors.centerIn: parent
                                        visible: pageInfo.freeKnown !== false && pageInfo.free.indexOf(index) >= 0
                                        text: index + 1
                                        color: theme.muted
                                        font.pixelSize: 15
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        Item {
            visible: root.wide
            x: parent.width * 0.52 + 12
            width: parent.width * 0.48 - 36
            height: parent.height

            QText {
                text: "Registry generation"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            QText {
                y: 34
                text: "sorted (order, package_id, tile_id) · atomic generation"
                color: theme.muted
                font.pixelSize: theme.fontMicro
            }
            Rectangle {
                objectName: "layoutRegistry"
                y: 62
                width: parent.width
                height: 300
                color: theme.surface
                border.width: 1
                border.color: theme.border
                Column {
                    width: parent.width
                    Item {
                        width: parent.width
                        height: 34
                        QText { x: 10; y: 6; text: "Slot"; color: theme.muted; font.pixelSize: theme.fontMicro }
                        QText { x: parent.width * 0.20; y: 6; text: "Package"; color: theme.muted; font.pixelSize: theme.fontMicro }
                        QText { x: parent.width * 0.55; y: 6; text: "State"; color: theme.muted; font.pixelSize: theme.fontMicro }
                        QText { x: parent.width * 0.74; y: 6; text: "Reason"; color: theme.muted; font.pixelSize: theme.fontMicro }
                    }
                    Repeater {
                        model: root.registry
                        delegate: Item {
                            width: parent.width
                            height: 36
                            QText {
                                x: 10
                                width: parent.width * 0.18
                                anchors.verticalCenter: parent.verticalCenter
                                text: "P" + modelData.page + "." + (modelData.cell + 1)
                                color: theme.text
                                font.pixelSize: theme.fontMicro
                            }
                            QText {
                                x: parent.width * 0.20
                                width: parent.width * 0.34
                                anchors.verticalCenter: parent.verticalCenter
                                text: modelData.packageName
                                color: theme.text
                                font.pixelSize: theme.fontMicro
                                elide: Text.ElideRight
                            }
                            QText {
                                x: parent.width * 0.55
                                width: parent.width * 0.18
                                anchors.verticalCenter: parent.verticalCenter
                                text: modelData.state
                                color: modelData.state === "placed" ? theme.success : theme.warning
                                font.pixelSize: theme.fontMicro
                            }
                            QText {
                                x: parent.width * 0.74
                                width: parent.width * 0.26
                                anchors.verticalCenter: parent.verticalCenter
                                text: modelData.reason
                                color: theme.muted
                                font.pixelSize: theme.fontMicro
                                elide: Text.ElideRight
                            }
                        }
                    }
                }
            }
            QText {
                y: 374
                width: parent.width
                text: "Free cells only. OEM tiles are never moved. No drag, no free/dock/full modes."
                color: theme.secondary
                font.pixelSize: theme.fontMicro
                wrapMode: Text.WordWrap
            }
        }

        // 1280: preview row above the registry table.
        Item {
            visible: !root.wide
            x: 24
            width: parent.width - 48
            height: parent.height

            Row {
                id: narrowPages
                objectName: "layoutPages"
                width: parent.width
                height: 118
                spacing: 8
                Repeater {
                    model: root.pages
                    delegate: Rectangle {
                        property var pageInfo: modelData
                        width: (narrowPages.width - 16) / 3
                        height: 118
                        color: theme.surface
                        border.width: 1
                        border.color: theme.border
                        radius: 8
                        QText {
                            x: 10
                            y: 6
                            text: "Page " + modelData.page + " · "
                                  + (modelData.freeKnown === false ? "manager"
                                     : modelData.free.length + " free")
                            color: theme.text
                            font.pixelSize: theme.fontMicro
                            font.bold: true
                        }
                        Item {
                            x: 10
                            y: 30
                            width: parent.width - 20
                            height: 78
                            property int cellW: (width - 5 * 3) / 6
                            property int cellH: (height - 3 * 2) / 4
                            Repeater {
                                model: 24
                                delegate: Rectangle {
                                    x: (index % 6) * (parent.cellW + 3)
                                    y: Math.floor(index / 6) * (parent.cellH + 2)
                                    width: parent.cellW
                                    height: parent.cellH
                                    radius: 2
                                    color: pageInfo.freeKnown === false ? theme.surfaceAlt
                                           : pageInfo.free.indexOf(index) >= 0 ? "transparent" : theme.accentSoft
                                    border.width: 1
                                    border.color: pageInfo.freeKnown === false ? theme.border
                                                  : pageInfo.free.indexOf(index) >= 0 ? theme.border : theme.accent
                                }
                            }
                        }
                    }
                }
            }

            QText {
                y: 132
                text: "Registry generation"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Rectangle {
                objectName: "layoutRegistry"
                y: 166
                width: parent.width
                height: 240
                color: theme.surface
                border.width: 1
                border.color: theme.border
                Column {
                    width: parent.width
                    Item {
                        width: parent.width
                        height: 30
                        QText { x: 10; y: 4; text: "Slot"; color: theme.muted; font.pixelSize: theme.fontMicro }
                        QText { x: parent.width * 0.20; y: 4; text: "Package"; color: theme.muted; font.pixelSize: theme.fontMicro }
                        QText { x: parent.width * 0.52; y: 4; text: "State"; color: theme.muted; font.pixelSize: theme.fontMicro }
                        QText { x: parent.width * 0.72; y: 4; text: "Reason"; color: theme.muted; font.pixelSize: theme.fontMicro }
                    }
                    Repeater {
                        model: root.registry
                        delegate: Item {
                            width: parent.width
                            height: 30
                            QText {
                                x: 10
                                width: parent.width * 0.18
                                anchors.verticalCenter: parent.verticalCenter
                                text: "P" + modelData.page + "." + (modelData.cell + 1)
                                color: theme.text
                                font.pixelSize: theme.fontMicro
                            }
                            QText {
                                x: parent.width * 0.20
                                width: parent.width * 0.30
                                anchors.verticalCenter: parent.verticalCenter
                                text: modelData.packageName
                                color: theme.text
                                font.pixelSize: theme.fontMicro
                                elide: Text.ElideRight
                            }
                            QText {
                                x: parent.width * 0.52
                                width: parent.width * 0.18
                                anchors.verticalCenter: parent.verticalCenter
                                text: modelData.state
                                color: modelData.state === "placed" ? theme.success : theme.warning
                                font.pixelSize: theme.fontMicro
                            }
                            QText {
                                x: parent.width * 0.72
                                width: parent.width * 0.27
                                anchors.verticalCenter: parent.verticalCenter
                                text: modelData.reason
                                color: theme.muted
                                font.pixelSize: theme.fontMicro
                                elide: Text.ElideRight
                            }
                        }
                    }
                }
            }
        }
    }

    QText {
        objectName: "layoutFallback"
        x: 24
        y: theme.bodyHeight - 40
        width: parent.width - 48
        text: "All Apps fallback: " + (root.fallback.length === 0
              ? "empty (no overflow tiles)"
              : root.fallback.join(" · "))
              + "   ·   Basic home unsupported   ·   AllMenus host "
              + (root.layout.allMenusHost ? "present" : "missing")
              + "   ·   OEM tiles fixed"
        color: root.fallback.length === 0 ? theme.secondary : theme.warning
        font.pixelSize: theme.fontMicro
        elide: Text.ElideRight
    }
}
