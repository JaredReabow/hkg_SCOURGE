// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Packages: one header with title, filters, search/sort, Install; 108 px rows.
// Four full rows + a peeking fifth at 1920; 3 + peek at 1280.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "packagesScreen"
    property var rows: []
    property string filter: "all"
    property string search: ""
    property string sort: "name"
    property var counts: ({all: 0, installed: 0, legacy: 0, deprecated: 0})
    property bool locked: false
    property bool wide: true
    property string selectedId: ""
    signal rowOpened(var pkg)
    signal installClicked()
    signal filterSelected(string key)
    signal searchEdited(string text)
    signal sortClicked()
    signal badgeClicked(string key)

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    property int headerHeight: root.wide ? 90 : 186
    property var filterOptions: [
        {key: "all", label: "All", count: root.counts.all || 0},
        {key: "installed", label: "Installed", count: root.counts.installed || 0},
        {key: "legacy", label: "Legacy", count: root.counts.legacy || 0},
        {key: "deprecated", label: "Deprecated", count: root.counts.deprecated || 0}
    ]

    QText {
        id: title
        x: 24
        y: root.wide ? 10 : 4
        text: "Packages"
        color: theme.text
        font.pixelSize: theme.fontTitle
        font.bold: true
    }
    QText {
        id: countsLine
        objectName: "packageCounts"
        x: 24
        y: root.wide ? 62 : 54
        text: (root.counts.all || 0) + " packages · "
              + (root.counts.installed || 0) + " installed · "
              + (root.counts.legacy || 0) + " legacy · "
              + (root.counts.deprecated || 0) + " deprecated"
        color: theme.secondary
        font.pixelSize: theme.fontMicro
    }

    Row {
        id: filterRow
        objectName: "packageFilterRow"
        x: root.wide ? 270 : 24
        y: root.wide ? 18 : 82
        spacing: 8
        Repeater {
            model: root.filterOptions
            delegate: ScourgePill {
                objectName: "filterPill_" + modelData.key
                text: root.wide ? modelData.label + " " + modelData.count : modelData.label
                tone: root.filter === modelData.key ? "accent" : "neutral"
                selected: root.filter === modelData.key
                interactive: true
                onClicked: root.filterSelected(modelData.key)
            }
        }
    }

    Rectangle {
        id: searchBox
        x: root.wide ? sortBox.x - width - 12 : 24
        y: root.wide ? 18 : 132
        width: root.wide ? 320 : 560
        height: 54
        radius: 6
        color: theme.surfaceAlt
        border.width: 1
        border.color: searchInput.activeFocus ? theme.accent : theme.border
        QText {
            visible: root.search.length === 0
            x: 16
            anchors.verticalCenter: parent.verticalCenter
            text: "Search packages"
            color: theme.muted
            font.pixelSize: theme.fontSmall
        }
        TextInput {
            id: searchInput
            objectName: "packageSearch"
            anchors.fill: parent
            anchors.leftMargin: 16
            anchors.rightMargin: 12
            verticalAlignment: TextInput.AlignVCenter
            text: root.search
            color: theme.text
            font.pixelSize: theme.fontSmall
            clip: true
            onTextChanged: if (text !== root.search) root.searchEdited(text)
        }
    }

    ScourgeButton {
        id: sortBox
        objectName: "packageSortButton"
        anchors.right: installButton.left
        anchors.rightMargin: 12
        y: root.wide ? 18 : 132
        width: root.wide ? 190 : 160
        height: 54
        compact: true
        label: root.wide ? "Sort: " + (root.sort === "name" ? "Name" : "Recent")
                         : (root.sort === "name" ? "Name" : "Recent")
        variant: "secondary"
        onClicked: root.sortClicked()
    }

    ScourgeButton {
        id: installButton
        objectName: "packageInstallButton"
        anchors.right: parent.right
        anchors.rightMargin: 24
        y: 6
        width: root.wide ? 200 : 180
        height: root.wide ? 78 : 66
        label: "Install…"
        variant: "primary"
        enabled: !root.locked
        onClicked: root.installClicked()
    }

    QText {
        visible: root.locked
        anchors.right: installButton.left
        anchors.rightMargin: 16
        anchors.verticalCenter: installButton.verticalCenter
        text: "changes locked"
        color: theme.warning
        font.pixelSize: theme.fontMicro
    }

    ListView {
        id: packageList
        objectName: "packageList"
        x: 24
        y: root.headerHeight + 6
        width: parent.width - 48
        height: theme.bodyHeight - root.headerHeight - 6
        clip: true
        model: root.rows
        spacing: 0

        delegate: ScourgePackageRow {
            width: packageList.width
            pkg: modelData
            rowIndex: index
            selected: root.selectedId === modelData.id
            onOpened: root.rowOpened(modelData)
            onBadgeClicked: root.badgeClicked(key)
        }

        QText {
            visible: root.rows.length === 0
            anchors.centerIn: parent
            text: "No packages match this filter."
            color: theme.muted
            font.pixelSize: theme.fontSecondary
        }
    }

    Rectangle {
        visible: packageList.contentHeight > packageList.height
        x: parent.width - 18
        y: packageList.y + (packageList.contentY / Math.max(1, packageList.contentHeight)) * packageList.height
        width: 6
        height: Math.max(40, packageList.height * packageList.height / Math.max(1, packageList.contentHeight))
        radius: 3
        color: theme.muted
    }
}
