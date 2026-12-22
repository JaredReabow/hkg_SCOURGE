// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock vertical button frame. Not OEM code: the
// installed Reboot page binds the three image strips and the frame size.
import QtQuick 6.0

Rectangle {
    property int btnWidth: 0
    property int btnHeight: 0
    property var topImages: []
    property var middleImages: []
    property var botImages: []

    width: btnWidth
    height: btnHeight
    radius: 8
    color: "#1d2731"
    border.color: "#1e5b6c"
    border.width: 2
}
