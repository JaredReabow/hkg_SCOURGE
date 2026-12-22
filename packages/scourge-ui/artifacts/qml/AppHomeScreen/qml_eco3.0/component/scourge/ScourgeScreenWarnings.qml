// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Separate warnings screen for >3 hard warnings, any H1, or a multi-step
// plan. 78 px consent rows; at 1280 one warning card per screen.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "warningsScreen"
    property var plan: ({})
    property bool wide: true
    property var acceptedIds: []
    property int acceptedCount: 0
    property int hardCount: 0
    property bool canApply: false
    property bool stale: false
    property bool locked: false
    property int warningPage: 0
    property bool softOpen: false
    signal backClicked()
    signal accept(string id)
    signal applyClicked()
    signal previousClicked()
    signal nextClicked()
    signal softToggled()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property var hardWarnings: root.plan.hardWarnings || []
    property var softWarnings: root.plan.softWarnings || []
    property var currentWarning: root.hardWarnings.length > 0
                                 ? root.hardWarnings[Math.min(root.warningPage, root.hardWarnings.length - 1)] : ({})

    Rectangle {
        width: parent.width
        height: 72
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        ScourgeButton {
            x: 16
            y: 9
            width: 130
            height: theme.touchHeight
            compact: true
            label: "‹ Plan"
            variant: "ghost"
            onClicked: root.backClicked()
        }
        QText {
            x: 162
            y: 2
            width: parent.width - 520
            text: "Warnings — " + (root.plan.displayName || "") + " " + (root.plan.version || "")
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
            elide: Text.ElideRight
        }
        QText {
            x: 162
            y: 44
            text: root.hardCount + " hard · " + root.softWarnings.length + " soft · "
                  + (root.plan.multiStep ? "multi-step migration" : "single-step")
            color: theme.secondary
            font.pixelSize: theme.fontMicro
            elide: Text.ElideRight
        }
        ScourgePill {
            visible: root.plan.multiStep === true
            anchors.right: parent.right
            anchors.rightMargin: 20
            anchors.verticalCenter: parent.verticalCenter
            text: "MULTI-STEP"
            tone: "warning"
        }
    }

    Item {
        id: content
        y: 72
        width: parent.width
        height: theme.bodyHeight - 72 - theme.footerHeight

        Flickable {
            visible: root.wide
            x: 24
            y: 8
            width: parent.width - 48
            height: parent.height - 16
            contentWidth: width
            contentHeight: warningColumn.height + 60
            clip: true
            Column {
                id: warningColumn
                objectName: "warningsList"
                width: parent.width
                spacing: 4
                Repeater {
                    model: root.hardWarnings
                    delegate: ScourgeWarningRow {
                        width: warningColumn.width
                        warning: modelData
                        rowIndex: index
                        accepted: root.acceptedIds.indexOf(modelData.id) >= 0
                        onToggled: root.accept(id)
                    }
                }
                Item {
                    width: warningColumn.width
                    height: 44
                    QText {
                        anchors.verticalCenter: parent.verticalCenter
                        width: parent.width - 100
                        text: root.softWarnings.length + " soft warning(s) — disclosure only, never blocking"
                        color: theme.muted
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                    QText {
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        text: root.softOpen ? "hide" : "show"
                        color: theme.accent
                        font.pixelSize: theme.fontMicro
                    }
                    MouseArea { anchors.fill: parent; onClicked: root.softToggled() }
                }
                Column {
                    visible: root.softOpen
                    width: warningColumn.width
                    Repeater {
                        model: root.softWarnings
                        delegate: QText {
                            width: warningColumn.width
                            height: 38
                            verticalAlignment: Text.AlignVCenter
                            text: "· " + modelData.title + " — " + modelData.body
                            color: theme.secondary
                            font.pixelSize: theme.fontMicro
                            elide: Text.ElideRight
                        }
                    }
                }
            }
        }

        // 1280: one card per screen; the consent row stays 78 px.
        Item {
            visible: !root.wide
            x: 24
            y: 8
            width: parent.width - 48
            height: parent.height - 16

            Rectangle {
                id: warningCard
                objectName: "warningCard"
                width: parent.width
                height: 286
                color: theme.surface
                border.width: 1
                border.color: root.currentWarning.h1 ? theme.danger : theme.border
                radius: 10

                QText {
                    x: 24
                    y: 18
                    width: parent.width - 150
                    text: root.currentWarning.title || ""
                    color: root.currentWarning.h1 ? theme.danger : theme.text
                    font.pixelSize: theme.fontSecondary
                    font.bold: true
                    wrapMode: Text.WordWrap
                }
                ScourgePill {
                    visible: root.currentWarning.h1 === true
                    anchors.right: parent.right
                    anchors.rightMargin: 20
                    anchors.top: parent.top
                    anchors.topMargin: 18
                    text: "H1"
                    tone: "danger"
                }
                QText {
                    x: 24
                    y: 84
                    width: parent.width - 48
                    text: root.currentWarning.body || ""
                    color: theme.secondary
                    font.pixelSize: theme.fontBase || theme.fontCaption
                    wrapMode: Text.WordWrap
                }
                QText {
                    x: 24
                    y: 150
                    width: parent.width - 48
                    text: "Rollback: " + (root.currentWarning.rollback || "not declared")
                    color: theme.muted
                    font.pixelSize: theme.fontMicro
                    wrapMode: Text.WordWrap
                }

                ScourgeWarningRow {
                    x: 0
                    y: 208
                    width: parent.width
                    warning: ({ id: root.currentWarning.id,
                                h1: root.currentWarning.h1 === true,
                                title: "Accept this warning",
                                body: "One warning, one consent. There is no accept-all." })
                    rowIndex: root.warningPage
                    accepted: root.acceptedIds.indexOf(root.currentWarning.id) >= 0
                    onToggled: root.accept(id)
                }
            }

            Row {
                anchors.top: warningCard.bottom
                anchors.topMargin: 12
                anchors.horizontalCenter: parent.horizontalCenter
                spacing: 18
                ScourgeButton {
                    width: 130
                    height: 54
                    compact: true
                    label: "‹ Prev"
                    variant: "secondary"
                    enabled: root.warningPage > 0
                    onClicked: root.previousClicked()
                }
                QText {
                    width: 100
                    height: 54
                    verticalAlignment: Text.AlignVCenter
                    horizontalAlignment: Text.AlignHCenter
                    text: (root.warningPage + 1) + " / " + root.hardWarnings.length
                    color: theme.secondary
                    font.pixelSize: theme.fontSmall
                }
                ScourgeButton {
                    width: 130
                    height: 54
                    compact: true
                    label: "Next ›"
                    variant: "secondary"
                    enabled: root.warningPage < root.hardWarnings.length - 1
                    onClicked: root.nextClicked()
                }
            }
        }
    }

    Rectangle {
        id: footer
        anchors.bottom: parent.bottom
        width: parent.width
        height: theme.footerHeight
        color: theme.header
        Rectangle { anchors.top: parent.top; width: parent.width; height: 1; color: theme.border }
        QText {
            objectName: "warningConsentSummary"
            x: 24
            y: 10
            width: parent.width - 620
            text: root.acceptedCount + " of " + root.hardCount + " warnings accepted"
            color: root.acceptedCount === root.hardCount ? theme.success : theme.secondary
            font.pixelSize: theme.fontSmall
            elide: Text.ElideRight
        }
        QText {
            x: 24
            y: 44
            width: parent.width - 620
            text: root.stale ? "Plan is stale — consent was cleared."
                  : root.locked ? "Vehicle moving or unknown — changes locked."
                  : "Each warning accepted separately; soft warnings never block."
            color: root.stale || root.locked ? theme.warning : theme.muted
            font.pixelSize: theme.fontMicro
            elide: Text.ElideRight
        }
        ScourgeButton {
            objectName: "warningApplyButton"
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 6
            width: 280
            height: theme.primaryButtonHeight
            label: "Apply plan"
            variant: "primary"
            enabled: root.canApply
            onClicked: root.applyClicked()
        }
    }
}
