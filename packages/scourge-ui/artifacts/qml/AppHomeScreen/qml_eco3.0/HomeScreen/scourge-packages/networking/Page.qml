// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// WIP: curated Networking tab host. Tabs are enabled by installed packages,
// but the QML source is always one of the reviewed catalog literals below.
import QtQuick 2.2
import "../../../component/common"
import HMIEVENTS 1.0

Item {
    id: root
    property int qmlGeneration: 1

    width: parent && parent.width > 0 ? parent.width : 1280
    height: parent && parent.height > 0 ? parent.height : 630
    clip: true

    signal goHome()

    // The adapter owns the final geometry; these defaults keep the page sane
    // in the offscreen test and in a stand-alone preview.
    property string packagesUrl: "http://127.0.0.1:8094/packages"
    property bool requested: false
    property bool atOtherApp: typeof AppHomeModel !== "undefined"
                               ? AppHomeModel.isAtOtherApp : false
    visible: requested && !atOtherApp
    focus: visible
    enabled: !(typeof AppHomeModel !== "undefined"
               && AppHomeModel.sysPopupShowing)

    // The catalog is intentionally static. A manager response can only select
    // one of these entries; it can never supply a title, path or URL.
    property var catalog: [
        { id: "airplay", title: "AirPlay",     page: "airplay", order: 10 },
        { id: "wifi",    title: "WiFi Client", page: "wifi",    order: 20 },
        { id: "carplay", title: "CarPlay",     page: "carplay", order: 30 },
        { id: "ssh",     title: "SSH",         page: "ssh",     order: 40 }
    ]

    property string managerState: "idle"   // idle loading ok unavailable
    property string managerError: ""
    property var visibleTabs: []
    property string currentTabId: ""
    property bool requestBusy: false

    function open() {
        requested = true
        if (managerState === "ok" && visibleTabs.length > 0) {
            ensureSelection()
            openCurrent()
        } else {
            refresh()
        }
    }

    function close() {
        closeCurrent()
        requested = false
    }

    function catalogEntry(id) {
        for (var i = 0; i < catalog.length; i++) {
            if (catalog[i].id === id)
                return catalog[i]
        }
        return null
    }

    function loaderSource(page) {
        // `page` is a reviewed catalog literal, never a manager field.
        if (typeof page !== "string" || page.length === 0
                || page.indexOf("/") >= 0 || page.indexOf("..") >= 0)
            return ""
        return "../" + page + "/Page.qml"
    }

    function openCurrent() {
        if (managerState !== "ok" || visibleTabs.length === 0) {
            closeCurrent()
            return
        }
        var entry = catalogEntry(currentTabId)
        if (entry === null) {
            currentTabId = visibleTabs[0].id
            entry = catalogEntry(currentTabId)
        }
        var source = loaderSource(entry.page)
        if (loader.source !== source)
            loader.source = source
        else if (loader.item !== null)
            callOpen(loader.item)
    }

    function closeCurrent() {
        if (loader.item !== null)
            callClose(loader.item)
    }

    function callOpen(item) {
        if (item === null || item === undefined)
            return
        if (typeof item.open === "function")
            item.open()
        else if (typeof item.requested !== "undefined")
            item.requested = true
    }

    function callClose(item) {
        if (item === null || item === undefined)
            return
        if (typeof item.close === "function")
            item.close()
        else if (typeof item.requested !== "undefined")
            item.requested = false
    }

    function selectTab(id) {
        var entry = catalogEntry(id)
        if (entry === null || currentTabId === id)
            return
        closeCurrent()
        currentTabId = id
        openCurrent()
    }

    function ensureSelection() {
        if (visibleTabs.length === 0) {
            currentTabId = ""
            closeCurrent()
            return
        }
        for (var i = 0; i < visibleTabs.length; i++) {
            if (visibleTabs[i].id === currentTabId)
                return
        }
        currentTabId = visibleTabs[0].id
    }

    function applyPackagesResponse(text) {
        var data
        try {
            data = JSON.parse(text)
        } catch (error) {
            failManager("The package manager returned invalid JSON.")
            return false
        }
        if (!data || typeof data.length !== "number") {
            failManager("The package manager returned an unexpected package list.")
            return false
        }

        var installed = {}
        for (var i = 0; i < data.length; i++) {
            if (data[i] && typeof data[i].id === "string")
                installed[data[i].id] = true
        }

        var result = []
        for (var j = 0; j < catalog.length; j++) {
            if (installed[catalog[j].id] === true)
                result.push(catalog[j])
        }
        result.sort(function(a, b) {
            if (a.order !== b.order) return a.order - b.order
            return a.id < b.id ? -1 : (a.id > b.id ? 1 : 0)
        })

        var old = currentTabId
        visibleTabs = result
        managerState = "ok"
        managerError = ""
        ensureSelection()
        if (old !== currentTabId && loader.item !== null)
            closeCurrent()
        openCurrent()
        return true
    }

    function failManager(message) {
        closeCurrent()
        visibleTabs = []
        currentTabId = ""
        managerState = "unavailable"
        managerError = message
        loader.source = ""
    }

    function refresh() {
        if (requestBusy)
            return
        requestBusy = true
        managerState = "loading"
        managerError = ""
        timeoutTimer.restart()

        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            requestBusy = false
            timeoutTimer.stop()
            if (xhr.status === 200) {
                applyPackagesResponse(xhr.responseText)
            } else {
                failManager("Package manager unavailable (HTTP "
                            + xhr.status + ").")
            }
        }
        xhr.open("GET", packagesUrl)
        xhr.send()
    }

    Timer {
        id: timeoutTimer
        interval: 6000
        repeat: false
        onTriggered: {
            if (root.requestBusy) {
                root.requestBusy = false
                root.failManager("Package manager did not answer within 6 s.")
            }
        }
    }

    Connections {
        target: (typeof AppHomeModel !== "undefined") ? AppHomeModel : null
        onButtonBackClicked: root.close()
        onIsAtOtherAppChanged: if (AppHomeModel.isAtOtherApp) root.close()
        onCurrentScreenChanged: root.close()
        onRequestHomeByPPChanged: if (AppHomeModel.requestHomeByPP) root.close()
    }

    function beep() {
        if (typeof QML_Handler !== "undefined"
                && typeof HMIEVENTS !== "undefined") {
            QML_Handler.qmlSendEvtKey(HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY)
        }
    }

    Rectangle {
        anchors.fill: parent
        color: "#05080b"
    }

    Item {
        id: content
        x: 40
        y: 18
        width: Math.max(600, root.width - 80)
        height: Math.max(560, root.height - 36)

        QText {
            id: title
            x: 0
            y: 0
            text: "Networking"
            font.pixelSize: 39
            textBold: true
            color: "#ffffff"
        }

        QText {
            x: 0
            y: 50
            width: parent.width - 160
            text: "Tabs are enabled by the packages installed on this unit."
            font.pixelSize: 24
            color: "#a8b6c0"
            elide: Text.ElideRight
        }

        Rectangle {
            id: closeButton
            anchors.right: parent.right
            y: 0
            width: 106
            height: 48
            radius: 6
            color: closeMouse.pressed ? "#3a4650" : "#26313a"
            QText {
                anchors.centerIn: parent
                text: "Close"
                font.pixelSize: 24
                color: "#ffffff"
            }
            MouseArea {
                id: closeMouse
                anchors.fill: parent
                onClicked: root.close()
            }
        }

        // Tab bar: only installed, catalogued providers appear.
        Rectangle {
            id: tabBar
            x: 0
            y: 96
            width: parent.width
            height: 64
            color: "#11181e"
            Row {
                x: 12
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                Repeater {
                    model: root.visibleTabs
                    Rectangle {
                        objectName: "networkingTab-" + modelData.id
                        width: Math.max(150, tabText.implicitWidth + 44)
                        height: 48
                        radius: 6
                        color: root.currentTabId === modelData.id
                               ? "#24445c" : "#1a232b"
                        border.color: root.currentTabId === modelData.id
                                      ? "#6ea8c8" : "#2e3b45"
                        border.width: 1
                        QText {
                            id: tabText
                            anchors.centerIn: parent
                            text: modelData.title
                            font.pixelSize: 24
                            color: root.currentTabId === modelData.id
                                   ? "#ffffff" : "#b7c6d2"
                        }
                        MouseArea {
                            anchors.fill: parent
                            onClicked: root.selectTab(modelData.id)
                        }
                    }
                }
            }
        }

        Loader {
            id: loader
            objectName: "networkingPageLoader"
            x: 0
            y: 174
            width: parent.width
            height: parent.height - 174
            asynchronous: false
            onLoaded: {
                if (item !== null) {
                    root.callOpen(item)
                    if (item.goHome !== undefined)
                        item.goHome.connect(root.goHome)
                }
            }
        }

        Rectangle {
            id: noPackagesCard
            objectName: "noPackagesCard"
            visible: root.managerState === "ok" && root.visibleTabs.length === 0
            anchors.fill: loader
            radius: 10
            color: "#151b20"
            border.color: "#3a4650"
            border.width: 2
            QText {
                anchors.centerIn: parent
                width: parent.width - 80
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                text: "No networking packages installed. Install AirPlay, WiFi Client, CarPlay or SSH to add a tab."
                font.pixelSize: 24
                color: "#d5e2ea"
            }
        }

        Rectangle {
            id: managerUnavailableCard
            objectName: "managerUnavailableCard"
            visible: root.managerState === "unavailable"
            anchors.fill: loader
            radius: 10
            color: "#151b20"
            border.color: "#8a3a1a"
            border.width: 2
            QText {
                anchors.centerIn: parent
                width: parent.width - 80
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.WordWrap
                text: "Package manager unavailable.\n" + root.managerError
                font.pixelSize: 24
                color: "#d97a6a"
            }
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 28
                width: 160
                height: 56
                radius: 6
                color: retryMouse.pressed ? "#3a4650" : "#2f6b4f"
                QText {
                    anchors.centerIn: parent
                    text: "Retry"
                    font.pixelSize: 24
                    color: "#ffffff"
                }
                MouseArea {
                    id: retryMouse
                    anchors.fill: parent
                    onClicked: root.refresh()
                }
            }
        }

        QText {
            visible: root.managerState === "loading"
            anchors.centerIn: loader
            text: "Loading networking packages..."
            font.pixelSize: 24
            color: "#a8b6c0"
        }
    }

    Component.onCompleted: {
        if (requested) refresh()
    }
}
