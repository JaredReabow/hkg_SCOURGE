// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// Offscreen scene for tests/test_vendor_qt.sh. The probe copies this file next
// to a rewritten ScourgePage.qml and substitutes @WIDTH@, @HEIGHT@, @OUT@.
// Item.grabToImage arrived with Qt Quick 2.4, so the screenshot itself is the
// load evidence on the vendor Qt 5.4 engine; the console markers only report
// the harness state.
import QtQuick 2.0

Item {
    id: probe
    width: @WIDTH@
    height: @HEIGHT@

    ScourgePage {
        id: page
        x: 0
        y: 90
        requested: true
        forcePreviewMode: true
    }

    Timer {
        interval: 1500
        running: true
        repeat: false
        onTriggered: {
            page.grabToImage(function (result) {
                var saved = result.saveToFile("@OUT@")
                console.log("VENDOR_QT_PROBE_SAVED=" + saved)
                Qt.exit(saved ? 0 : 4)
            })
        }
    }

    Timer {
        interval: 20000
        running: true
        repeat: false
        onTriggered: {
            console.log("VENDOR_QT_PROBE_TIMEOUT")
            Qt.exit(3)
        }
    }
}
