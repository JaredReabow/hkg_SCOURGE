// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// One morphing job screen: running, success, success+soft, failed·rolled back,
// failed·rollback incomplete, finished while away. No cancel.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "jobScreen"
    property var job: ({})
    property string jobState: "finished_away"
    property bool wide: true
    property bool rebootRequired: false
    property bool preview: true
    signal backClicked()
    signal softShowClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property string stateTitle: {
        if (root.jobState === "running") return "Applying " + (root.job.packageName || "") + " " + (root.job.version || "")
        if (root.jobState === "success") return "Installed — " + (root.job.packageName || "") + " " + (root.job.version || "")
        if (root.jobState === "success_soft") return "Installed — " + (root.job.packageName || "") + " " + (root.job.version || "")
        if (root.jobState === "failed_rolled_back") return "Failed — rolled back"
        if (root.jobState === "failed_rollback_incomplete") return "Failed — rollback incomplete"
        return "Finished while you were away"
    }
    property string stateDetail: {
        if (root.jobState === "running") return "The job keeps running if you leave. There is no cancel."
        if (root.jobState === "success") return "Receipt " + (root.job.receiptId || "") + " · changed and unchanged lists below."
        if (root.jobState === "success_soft") return "Receipt " + (root.job.receiptId || "") + " · soft warnings were recorded."
        if (root.jobState === "failed_rolled_back") return "The transaction rolled back; changed files were restored."
        if (root.jobState === "failed_rollback_incomplete") return "Rollback did not finish. Do not power off; check Diagnostics."
        return "Job " + (root.job.id || "") + " completed at seq " + (root.job.completionSeq || "?")
               + " while this screen was closed."
    }
    property string stateTone: root.jobState === "failed_rollback_incomplete" ? "danger"
                               : root.jobState.indexOf("failed") === 0 ? "warning"
                               : root.jobState === "running" ? "accent" : "success"
    property var phases: root.job.phases || []
    property var changed: root.job.changed || []
    property var unchanged: root.job.unchanged || []
    property var rolledBack: root.job.rolledBack || []
    property var softWarnings: root.job.softWarnings || []

    function toneColor() {
        if (root.stateTone === "danger") return theme.danger
        if (root.stateTone === "warning") return theme.warning
        if (root.stateTone === "accent") return theme.accent
        return theme.success
    }

    Rectangle {
        width: parent.width
        height: 72
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        ScourgeButton {
            x: 16
            y: 9
            width: 200
            height: theme.touchHeight
            compact: true
            label: "‹ Packages"
            variant: "ghost"
            onClicked: root.backClicked()
        }
        QText {
            x: 232
            anchors.verticalCenter: parent.verticalCenter
            text: "Job · " + (root.job.id || "unknown")
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
        }
        QText {
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            text: root.rebootRequired ? "REBOOT REQUIRED" : "no cancel"
            color: root.rebootRequired ? theme.warning : theme.muted
            font.pixelSize: theme.fontMicro
            font.bold: root.rebootRequired
        }
    }

    Flickable {
        y: 72
        width: parent.width
        height: theme.bodyHeight - 72
        contentWidth: width
        contentHeight: content.height + 24
        clip: true

        Column {
            id: content
            x: 24
            y: 12
            width: parent.width - 48
            spacing: 12

            Rectangle {
                width: parent.width
                height: 108
                color: root.stateTone === "danger" ? theme.dangerSoft
                       : root.stateTone === "warning" ? theme.warningSoft
                       : root.stateTone === "accent" ? theme.accentSoft : theme.successSoft
                border.width: 2
                border.color: root.toneColor()
                radius: 10
                QText {
                    objectName: "jobStateTitle"
                    x: 20
                    y: 14
                    width: parent.width - 40
                    text: root.stateTitle
                    color: root.toneColor()
                    font.pixelSize: theme.fontHeading
                    font.bold: true
                    elide: Text.ElideRight
                }
                QText {
                    x: 20
                    y: 64
                    width: parent.width - 40
                    text: root.stateDetail
                    color: theme.text
                    font.pixelSize: theme.fontMicro
                    elide: Text.ElideRight
                }
            }

            Rectangle {
                visible: root.jobState === "running"
                width: parent.width
                height: 8
                radius: 4
                color: theme.surfaceAlt
                Rectangle {
                    width: parent.width * 0.55
                    height: parent.height
                    radius: 4
                    color: theme.accent
                }
            }

            QText {
                text: "Phases"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Column {
                objectName: "jobPhases"
                width: parent.width
                spacing: 2
                Repeater {
                    model: root.phases
                    delegate: Item {
                        width: parent.width
                        height: 46
                        Rectangle {
                            x: 0
                            anchors.verticalCenter: parent.verticalCenter
                            width: 14
                            height: 14
                            radius: 7
                            color: modelData.state === "done" ? theme.success
                                   : modelData.state === "active" ? theme.accent : theme.surfaceAlt
                            border.width: 1
                            border.color: modelData.state === "pending" ? theme.border : "transparent"
                        }
                        QText {
                            x: 28
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width - 200
                            text: modelData.label
                            color: modelData.state === "pending" ? theme.muted : theme.text
                            font.pixelSize: theme.fontSmall
                            elide: Text.ElideRight
                        }
                        QText {
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            text: modelData.state
                            color: modelData.state === "done" ? theme.success
                                   : modelData.state === "active" ? theme.accent : theme.muted
                            font.pixelSize: theme.fontMicro
                        }
                    }
                }
            }

            Flow {
                width: parent.width
                spacing: 12
                Rectangle {
                    width: root.wide ? (parent.width - 24) / 3 : parent.width
                    height: 148
                    color: theme.surface
                    border.width: 1
                    border.color: theme.border
                    radius: 8
                    QText {
                        x: 14
                        y: 8
                        text: "Changed"
                        color: theme.accent
                        font.pixelSize: theme.fontMicro
                        font.bold: true
                    }
                    Item {
                        objectName: "jobChanged"
                        x: 14
                        y: 32
                        width: parent.width - 28
                        height: 108
                        Column {
                            width: parent.width
                            Repeater {
                                model: root.changed
                                delegate: QText {
                                    width: parent.width
                                    height: 24
                                    text: "· " + modelData
                                    color: theme.text
                                    font.pixelSize: theme.fontMicro
                                    elide: Text.ElideRight
                                }
                            }
                        }
                    }
                }
                Rectangle {
                    width: root.wide ? (parent.width - 24) / 3 : parent.width
                    height: 148
                    color: theme.surface
                    border.width: 1
                    border.color: theme.border
                    radius: 8
                    QText {
                        x: 14
                        y: 8
                        text: "Unchanged"
                        color: theme.success
                        font.pixelSize: theme.fontMicro
                        font.bold: true
                    }
                    Item {
                        objectName: "jobUnchanged"
                        x: 14
                        y: 32
                        width: parent.width - 28
                        height: 108
                        Column {
                            width: parent.width
                            Repeater {
                                model: root.unchanged
                                delegate: QText {
                                    width: parent.width
                                    height: 24
                                    text: "· " + modelData
                                    color: theme.secondary
                                    font.pixelSize: theme.fontMicro
                                    elide: Text.ElideRight
                                }
                            }
                        }
                    }
                }
                Rectangle {
                    width: root.wide ? (parent.width - 24) / 3 : parent.width
                    height: 148
                    color: theme.surface
                    border.width: 1
                    border.color: root.jobState.indexOf("failed") === 0 ? theme.warning : theme.border
                    radius: 8
                    QText {
                        x: 14
                        y: 8
                        text: "Rolled back"
                        color: root.jobState.indexOf("failed") === 0 ? theme.warning : theme.muted
                        font.pixelSize: theme.fontMicro
                        font.bold: true
                    }
                    Item {
                        objectName: "jobRollback"
                        x: 14
                        y: 32
                        width: parent.width - 28
                        height: 108
                        Column {
                            width: parent.width
                            Repeater {
                                model: root.rolledBack
                                delegate: QText {
                                    width: parent.width
                                    height: 24
                                    text: "· " + modelData
                                    color: theme.text
                                    font.pixelSize: theme.fontMicro
                                    elide: Text.ElideRight
                                }
                            }
                        }
                    }
                }
            }

            Rectangle {
                objectName: "jobReboot"
                visible: root.rebootRequired
                width: parent.width
                height: 54
                color: theme.warningSoft
                border.width: 1
                border.color: theme.warning
                radius: 8
                QText {
                    x: 16
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width - 32
                    text: "Reboot required persists after this screen closes and after a reboot."
                    color: theme.warning
                    font.pixelSize: theme.fontSmall
                    elide: Text.ElideRight
                }
            }

            QText {
                visible: root.jobState === "success_soft" || root.softWarnings.length > 0
                width: parent.width
                text: root.softWarnings.length + " soft warning(s) — disclosure only: "
                      + (root.softWarnings.length > 0 ? root.softWarnings[0].title : "")
                color: theme.muted
                font.pixelSize: theme.fontMicro
                elide: Text.ElideRight
            }
            QText {
                visible: root.jobState === "failed_rollback_incomplete"
                width: parent.width
                text: "Rollback incomplete is a first-class failure. Do not claim success; check the receipt and recovery state."
                color: theme.danger
                font.pixelSize: theme.fontMicro
                wrapMode: Text.WordWrap
            }
        }
    }
}
