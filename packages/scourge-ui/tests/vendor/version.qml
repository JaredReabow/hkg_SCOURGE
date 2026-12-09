// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// Tiny scene for tests/test_vendor_qt.sh. `qmlscene --verbose --quit` on this
// file prints the runtime's own "Qt <version>" line; the console line covers
// builds that route QML output differently. It must stay loadable by 5.4, so
// it uses plain ES5 and QtQuick 2.0.
import QtQuick 2.0

Item {
    Component.onCompleted: {
        console.log("VENDOR_QT_APPLICATION_VERSION=" + Qt.application.version)
        Qt.exit(0)
    }
}
