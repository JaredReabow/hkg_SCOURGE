// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// 108 px package row: name/version/state/trust plus kind/scope/id/size.
import QtQuick 2.0
import "../common"

Rectangle {
    id: root
    property var pkg: ({})
    property int rowIndex: 0
    property bool selected: false
    property bool explainBadges: true
    signal opened()
    signal badgeClicked(string key)

    objectName: "packageRow_" + rowIndex
    height: 108
    color: root.selected ? theme.selected : (rowMouse.pressActive ? theme.surfacePressed : theme.surface)
    border.width: 1
    border.color: root.selected ? theme.accent : theme.border

    ScourgeTheme { id: theme }

    Rectangle {
        visible: root.selected
        width: 6
        height: parent.height
        color: theme.accent
    }

    QText {
        id: nameText
        objectName: "packageRowName_" + root.rowIndex
        x: 24
        y: 10
        width: Math.min(implicitWidth, parent.width * 0.34)
        text: root.pkg.name ? root.pkg.name : (root.pkg.id ? root.pkg.id : "")
        color: theme.text
        font.pixelSize: theme.fontBody
        font.bold: true
        elide: Text.ElideRight
    }

    QText {
        id: versionText
        x: nameText.x + nameText.width + 14
        y: 19
        text: root.pkg.version ? root.pkg.version : ""
        color: theme.secondary
        font.pixelSize: theme.fontCaption
        elide: Text.ElideRight
    }

    Row {
        id: badgeRow
        z: 2
        x: versionText.x + versionText.width + 16
        y: 12
        height: 42
        spacing: 8

        ScourgePill {
            objectName: "packageStatePill_" + root.rowIndex
            text: theme.stateLabel(root.pkg)
            tone: theme.stateTone(root.pkg)
            interactive: root.explainBadges
                         && (root.pkg.protected === true || root.pkg.state === "legacy" || root.pkg.state === "deprecated")
            onClicked: root.badgeClicked(root.pkg.state === "deprecated" ? "deprecated"
                                         : (root.pkg.state === "legacy" ? "legacy" : "protected"))
        }

        ScourgePill {
            objectName: "packageTrustPill_" + root.rowIndex
            text: theme.trustLabel(root.pkg.trust)
            tone: theme.trustTone(root.pkg.trust)
            interactive: root.explainBadges && root.pkg.trust === "unverified"
            onClicked: root.badgeClicked("unverified")
        }
    }

    QText {
        anchors.right: parent.right
        anchors.rightMargin: 26
        y: 16
        text: root.pkg.size ? root.pkg.size : ""
        color: theme.secondary
        font.pixelSize: theme.fontSmall
    }

    QText {
        id: subtitle
        x: 24
        y: 64
        width: parent.width - 80
        text: (root.pkg.kind ? root.pkg.kind : "?") + " / " + (root.pkg.scope ? root.pkg.scope : "?")
              + "  ·  " + (root.pkg.id ? root.pkg.id : "")
              + (root.pkg.lineage ? "  ·  " + root.pkg.lineage : "")
              + (root.pkg.size ? "  ·  " + root.pkg.size : "")
        color: theme.secondary
        font.pixelSize: theme.fontMicro
        elide: Text.ElideRight
    }

    QText {
        anchors.right: parent.right
        anchors.rightMargin: 24
        anchors.bottom: parent.bottom
        anchors.bottomMargin: 14
        text: "›"
        color: theme.accent
        font.pixelSize: theme.fontSecondary
    }

    MouseArea {
        id: rowMouse
        anchors.fill: parent
        property bool pressActive: false
        onPressed: pressActive = true
        onPositionChanged: if (!containsMouse) pressActive = false
        onExited: pressActive = false
        onReleased: {
            if (pressActive) root.opened()
            pressActive = false
        }
    }
}
