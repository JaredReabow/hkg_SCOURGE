// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock QML_Handler singleton (C++ ScrController).
pragma Singleton
import QtQuick 2.0

QtObject {
    property int lastEvent: -1

    function qmlSendEvtKey(event) {
        lastEvent = event
        return true
    }
}
