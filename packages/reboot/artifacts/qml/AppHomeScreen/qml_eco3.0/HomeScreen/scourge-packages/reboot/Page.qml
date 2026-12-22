// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// REBOOT_PAYLOAD_260128
// Passive package page for the independent Reboot package.
// AdapterPageHost owns y=90/h=630, visibility, focus and the input shield.
// This page exposes the generation handshake, talks only to 127.0.0.1:8092,
// and reads no other app's state or patches shared HomeScreen QML.
import QtQuick 2.0
import "../../../component"
import "../../../component/common"
import HMIEVENTS 1.0

Item {
    id: root

    property int qmlGeneration: 1
    property var entry: null
    property var pageHost: null
    signal closeRequested()

    property string daemonBase: "http://127.0.0.1:8092"
    property string mode: "confirm"       // confirm | pending | unavailable | error
    property bool serviceOk: false
    property string serviceState: "idle"
    property string errorText: ""

    readonly property bool pending: mode === "pending"
    // The adapter reuses a loaded page across opens. Reset the dialog when the
    // host's requested state rises, and only poll while the host wants it.
    readonly property bool hostOpen: pageHost !== null && pageHost !== undefined
                                     && pageHost.requested === true

    onHostOpenChanged: {
        if (!hostOpen) return
        mode = "confirm"
        errorText = ""
        popup.startOpenAnimation()
        refresh()
    }

    function applyStatus(d) {
        serviceOk = true
        serviceState = d.state ? d.state : "idle"
        if (mode === "pending") {
            if (serviceState === "error") {
                mode = "error"
                errorText = d.error ? d.error
                          : (d.message ? d.message
                             : "The restart request failed. Try again, or use the reset button.")
            }
            return
        }
        if (serviceState === "rebooting") {
            mode = "pending"
            return
        }
        // Recover from a transient daemon outage or a dismissed error.
        if (mode === "unavailable" || mode === "error") {
            mode = "confirm"
            errorText = ""
        }
    }

    function refresh() {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status === 200) {
                try {
                    applyStatus(JSON.parse(xhr.responseText))
                    return
                } catch (e) {
                    // fall through
                }
            }
            serviceOk = false
            if (mode !== "pending") {
                errorText = "The restart service is not available."
                mode = "unavailable"
            }
        }
        xhr.open("GET", daemonBase + "/status")
        xhr.send()
    }

    function confirm() {
        if (!serviceOk) {
            errorText = "The restart service is not available."
            mode = "unavailable"
            return
        }
        mode = "pending"
        pendingTimer.restart()

        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status === 202 || xhr.status === 200) {
                mode = "pending"
                pendingTimer.restart()
                return
            }
            var reason = ""
            try {
                var d = JSON.parse(xhr.responseText)
                reason = d.reason ? d.reason : ""
            } catch (e) {
                // ignore
            }
            if (reason === "already_rebooting") {
                mode = "pending"
                pendingTimer.restart()
            } else {
                mode = "error"
                if (reason === "update_in_progress") {
                    errorText = "An update is in progress. Do not restart the head unit."
                } else if (reason === "forbidden") {
                    errorText = "The restart request was rejected."
                } else {
                    errorText = "The restart request failed. Try again, or use the reset button."
                }
            }
        }
        xhr.open("POST", daemonBase + "/reboot")
        xhr.setRequestHeader("X-Reboot-App", "1")
        xhr.send()
    }

    function dismiss() {
        if (mode === "pending")
            return
        popup.startCloseAnimation()
    }

    readonly property string bodyText: {
        if (mode === "pending")
            return "Restarting the head unit\u2026\n\nThe screen will return in about a minute."
        if (mode === "error")
            return (errorText !== "" ? errorText
                    : "The restart request failed. Try again, or use the reset button.")
        if (mode === "unavailable")
            return (errorText !== "" ? errorText
                    : "The restart service is not available.")
        if (!serviceOk)
            return "Checking restart service\u2026"
        return "Restart the head unit?\n\nNavigation, media, and camera views will be unavailable for about a minute."
    }

    Component.onCompleted: {
        popup.startOpenAnimation()
        refresh()
    }

    Timer {
        interval: 500
        running: root.visible
        repeat: true
        triggeredOnStart: true
        onTriggered: root.refresh()
    }

    Timer {
        id: pendingTimer
        interval: 60000
        repeat: false
        onTriggered: {
            if (root.mode === "pending") {
                root.mode = "error"
                root.errorText = "The restart did not complete. Use the reset button."
            }
        }
    }

    // Visual dimming only. The adapter's shield below the loader owns input.
    Rectangle {
        anchors.fill: parent
        color: ConstantModel.GENERAL_COLOR_BLACK
        opacity: ConstantModel.GENERAL_OPACITY_PERCENT_70
    }

    QPopupAnimationItem {
        id: popup
        anchors.centerIn: parent
        width: ConstantModel.APP_HOME_POPUP_WIDTH_MID
        height: Math.max(ConstantModel.APP_HOME_POPUP_1LINE_HEIGHT,
                         ConstantModel.APP_HOME_POPUP_1LINE_HEIGHT
                         + (bodyTextItem.lineCount - 1)
                           * ConstantModel.APP_HOME_POPUP_TEXT_LINE_SPACING)

        QVerticalButton {
            id: panel
            btnWidth: parent.width
            btnHeight: parent.height
            topImages: [defineModel.co_bg_popup_mid_t]
            middleImages: [defineModel.co_bg_popup_mid_m]
            botImages: [defineModel.co_bg_popup_mid_b]
        }

        Q_ThemeImage {
            anchors.horizontalCenter: parent.horizontalCenter
            y: 27
            themeSource: root.mode === "confirm"
                         ? defineModel.co_ic_question : defineModel.co_ic_info
        }

        QText {
            id: bodyTextItem
            anchors.centerIn: parent
            width: parent.width - 84
            text: root.bodyText
            font.pixelSize: ConstantModel.FONT_SIZE_39
            color: HomeThemeHelper.normalTextColor
            wrapMode: Text.WordWrap
            horizontalAlignment: Text.AlignHCenter
            verticalAlignment: Text.AlignVCenter
            lineHeightMode: Text.FixedHeight
            lineHeight: ConstantModel.APP_HOME_POPUP_TEXT_LINE_SPACING
        }

        Item {
            id: yesWrap
            visible: root.mode === "confirm"
            width: (popup.width - 36) / 2
            height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
            anchors.left: parent.left
            anchors.leftMargin: 12
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 12

            QHMI_ToggleButton {
                width: parent.width
                height: parent.height
                label: TranslationsModel.STR_HOME_YES
                labelSize: ConstantModel.FONT_SIZE_39
                labelColor: HomeThemeHelper.normalTextColor
                enabled: root.serviceOk
                opacity: enabled ? 1 : 0.4
                onBtnRelease: root.confirm()
            }
        }

        Item {
            id: noWrap
            visible: root.mode === "confirm"
            width: (popup.width - 36) / 2
            height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
            anchors.right: parent.right
            anchors.rightMargin: 12
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 12

            QHMI_ToggleButton {
                width: parent.width
                height: parent.height
                label: TranslationsModel.STR_HOME_NO
                labelSize: ConstantModel.FONT_SIZE_39
                labelColor: HomeThemeHelper.normalTextColor
                onBtnRelease: root.dismiss()
            }
        }

        Item {
            id: okWrap
            visible: root.mode === "error" || root.mode === "unavailable"
            width: popup.width - 24
            height: ConstantModel.APP_HOME_POPUP_BUTTON_HEIGHT
            anchors.left: parent.left
            anchors.leftMargin: 12
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 12

            QHMI_ToggleButton {
                width: parent.width
                height: parent.height
                label: TranslationsModel.STR_HOME_OK
                labelSize: ConstantModel.FONT_SIZE_39
                labelColor: HomeThemeHelper.normalTextColor
                onBtnRelease: root.dismiss()
            }
        }

        onClosePopupFinish: root.closeRequested()
    }
}
