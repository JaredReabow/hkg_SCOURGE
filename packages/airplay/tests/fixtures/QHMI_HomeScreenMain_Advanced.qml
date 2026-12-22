// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Synthetic Advanced-home fixture for the text patcher; not an OEM QML file.
// HELLO_PAYLOAD_260128 (synthetic known-base marker for the installer guard)
import QtQuick 2.0

Item {
    id: rootItem
    width: 1920
    height: 720

    function getPageDisplayListModel(index) {
        return null
    }

    Item { id: menuPage; x: 0; y: 90; width: 600; height: 500 }
    Item { id: menuPage2; x: 0; y: 90; width: 600; height: 500 }
    Item { id: menuPage3; x: 0; y: 90; width: 600; height: 500 }

    property int nbrItemsPerPage: 20
    property int totalPagesNormalMode: 3
    property int k_nbrOfColumns: 4
    property int k_itemWidth: 150
    property int k_itemHeight: 120

    Component.onCompleted: {
    }
}
