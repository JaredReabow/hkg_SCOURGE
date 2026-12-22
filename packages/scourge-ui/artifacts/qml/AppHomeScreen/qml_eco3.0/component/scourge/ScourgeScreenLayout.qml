// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Layout: the OEM pages captured by the manager (2 pages × 6×2 on Gen5W),
// registry table slot/state/reason, free cells only, OEM tiles fixed, explicit
// All Apps fallback. No drag, no overflow page.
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
    // The manager reports cells_per_page, never a guessed grid. On the
    // Gen5W capture that is 12 cells = 6 columns × 2 rows. Derive the widest
    // clean grid (up to 6 columns) so another capture cannot be drawn as
    // phantom rows.
    property int cellCount: root.layout.cellsPerPage
                            || (root.pages.length > 0 ? root.pages[0].total || 0 : 0)
    property int columns: {
        if (root.cellCount <= 0) return 6
        for (var c = Math.min(6, root.cellCount); c >= 2; c--)
            if (root.cellCount % c === 0) return c
        return Math.min(6, root.cellCount)
    }
    property int rows: Math.max(1, Math.ceil(root.cellCount / Math.max(1, root.columns)))
    function tileAt(page, cell) {
        for (var i = 0; i < root.registry.length; i++) {
            var t = root.registry[i]
            if (t.state === "placed" && t.page === page && t.cell === cell)
                return String(t.packageName || "tile").split(" · ")[0]
        }
        return ""
    }

    Rectangle {
        width: parent.width
        height: 72
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        QText {
            x: 24
            y: 4
            text: root.pages.length > 0
                  ? "Layout — " + root.pages.length + " fixed " + (root.pages.length === 1 ? "page" : "pages")
                  : "Layout — no pages captured"
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
        QText {
            x: 24
            y: 44
            width: parent.width - 24 - 310
            text: (root.cellCount > 0
                   ? "OEM tiles fixed · " + root.columns + " × " + root.rows
                     + " grid · " + root.cellCount + " cells per page"
                   : "OEM tiles fixed · waiting for the layout capture")
                  + " · placement managed by the registry · revision " + (root.layout.revision || "?")
            color: theme.secondary
            font.pixelSize: theme.fontMicro
            elide: Text.ElideRight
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
                            property int cellW: (width - Math.max(0, root.columns - 1) * 6)
                                                / Math.max(1, root.columns)
                            property int cellH: (height - Math.max(0, root.rows - 1) * 4)
                                                / Math.max(1, root.rows)
                            Repeater {
                                model: root.cellCount
                                delegate: Rectangle {
                                    property string tileName: root.tileAt(pageInfo.page, index)
                                    property bool freeCell: pageInfo.freeKnown !== false
                                                             && pageInfo.free.indexOf(index) >= 0
                                    x: (index % root.columns) * (parent.cellW + 6)
                                    y: Math.floor(index / root.columns) * (parent.cellH + 4)
                                    width: parent.cellW
                                    height: parent.cellH
                                    radius: 4
                                    color: tileName.length > 0 ? theme.accentSoft
                                           : freeCell ? "transparent" : theme.surfaceAlt
                                    border.width: 1
                                    border.color: tileName.length > 0 ? theme.accent
                                                  : freeCell ? theme.border
                                                  : pageInfo.freeKnown === false ? theme.border : theme.muted
                                    QText {
                                        x: 5
                                        y: 2
                                        text: index + 1
                                        color: theme.muted
                                        font.pixelSize: 15
                                    }
                                    QText {
                                        anchors.centerIn: parent
                                        width: parent.width - 12
                                        horizontalAlignment: Text.AlignHCenter
                                        visible: parent.tileName.length > 0
                                        text: parent.tileName
                                        color: theme.text
                                        font.pixelSize: theme.fontMicro
                                        font.bold: true
                                        elide: Text.ElideRight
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
                        width: root.pages.length > 0
                               ? (narrowPages.width - Math.max(0, root.pages.length - 1) * 8)
                                 / root.pages.length
                               : narrowPages.width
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
                            property int cellW: (width - Math.max(0, root.columns - 1) * 3)
                                                / Math.max(1, root.columns)
                            property int cellH: (height - Math.max(0, root.rows - 1) * 2)
                                                / Math.max(1, root.rows)
                            Repeater {
                                model: root.cellCount
                                delegate: Rectangle {
                                    property string tileName: root.tileAt(pageInfo.page, index)
                                    property bool freeCell: pageInfo.freeKnown !== false
                                                             && pageInfo.free.indexOf(index) >= 0
                                    x: (index % root.columns) * (parent.cellW + 3)
                                    y: Math.floor(index / root.columns) * (parent.cellH + 2)
                                    width: parent.cellW
                                    height: parent.cellH
                                    radius: 2
                                    color: tileName.length > 0 ? theme.accentSoft
                                           : freeCell ? "transparent" : theme.surfaceAlt
                                    border.width: 1
                                    border.color: tileName.length > 0 ? theme.accent
                                                  : freeCell ? theme.border
                                                  : pageInfo.freeKnown === false ? theme.border : theme.muted
                                    QText {
                                        anchors.centerIn: parent
                                        width: parent.width - 6
                                        horizontalAlignment: Text.AlignHCenter
                                        visible: parent.tileName.length > 0
                                        text: parent.tileName
                                        color: theme.text
                                        font.pixelSize: 15
                                        elide: Text.ElideRight
                                    }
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
