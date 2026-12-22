// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Overview: "Needs you" inbox (max 3 decisions), 54 px system strip,
// 48 px quick actions. Deliberately no gauge wall and no activity feed.
import QtQuick 2.0
import "../common"

Item {
    id: root
    property var inbox: []
    property var system: []
    property var quick: ["Refresh", "Packages", "Layout"]
    property bool wide: true
    signal inboxActivated(int index)
    signal quickActivated(int index)

    objectName: "overviewScreen"
    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property int pad: root.wide ? 36 : 24

    QText {
        id: heading
        objectName: "needsYouHeading"
        x: root.pad
        y: 18
        height: 36
        text: "Needs you"
        color: theme.text
        font.pixelSize: theme.fontSecondary
        font.bold: true
    }
    QText {
        anchors.left: heading.right
        anchors.leftMargin: 16
        anchors.baseline: heading.baseline
        text: root.inbox.length === 0 ? "nothing waiting"
              : root.inbox.length + (root.inbox.length === 1 ? " decision" : " decisions")
        color: theme.muted
        font.pixelSize: theme.fontMicro
    }

    Item {
        id: inboxHost
        objectName: "overviewInbox"
        x: root.pad
        y: 54
        width: parent.width - 2 * root.pad
        height: 324

        Repeater {
            model: root.inbox
            delegate: ScourgeInboxCard {
                objectName: "inboxCard_" + index
                y: index * 108
                width: inboxHost.width
                title: modelData.title
                body: modelData.body
                tone: modelData.tone
                badge: modelData.badge || ""
                onActivated: root.inboxActivated(index)
            }
        }

        Rectangle {
            visible: root.inbox.length === 0
            width: parent.width
            height: 108
            color: theme.surface
            border.width: 1
            border.color: theme.border
            QText {
                x: 24
                anchors.verticalCenter: parent.verticalCenter
                text: "No decisions waiting"
                color: theme.text
                font.pixelSize: theme.fontSecondary
            }
            QText {
                anchors.right: parent.right
                anchors.rightMargin: 24
                anchors.verticalCenter: parent.verticalCenter
                text: "Browsing is always available"
                color: theme.muted
                font.pixelSize: theme.fontSmall
            }
        }
    }

    Rectangle {
        id: systemStrip
        objectName: "overviewSystemStrip"
        x: root.pad
        y: 390
        width: parent.width - 2 * root.pad
        height: 54
        color: theme.surfaceAlt
        border.width: 1
        border.color: theme.border
        Row {
            anchors.fill: parent
            Repeater {
                model: root.system
                delegate: Item {
                    width: systemStrip.width / Math.max(1, root.system.length)
                    height: systemStrip.height
                    QText {
                        objectName: "systemField_" + index
                        x: 18
                        width: parent.width - 28
                        height: parent.height
                        verticalAlignment: Text.AlignVCenter
                        text: typeof modelData === "object"
                              ? modelData.label + " · " + modelData.value
                              : modelData
                        color: theme.secondary
                        font.pixelSize: theme.fontMicro
                        elide: Text.ElideRight
                    }
                }
            }
        }
    }

    Row {
        objectName: "overviewQuickActions"
        x: root.pad
        y: 456
        width: parent.width - 2 * root.pad
        height: 48
        spacing: 12

        Repeater {
            model: root.quick
            delegate: ScourgeButton {
                width: (parent.width - 2 * 12) / Math.max(1, root.quick.length)
                height: 48
                compact: true
                label: modelData
                variant: index === 0 ? "secondary" : "secondary"
                onClicked: root.quickActivated(index)
            }
        }
    }
}
