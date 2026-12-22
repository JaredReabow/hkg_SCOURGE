// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Settings: grouped stock list with six domains and a danger zone. Root mode
// persists across reboot and says so; changing it requires owner confirmation and a fresh Park; this WIP build has no password backend.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "settingsScreen"
    property var groups: []
    property bool rootMode: false
    property bool preview: true
    property bool managerConnected: false
    property bool wide: true
    signal rowClicked(string id)
    signal rootModeClicked()
    signal trustClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    Rectangle {
        width: parent.width
        height: 72
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        QText {
            x: 24
            y: 4
            text: "Settings"
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
        QText {
            x: 24
            y: 44
            text: "six domains · owner actions require explicit confirmation"
            color: theme.secondary
            font.pixelSize: theme.fontMicro
        }
        ScourgePill {
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            text: root.rootMode ? "ROOT MODE ON" : "PERMISSIONED"
            tone: root.rootMode ? "danger" : "success"
        }
    }

    Rectangle {
        id: rootBanner
        visible: root.rootMode
        y: 72
        width: parent.width
        height: 54
        color: theme.dangerSoft
        border.width: 1
        border.color: theme.danger
        QText {
            x: 24
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - 48
            text: "Root mode ON — persists across reboot; changing requires owner confirmation + Park."
            color: theme.danger
            font.pixelSize: theme.fontMicro
            font.bold: true
            elide: Text.ElideRight
        }
    }

    Flickable {
        objectName: "settingsGroups"
        x: 24
        y: root.rootMode ? 134 : 80
        width: parent.width - 48
        height: theme.bodyHeight - (root.rootMode ? 142 : 88)
        contentWidth: width
        contentHeight: settingsColumn.height
        clip: true

        Column {
            id: settingsColumn
            width: parent.width
            spacing: 10

            Repeater {
                model: root.groups
                delegate: Item {
                    property var groupInfo: modelData
                    width: settingsColumn.width
                    height: groupTitle.height + groupRows.height + 8

                    QText {
                        id: groupTitle
                        x: 0
                        y: 0
                        text: groupInfo.name
                        color: theme.accent
                        font.pixelSize: theme.fontMicro
                        font.bold: true
                    }
                    Column {
                        id: groupRows
                        y: 26
                        width: parent.width
                        spacing: 1
                        Repeater {
                            model: groupInfo.rows
                            delegate: Rectangle {
                                width: groupRows.width
                                height: 108
                                color: rowArea.pressActive ? theme.surfacePressed : theme.surface
                                border.width: 1
                                border.color: theme.border

                                QText {
                                    x: 20
                                    y: 12
                                    width: parent.width - 320
                                    text: modelData.title
                                    color: theme.text
                                    font.pixelSize: theme.fontSecondary
                                    elide: Text.ElideRight
                                }
                                QText {
                                    x: 20
                                    y: 56
                                    width: parent.width - 320
                                    text: modelData.id === "package-mode"
                                          ? (root.rootMode ? "MICOM grant enforcement is lifted; persists across reboot."
                                                           : "MICOM grants enforced")
                                          : modelData.detail
                                    color: theme.secondary
                                    font.pixelSize: theme.fontMicro
                                    elide: Text.ElideRight
                                }
                                QText {
                                    anchors.right: parent.right
                                    anchors.rightMargin: 48
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: modelData.id === "package-mode"
                                          ? (root.rootMode ? "Root" : "Permissioned")
                                          : modelData.value
                                    color: theme.text
                                    font.pixelSize: theme.fontSmall
                                    elide: Text.ElideRight
                                }
                                QText {
                                    anchors.right: parent.right
                                    anchors.rightMargin: 20
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: "›"
                                    color: theme.muted
                                    font.pixelSize: theme.fontSecondary
                                }
                                MouseArea {
                                    id: rowArea
                                    anchors.fill: parent
                                    property bool pressActive: false
                                    onPressed: pressActive = true
                                    onPositionChanged: if (!containsMouse) pressActive = false
                                    onExited: pressActive = false
                                    onReleased: {
                                        if (pressActive) root.rowClicked(modelData.id)
                                        pressActive = false
                                    }
                                }
                            }
                        }
                    }
                }
            }

            Item {
                objectName: "settingsDanger"
                width: settingsColumn.width
                height: dangerTitle.height + dangerRows.height + 8
                QText {
                    id: dangerTitle
                    x: 0
                    text: "Danger zone"
                    color: theme.danger
                    font.pixelSize: theme.fontMicro
                    font.bold: true
                }
                Column {
                    id: dangerRows
                    y: 26
                    width: parent.width
                    spacing: 1

                    Rectangle {
                        objectName: "settingsRootModeRow"
                        width: dangerRows.width
                        height: 108
                        color: theme.dangerSoft
                        border.width: 1
                        border.color: theme.danger
                        QText {
                            x: 20
                            y: 12
                            text: "Root package mode"
                            color: theme.danger
                            font.pixelSize: theme.fontSecondary
                            font.bold: true
                        }
                        QText {
                            x: 20
                            y: 56
                            width: parent.width - 300
                            text: root.rootMode
                                  ? "ON — persists across reboot. MICOM grant enforcement is lifted."
                                  : "Permissioned — declared MICOM grants are enforced."
                            color: theme.text
                            font.pixelSize: theme.fontMicro
                            elide: Text.ElideRight
                        }
                        ScourgeButton {
                            anchors.right: parent.right
                            anchors.rightMargin: 16
                            anchors.verticalCenter: parent.verticalCenter
                            width: 220
                            height: theme.touchHeight
                            compact: true
                            label: root.rootMode ? "Change mode…" : "Enable root…"
                            variant: "danger"
                            onClicked: root.rootModeClicked()
                        }
                    }
                    Rectangle {
                        width: dangerRows.width
                        height: 108
                        color: theme.surface
                        border.width: 1
                        border.color: theme.warning
                        QText {
                            x: 20
                            y: 12
                            text: "Replace trust key"
                            color: theme.text
                            font.pixelSize: theme.fontSecondary
                        }
                        QText {
                            x: 20
                            y: 56
                            width: parent.width - 300
                            text: "Owner action · old receipts stay auditable."
                            color: theme.secondary
                            font.pixelSize: theme.fontMicro
                        }
                        ScourgeButton {
                            anchors.right: parent.right
                            anchors.rightMargin: 16
                            anchors.verticalCenter: parent.verticalCenter
                            width: 220
                            height: theme.touchHeight
                            compact: true
                            label: "Replace key…"
                            variant: "secondary"
                            onClicked: root.trustClicked()
                        }
                    }
                }
            }

            QText {
                width: settingsColumn.width
                text: root.managerConnected ? "Manager API connected"
                                            : "Preview data — manager API not attached"
                color: root.managerConnected ? theme.success : theme.warning
                font.pixelSize: theme.fontMicro
            }
        }
    }
}
