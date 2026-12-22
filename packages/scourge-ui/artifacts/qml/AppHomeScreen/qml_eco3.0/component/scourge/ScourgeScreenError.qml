// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Safe-state host: one of the six named cards; browsing elsewhere stays free.
import QtQuick 2.0
import "../common"

Item {
    id: root
    objectName: "errorScreen"
    property var card: ({})
    property bool wide: true
    signal primaryClicked()
    signal secondaryClicked()

    height: theme.bodyHeight

    ScourgeTheme { id: theme }

    Rectangle { anchors.fill: parent; color: theme.bg }

    ScourgeErrorCard {
        id: errorCard
        anchors.centerIn: parent
        card: root.card
        wide: root.wide
        onPrimaryClicked: root.primaryClicked()
        onSecondaryClicked: root.secondaryClicked()
    }
}
