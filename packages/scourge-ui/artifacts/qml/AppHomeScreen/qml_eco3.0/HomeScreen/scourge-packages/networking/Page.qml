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
        { id: "wifi-status", title: "Status", order: 20, candidates: [
            { package: "wifi", page: "wifi", section: 0 }
        ]},
        { id: "wifi-client", title: "Client", order: 30, candidates: [
            { package: "wifi", page: "wifi", section: 1 }
        ]},
        { id: "wifi-carplay", title: "CarPlay AP", order: 40, candidates: [
            { package: "wifi", page: "wifi", section: 2 }
        ]},
        { id: "wifi-ssh", title: "SSH", order: 50, candidates: [
            { package: "networking-ssh", page: "networking-ssh" },
            { package: "wifi", page: "wifi", section: 3 }
        ]},
        // AirPlay follows SSH (order 60); Pi Netbridge is the additive plugin
        // tab after it (order 70).
        { id: "airplay", title: "AirPlay", order: 60, candidates: [
            { package: "airplay", page: "airplay" }
        ]},
        { id: "netbridge", title: "Pi Netbridge", order: 70, candidates: [
            { package: "netbridge", page: "netbridge" }
        ]}
    ]

    property string managerState: "idle"   // idle loading ok unavailable
    property string managerError: ""
    property var visibleTabs: []
    property string currentTabId: ""
    // Track the source we asked the Loader to load. Comparing
    // String(loader.source) to the relative path is not reliable across Qt
    // versions (Qt 5.4 returns a resolved URL), which could close a page and
    // then re-assign the same source without a reload or open.
    property string currentSource: ""
    property bool requestBusy: false

    function open() {
        requested = true
        if (managerState === "ok" && visibleTabs.length > 0) {
            ensureSelection()
            openCurrent()
            // Reconcile on every open so a component package removed while
            // the host was closed falls back to its monolithic provider.
            refresh(true)
        } else {
            refresh()
        }
    }

    function close() {
        closeCurrent()
        requested = false
    }

    function tabEntry(id) {
        for (var i = 0; i < visibleTabs.length; i++) {
            if (visibleTabs[i].id === id)
                return visibleTabs[i]
        }
        return null
    }

    function resolveEntry(tab, installed) {
        if (!tab || !tab.candidates)
            return null
        for (var i = 0; i < tab.candidates.length; i++) {
            var candidate = tab.candidates[i]
            if (installed[candidate.package] === true) {
                return {
                    id: tab.id,
                    title: tab.title,
                    order: tab.order,
                    package: candidate.package,
                    page: candidate.page,
                    section: candidate.section
                }
            }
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

    function configureItem(item, entry) {
        if (item === null || item === undefined
                || entry === null || entry === undefined)
            return
        // Provider pages that support the section contract hide their own
        // chrome and render only the catalogued section. The section value is
        // a reviewed catalog literal, never manager data.
        if (typeof item.embedded !== "undefined") {
            item.embedded = true
            item.width = loader.width
            item.height = loader.height
        }
        if (typeof entry.section === "number"
                && typeof item.currentTab !== "undefined")
            item.currentTab = entry.section
    }

    function openCurrent() {
        if (managerState !== "ok" || visibleTabs.length === 0) {
            closeCurrent()
            return
        }
        var entry = tabEntry(currentTabId)
        if (entry === null) {
            currentTabId = visibleTabs[0].id
            entry = tabEntry(currentTabId)
        }
        var source = loaderSource(entry.page)
        if (loader.item !== null && currentSource === source) {
            configureItem(loader.item, entry)
            callOpen(loader.item)
        } else {
            currentSource = source
            // Clear first so re-selecting a source whose earlier load failed
            // (loader.item === null) really reloads instead of being a no-op.
            loader.source = ""
            loader.source = source
        }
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
        var entry = tabEntry(id)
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
            var resolved = resolveEntry(catalog[j], installed)
            if (resolved !== null)
                result.push(resolved)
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
        currentSource = ""
        managerState = "unavailable"
        managerError = message
        loader.source = ""
    }

    function refresh(quiet) {
        if (requestBusy)
            return
        requestBusy = true
        if (quiet !== true)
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
            font.pixelSize: 36
            textBold: true
            color: "#ffffff"
        }

        Rectangle {
            id: closeButton
            anchors.right: parent.right
            y: 0
            width: 106
            height: 44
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
            y: 56
            width: parent.width
            height: 56
            color: "#11181e"
            Row {
                x: 12
                anchors.verticalCenter: parent.verticalCenter
                spacing: 8
                Repeater {
                    model: root.visibleTabs
                    Rectangle {
                        objectName: "networkingTab-" + modelData.id
                        width: Math.max(140, tabText.implicitWidth + 40)
                        height: 44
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
                            font.pixelSize: 22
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
            y: 122
            width: parent.width
            height: parent.height - 122
            asynchronous: false
            onLoaded: {
                if (item !== null) {
                    root.configureItem(item, root.tabEntry(root.currentTabId))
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
                text: "No networking packages installed. Install AirPlay or the WiFi package to add tabs."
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
