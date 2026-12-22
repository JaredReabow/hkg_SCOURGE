// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline test stub for the stock popup animation item. Not OEM code: the
// installed Reboot page only needs the open/close entry points and the
// finish signal. Neither animation changes adapter-owned visibility.
import QtQuick 6.0

Item {
    signal closePopupFinish()

    function startOpenAnimation() {}
    function startCloseAnimation() {}
}
