// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Plan: one scroll with summary/fingerprint/registry/age, changes, preflight,
// trust and inline hard warnings. The separate warnings screen is used when
// the plan carries >3 hard warnings, any H1, or a multi-step manifest.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "planScreen"
    property var plan: ({})
    property var acceptedIds: []
    property bool wide: true
    property bool stacked: false
    property bool needsWarnings: false
    property bool stale: false
    property bool vehicleLocked: false
    property bool h1Confirmed: false
    property bool preview: true
    property bool softOpen: false

    signal backClicked()
    signal toggleWarning(string id)
    signal applyClicked()
    signal reviewWarningsClicked()
    signal reauthClicked(string id)

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property var hardWarnings: root.plan.hardWarnings || []
    property var softWarnings: root.plan.softWarnings || []
    property int hardCount: root.hardWarnings.length
    property int acceptedCount: {
        var count = 0
        for (var i = 0; i < root.hardWarnings.length; i++) {
            if (root.acceptedIds.indexOf(root.hardWarnings[i].id) >= 0) count++
        }
        return count
    }
    property bool allAccepted: root.hardCount === 0 || root.acceptedCount === root.hardCount
    property bool canApply: root.allAccepted && !root.stale && !root.vehicleLocked
                         && !root.needsWarnings && root.plan.id !== undefined
    property string consentSummary: root.acceptedCount + " of " + root.hardCount + " warnings accepted"

    Rectangle {
        width: parent.width
        height: 60
        color: theme.surfaceAlt
        Rectangle { anchors.bottom: parent.bottom; width: parent.width; height: 1; color: theme.border }
        ScourgeButton {
            x: 24
            anchors.verticalCenter: parent.verticalCenter
            width: 160
            height: 48
            compact: true
            label: "‹ Back"
            variant: "ghost"
            onClicked: root.backClicked()
        }
        QText {
            id: title
            objectName: "planTitle"
            x: 200
            width: parent.width - 620
            anchors.verticalCenter: parent.verticalCenter
            text: "Plan — " + (root.plan.displayName || "Package") + " " + (root.plan.version || "")
            color: theme.text
            font.pixelSize: theme.fontSecondary
            font.bold: true
            elide: Text.ElideRight
        }
        QText {
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            text: "rev " + (root.plan.registryRev || "?") + " · " + (root.plan.age || "")
            color: theme.muted
            font.pixelSize: theme.fontMicro
        }
    }

    Flickable {
        id: scroll
        objectName: "planScroll"
        x: 24
        y: 66
        width: parent.width - 48
        height: 384
        contentWidth: width
        contentHeight: contentColumn.height
        clip: true

        Column {
            id: contentColumn
            width: scroll.width
            spacing: 12

            QText {
                width: parent.width
                text: root.plan.summary || ""
                color: theme.text
                font.pixelSize: theme.fontSecondary
                wrapMode: Text.WordWrap
            }
            QText {
                width: parent.width
                text: "plan " + (root.plan.planId || "?") + "  ·  sha256 " + (root.plan.planSha256 || "?")
                      + "  ·  registry rev " + (root.plan.registryRev || "?") + "  ·  age " + (root.plan.age || "?")
                color: theme.muted
                font.pixelSize: theme.fontMicro
                font.family: "monospace"
                elide: Text.ElideRight
            }

            Rectangle {
                visible: root.stale
                width: parent.width
                height: 54
                color: theme.dangerSoft
                border.width: 1
                border.color: theme.danger
                radius: 6
                QText {
                    x: 16
                    anchors.verticalCenter: parent.verticalCenter
                    text: "Plan is stale — a bundle, registry or live-state change cleared consent. Review again."
                    color: theme.danger
                    font.pixelSize: theme.fontMicro
                }
            }

            QText {
                text: "Changes"
                color: theme.text
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Repeater {
                model: root.plan.changes || []
                delegate: Item {
                    width: contentColumn.width
                    height: 52
                    QText {
                        x: 0
                        y: 0
                        width: 84
                        text: (modelData.kind || "").toUpperCase()
                        color: modelData.kind === "remove" || modelData.kind === "stop" ? theme.danger
                               : modelData.kind === "replace" || modelData.kind === "flag" ? theme.warning
                               : theme.accent
                        font.pixelSize: theme.fontMicro
                        font.bold: true
                    }
                    QText {
                        x: 96
                        y: 0
                        width: parent.width - 96
                        text: modelData.path
                        color: theme.text
                        font.pixelSize: theme.fontSmall
                        elide: Text.ElideRight
                    }
                    QText {
                        x: 96
                        y: 26
                        width: parent.width - 96
                        text: modelData.detail || ""
                        color: theme.secondary
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                }
            }

            Flow {
                width: parent.width
                spacing: 12
                Rectangle {
                    width: root.stacked ? parent.width : (parent.width - 12) / 2
                    height: 148
                    color: theme.surface
                    border.width: 1
                    border.color: theme.border
                    radius: 8
                    QText {
                        x: 16
                        y: 10
                        text: "Preflight"
                        color: theme.text
                        font.pixelSize: theme.fontCaption
                        font.bold: true
                    }
                    QText {
                        x: 16
                        y: 48
                        width: parent.width - 32
                        text: "free " + (root.plan.preflight ? root.plan.preflight.freeBytes : "?")
                              + "  ·  inodes " + (root.plan.preflight ? root.plan.preflight.freeInodes : "?")
                        color: theme.secondary
                        font.pixelSize: theme.fontSmall
                    }
                    QText {
                        x: 16
                        y: 78
                        width: parent.width - 32
                        text: "reserve " + (root.plan.preflight ? root.plan.preflight.reserve : "?")
                              + "  ·  " + (root.plan.preflight && root.plan.preflight.fit ? "fits" : "does not fit")
                        color: root.plan.preflight && root.plan.preflight.fit ? theme.success : theme.danger
                        font.pixelSize: theme.fontSmall
                    }
                    QText {
                        x: 16
                        y: 112
                        width: parent.width - 32
                        text: root.plan.preflight ? root.plan.preflight.detail : ""
                        color: theme.muted
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                }
                Rectangle {
                    width: root.stacked ? parent.width : (parent.width - 12) / 2
                    height: 148
                    color: theme.surface
                    border.width: 1
                    border.color: theme.border
                    radius: 8
                    QText {
                        x: 16
                        y: 10
                        text: "Trust"
                        color: theme.text
                        font.pixelSize: theme.fontCaption
                        font.bold: true
                    }
                    QText {
                        x: 16
                        y: 48
                        width: parent.width - 32
                        text: root.plan.trust || ""
                        color: root.plan.unsigned ? theme.danger : theme.success
                        font.pixelSize: theme.fontSmall
                        wrapMode: Text.WordWrap
                    }
                    QText {
                        x: 16
                        y: 112
                        width: parent.width - 32
                        text: root.plan.unsigned ? "Unsigned — hard warning required" : "Signature is the trust boundary"
                        color: theme.muted
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                }
            }

            QText {
                visible: root.needsWarnings
                text: "Hard warnings — separate review required"
                color: theme.warning
                font.pixelSize: theme.fontCaption
                font.bold: true
            }
            Rectangle {
                visible: root.needsWarnings
                width: parent.width
                height: 96
                color: theme.warningSoft
                border.width: 1
                border.color: theme.warning
                radius: 8
                QText {
                    x: 16
                    y: 12
                    width: parent.width - 32
                    text: root.hardCount + " hard warnings · "
                          + (root.plan.multiStep ? "multi-step manifest" : "H1 present")
                          + " · per-warning consent"
                    color: theme.warning
                    font.pixelSize: theme.fontSmall
                    font.bold: true
                }
                QText {
                    x: 16
                    y: 46
                    width: parent.width - 32
                    text: "Open the warnings screen to accept each warning separately. There is no accept-all."
                    color: theme.secondary
                    font.pixelSize: theme.fontMicro
                    elide: Text.ElideRight
                }
            }

            Item {
                objectName: "planHardWarnings"
                visible: !root.needsWarnings
                width: parent.width
                height: inlineWarnings.height
                Column {
                    id: inlineWarnings
                    width: parent.width
                    spacing: 6
                    QText {
                        visible: root.hardWarnings.length > 0
                        text: "Hard warnings — one consent per warning"
                        color: theme.warning
                        font.pixelSize: theme.fontCaption
                        font.bold: true
                    }
                    Repeater {
                        model: root.hardWarnings
                        delegate: ScourgeWarningRow {
                            width: inlineWarnings.width
                            warning: modelData
                            rowIndex: index
                            accepted: root.acceptedIds.indexOf(modelData.id) >= 0
                            onToggled: root.toggleWarning(id)
                        }
                    }
                }
            }

            Item {
                objectName: "planSoftWarnings"
                width: parent.width
                height: softColumn.height
                Column {
                    id: softColumn
                    width: parent.width
                    spacing: 4
                    QText {
                        width: parent.width
                        text: root.softWarnings.length + " soft warning"
                              + (root.softWarnings.length === 1 ? "" : "s")
                              + " — disclosure only, recorded in the receipt"
                        color: theme.muted
                        font.pixelSize: theme.fontMicro
                    }
                    QText {
                        visible: root.softOpen
                        width: parent.width
                        text: root.softWarnings.length > 0
                              ? root.softWarnings.map(function(w) { return "• " + w.title }).join("\n")
                              : "None."
                        color: theme.secondary
                        font.pixelSize: theme.fontMicro
                        wrapMode: Text.WordWrap
                    }
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: root.softOpen = !root.softOpen
                }
            }
        }
    }

    Rectangle {
        y: theme.bodyHeight - theme.footerHeight
        width: parent.width
        height: theme.footerHeight
        color: theme.surfaceAlt
        border.width: 1
        border.color: theme.border

        QText {
            objectName: "planConsentSummary"
            x: 24
            y: 14
            width: parent.width - (root.needsWarnings ? 660 : 360)
            text: root.consentSummary
            color: root.allAccepted ? theme.success : theme.warning
            font.pixelSize: theme.fontCaption
            font.bold: true
        }
        QText {
            x: 24
            y: 50
            width: parent.width - (root.needsWarnings ? 660 : 360)
            text: root.stale ? "Plan stale — consent cleared."
                  : root.vehicleLocked ? "Vehicle state is not a trusted Park — changes locked."
                  : "Apply is server-checked; any plan or registry change clears consent."
            color: root.stale || root.vehicleLocked ? theme.warning : theme.muted
            font.pixelSize: theme.fontMicro
            elide: Text.ElideRight
        }

        ScourgeButton {
            visible: root.needsWarnings
            anchors.right: applyButton.left
            anchors.rightMargin: 12
            anchors.verticalCenter: parent.verticalCenter
            width: 270
            height: theme.primaryButtonHeight
            compact: true
            label: root.wide ? "Review warnings" : "Review"
            variant: "primary"
            onClicked: root.reviewWarningsClicked()
        }

        ScourgeButton {
            id: applyButton
            objectName: "planApplyButton"
            anchors.right: parent.right
            anchors.rightMargin: 24
            anchors.verticalCenter: parent.verticalCenter
            width: root.wide ? 300 : 260
            height: theme.primaryButtonHeight
            label: "Apply plan"
            variant: "primary"
            enabled: root.canApply
            onClicked: root.applyClicked()
        }
    }
}
