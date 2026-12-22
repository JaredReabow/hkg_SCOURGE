// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Diagnostics: health facets with checked-at, bounded logs with source/level/
// redaction, and the Terminal tool. Terminal is not a rail destination.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "diagnosticsScreen"
    property var diagnostics: ({})
    property string logSource: "all"
    property string logLevel: "all"
    property bool redaction: true
    property bool wide: true
    signal terminalClicked()
    signal dumpClicked()
    signal sourceClicked(string source)
    signal levelClicked(string level)
    signal redactionClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property var health: root.diagnostics.health || []
    property var sources: root.diagnostics.sources || []
    property var levels: root.diagnostics.levels || []
    property var logs: root.diagnostics.logs || []
    property var visibleLogs: {
        var out = []
        for (var i = 0; i < root.logs.length; i++) {
            var row = root.logs[i]
            if (root.logSource !== "all" && row.source !== root.logSource) continue
            if (root.logLevel !== "all" && row.level !== root.logLevel) continue
            out.push(row)
        }
        return out
    }

    Rectangle {
        width: parent.width
        height: 72
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        QText {
            x: 24
            y: 6
            text: "Diagnostics"
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
        QText {
            id: subtitle
            visible: root.wide
            x: 230
            y: 18
            text: "health · bounded logs · command console"
            color: theme.secondary
            font.pixelSize: theme.fontMicro
        }
        ScourgeButton {
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            width: 190
            height: theme.touchHeight
            compact: true
            label: "Dump logs"
            variant: "secondary"
            onClicked: root.dumpClicked()
        }
        ScourgeButton {
            objectName: "terminalToolButton"
            anchors.right: parent.right
            anchors.rightMargin: 226
            anchors.verticalCenter: parent.verticalCenter
            width: 220
            height: theme.touchHeight
            compact: true
            label: "Terminal…"
            variant: "primary"
            onClicked: root.terminalClicked()
        }
    }

    Row {
        objectName: "diagnosticsHealth"
        x: 24
        y: 80
        width: parent.width - 48
        height: 108
        spacing: 8
        Repeater {
            model: root.health
            delegate: Rectangle {
                width: (parent.width - 24) / Math.max(1, root.health.length)
                height: 108
                color: theme.surface
                border.width: 1
                border.color: theme.border
                radius: 8
                Rectangle {
                    x: 12
                    y: 14
                    width: 12
                    height: 12
                    radius: 6
                    color: modelData.status === "ok" ? theme.success
                           : modelData.status === "warn" ? theme.warning : theme.danger
                }
                QText {
                    x: 32
                    y: 8
                    width: parent.width - 44
                    text: modelData.name
                    color: theme.text
                    font.pixelSize: theme.fontMicro
                    font.bold: true
                    elide: Text.ElideRight
                }
                QText {
                    x: 12
                    y: 38
                    width: parent.width - 24
                    text: modelData.detail
                    color: theme.secondary
                    font.pixelSize: theme.fontMicro
                    wrapMode: Text.WordWrap
                    maximumLineCount: 2
                    elide: Text.ElideRight
                }
                QText {
                    x: 12
                    y: 84
                    text: "checked " + modelData.checked
                    color: theme.muted
                    font.pixelSize: theme.fontMicro
                }
            }
        }
    }

    Row {
        x: 24
        y: 202
        height: 42
        spacing: 6
        Repeater {
            model: root.sources
            delegate: ScourgePill {
                text: modelData
                tone: root.logSource === modelData ? "accent" : "neutral"
                selected: root.logSource === modelData
                interactive: true
                onClicked: root.sourceClicked(modelData)
            }
        }
        ScourgePill {
            text: "all sources"
            tone: root.logSource === "all" ? "accent" : "neutral"
            selected: root.logSource === "all"
            interactive: true
            onClicked: root.sourceClicked("all")
        }
    }

    Row {
        x: 24
        y: 252
        height: 42
        spacing: 6
        Repeater {
            model: root.levels
            delegate: ScourgePill {
                text: modelData
                tone: root.logLevel === modelData ? "accent" : "neutral"
                selected: root.logLevel === modelData
                interactive: true
                onClicked: root.levelClicked(modelData)
            }
        }
        ScourgePill {
            text: root.redaction ? "redaction preview ON" : "redaction preview OFF"
            tone: root.redaction ? "success" : "warning"
            interactive: true
            onClicked: root.redactionClicked()
        }
    }

    Item {
        id: logHost
        objectName: "diagnosticsLogs"
        x: 24
        y: 304
        width: parent.width - 48
        height: 224

        QText {
            x: 0
            y: 0
            text: "Bounded log tail · " + root.visibleLogs.length + " of " + root.logs.length
                  + " lines · source " + root.logSource + " · level " + root.logLevel
                  + (root.redaction ? " · redacted" : " · raw")
            color: theme.muted
            font.pixelSize: theme.fontMicro
            elide: Text.ElideRight
            width: parent.width
        }
        Rectangle {
            y: 28
            width: parent.width
            height: parent.height - 28
            color: theme.bg
            border.width: 1
            border.color: theme.border
            ListView {
                anchors.fill: parent
                anchors.margins: 8
                model: root.visibleLogs
                clip: true
                delegate: Item {
                    width: parent.width
                    height: 30
                    QText {
                        x: 0
                        width: 92
                        anchors.verticalCenter: parent.verticalCenter
                        text: modelData.time
                        color: theme.muted
                        font.pixelSize: theme.fontMicro
                        font.family: "monospace"
                    }
                    QText {
                        x: 98
                        width: 280
                        anchors.verticalCenter: parent.verticalCenter
                        text: modelData.source + " · " + modelData.level
                        color: theme.levelColor(modelData.level)
                        font.pixelSize: theme.fontMicro
                        font.family: "monospace"
                        elide: Text.ElideRight
                    }
                    QText {
                        x: 390
                        width: parent.width - 390
                        anchors.verticalCenter: parent.verticalCenter
                        text: modelData.text
                        color: theme.text
                        font.pixelSize: theme.fontMicro
                        font.family: "monospace"
                        elide: Text.ElideRight
                    }
                }
            }
        }
    }
}
