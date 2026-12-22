// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Package detail: 560/960 two-pane at 1920; pushed single column at 1280.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "detailScreen"
    property var pkg: ({})
    property bool wide: true
    property bool locked: false
    property bool preview: true
    signal backClicked()
    signal planClicked()
    signal migrationClicked()
    signal removeClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property var metaRows: [
        { key: "Package ID", value: root.pkg.id || "" },
        { key: "Lineage", value: root.pkg.lineage || "" },
        { key: "Kind / scope", value: (root.pkg.kind || "?") + " / " + (root.pkg.scope || "?") },
        { key: "Size", value: root.pkg.size || "" },
        { key: "Source", value: root.pkg.source || "" }
    ]

    Rectangle {
        width: parent.width
        height: 60
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        ScourgeButton {
            x: 24
            anchors.verticalCenter: parent.verticalCenter
            width: 170
            height: 48
            compact: true
            label: "‹ Packages"
            variant: "ghost"
            onClicked: root.backClicked()
        }
        QText {
            id: topTitle
            objectName: "detailTitle"
            x: 210
            width: parent.width - 560
            anchors.verticalCenter: parent.verticalCenter
            text: (root.pkg.name || "Package") + "  " + (root.pkg.version || "")
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
            elide: Text.ElideRight
        }
        Row {
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            spacing: 8
            ScourgePill {
                text: theme.stateLabel(root.pkg)
                tone: theme.stateTone(root.pkg)
                interactive: root.pkg.protected === true || root.pkg.state === "legacy" || root.pkg.state === "deprecated"
            }
            ScourgePill {
                text: theme.trustLabel(root.pkg.trust)
                tone: theme.trustTone(root.pkg.trust)
            }
        }
    }

    Component {
        id: leftContent
        Column {
            width: parent ? parent.width : 0
            spacing: 10

            QText {
                objectName: "detailIdentity"
                width: parent.width
                text: root.pkg.name || "Package"
                color: theme.text
                font.pixelSize: theme.fontTitle
                font.bold: true
                elide: Text.ElideRight
            }
            QText {
                width: parent.width
                text: (root.pkg.version || "") + "   " + (root.pkg.id || "")
                color: theme.accent
                font.pixelSize: theme.fontCaption
            }
            QText {
                width: parent.width
                text: root.pkg.adopted ? "Adopted from verified legacy bytes"
                      : root.pkg.protected ? "Protected platform package"
                      : root.pkg.state === "legacy" ? "Legacy install · unmanaged"
                      : "Manager-owned receipt"
                color: theme.secondary
                font.pixelSize: theme.fontMicro
            }

            Item { width: 1; height: 4 }

            QText {
                text: "Metadata"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Repeater {
                model: root.metaRows
                delegate: Item {
                    width: parent.width
                    height: 34
                    QText {
                        x: 0
                        width: 150
                        text: modelData.key
                        color: theme.muted
                        font.pixelSize: theme.fontMicro
                    }
                    QText {
                        x: 160
                        width: parent.width - 160
                        text: modelData.value
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                }
            }

            Item { width: 1; height: 4 }

            QText {
                objectName: "detailValidation"
                text: "Validation facets"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Repeater {
                model: root.pkg.validation || []
                delegate: Item {
                    width: parent.width
                    height: 46
                    Rectangle {
                        x: 0
                        anchors.verticalCenter: parent.verticalCenter
                        width: 12
                        height: 12
                        radius: 6
                        color: modelData.status === "pass" ? theme.success
                               : modelData.status === "warn" ? theme.warning : theme.danger
                    }
                    QText {
                        x: 24
                        y: 2
                        width: parent.width - 24
                        text: modelData.label
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                    QText {
                        x: 24
                        y: 24
                        width: parent.width - 24
                        text: modelData.detail
                        color: theme.secondary
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                }
            }

            Item { width: 1; height: 6 }

            ScourgeButton {
                objectName: "detailPlanButton"
                width: parent.width
                height: theme.primaryButtonHeight
                label: "Plan upgrade"
                variant: "primary"
                enabled: !root.locked
                onClicked: root.planClicked()
            }
            ScourgeButton {
                visible: root.pkg.id === "wifi" || root.pkg.id === "wifi1b" || root.pkg.id === "wifi-old"
                width: parent.width
                height: theme.touchHeight
                compact: true
                label: "WiFi migration…"
                variant: "secondary"
                onClicked: root.migrationClicked()
            }
            QText {
                visible: root.locked
                width: parent.width
                text: "Changes locked until a trusted fresh Park."
                color: theme.warning
                font.pixelSize: theme.fontMicro
                wrapMode: Text.WordWrap
            }
        }
    }

    Component {
        id: rightContent
        Column {
            id: rightCol
            width: parent ? parent.width : 0
            spacing: 8

            QText {
                objectName: "detailTiles"
                text: "Tiles"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Repeater {
                model: root.pkg.tiles || []
                delegate: Item {
                    width: parent.width
                    height: 42
                    QText {
                        x: 0
                        width: parent.width - 220
                        text: modelData.id + "  ·  page " + modelData.page + " · slot " + modelData.slot
                        color: theme.text
                        font.pixelSize: theme.fontSmall
                    }
                    ScourgePill {
                        anchors.right: parent.right
                        text: modelData.state
                        tone: modelData.state === "placed" ? "success" : "warning"
                    }
                }
            }
            QText {
                visible: (root.pkg.tiles || []).length === 0
                text: "No tiles — headless utility."
                color: theme.muted
                font.pixelSize: theme.fontMicro
            }

            QText {
                objectName: "detailServices"
                text: "Services"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Repeater {
                model: root.pkg.services || []
                delegate: Item {
                    width: parent.width
                    height: 52
                    QText {
                        x: 0
                        y: 2
                        width: parent.width - 260
                        text: modelData.unit
                        color: theme.text
                        font.pixelSize: theme.fontSmall
                        elide: Text.ElideRight
                    }
                    QText {
                        x: 0
                        y: 28
                        width: parent.width - 260
                        text: modelData.policy
                        color: theme.secondary
                        font.pixelSize: theme.fontMicro
                    }
                    ScourgePill {
                        anchors.right: parent.right
                        text: modelData.state
                        tone: modelData.state === "active" ? "success" : "neutral"
                    }
                }
            }
            QText {
                visible: (root.pkg.services || []).length === 0
                text: "No services."
                color: theme.muted
                font.pixelSize: theme.fontMicro
            }

            QText {
                objectName: "detailCapabilities"
                text: "Capabilities"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Repeater {
                model: root.pkg.capabilities || []
                delegate: Item {
                    width: parent.width
                    height: 38
                    QText {
                        x: 0
                        text: modelData.name + " @" + modelData.version
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                    }
                    QText {
                        x: 360
                        text: modelData.direction + (modelData.range ? "  " + modelData.range : "")
                        color: modelData.direction === "requires" ? theme.warning : theme.success
                        font.pixelSize: theme.fontMicro
                    }
                }
            }
            QText {
                visible: (root.pkg.capabilities || []).length === 0
                text: "No capability declarations."
                color: theme.muted
                font.pixelSize: theme.fontMicro
            }

            QText {
                objectName: "detailRelations"
                text: "Relations"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Repeater {
                model: root.pkg.relations || []
                delegate: QText {
                    width: parent.width
                    height: 34
                    text: modelData.kind + "  ·  " + modelData.target
                          + (modelData.severity ? "  ·  " + modelData.severity : "")
                    color: modelData.kind === "conflicts" ? theme.warning : theme.secondary
                    font.pixelSize: theme.fontMicro
                    elide: Text.ElideRight
                }
            }
            QText {
                visible: (root.pkg.relations || []).length === 0
                text: "No relations."
                color: theme.muted
                font.pixelSize: theme.fontMicro
            }

            QText {
                objectName: "detailRollback"
                text: "Rollback"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            QText {
                width: parent.width
                text: root.pkg.rollback || "No rollback recorded."
                color: theme.secondary
                font.pixelSize: theme.fontMicro
                wrapMode: Text.WordWrap
            }

            Rectangle {
                width: parent.width
                height: 150
                color: theme.dangerSoft
                border.width: 1
                border.color: theme.danger
                radius: 8
                QText {
                    objectName: "detailDanger"
                    x: 16
                    y: 12
                    text: "Danger zone"
                    color: theme.danger
                    font.pixelSize: theme.fontCaption
                    font.bold: true
                }
                QText {
                    x: 16
                    y: 46
                    width: parent.width - 240
                    text: root.pkg.danger || "No direct removal."
                    color: theme.text
                    font.pixelSize: theme.fontMicro
                    wrapMode: Text.WordWrap
                }
                ScourgeButton {
                    anchors.right: parent.right
                    anchors.rightMargin: 12
                    anchors.bottom: parent.bottom
                    anchors.bottomMargin: 12
                    width: 190
                    height: 54
                    compact: true
                    label: "Remove…"
                    variant: "danger"
                    enabled: !root.locked && root.pkg.protected !== true
                    onClicked: root.removeClicked()
                }
                QText {
                    x: 16
                    y: 118
                    text: root.pkg.protected === true
                          ? "Protected platform package — no uninstall."
                          : "Remove opens a plan; nothing is removed directly."
                    color: theme.danger
                    font.pixelSize: theme.fontMicro
                }
            }
        }
    }

    // Wide: exact 560 + 64 gutter + 960 on a 1584 content area.
    Flickable {
        visible: root.wide
        x: 0
        y: 60
        width: 560
        height: 480
        contentWidth: width
        contentHeight: leftLoader.height
        clip: true
        Loader {
            id: leftLoader
            width: parent.width
            sourceComponent: leftContent
        }
    }
    Flickable {
        visible: root.wide
        x: 624
        y: 60
        width: 960
        height: 480
        contentWidth: width
        contentHeight: rightLoader.height
        clip: true
        Loader {
            id: rightLoader
            width: parent.width
            sourceComponent: rightContent
        }
    }

    // Narrow: push the same content into one scroll, no side-by-side pane.
    Flickable {
        visible: !root.wide
        x: 24
        y: 60
        width: parent.width - 48
        height: 480
        contentWidth: width
        contentHeight: pushColumn.height
        clip: true
        Column {
            id: pushColumn
            width: parent.width
            spacing: 12
            Loader { width: parent.width; sourceComponent: leftContent }
            Loader { width: parent.width; sourceComponent: rightContent }
        }
    }
}
