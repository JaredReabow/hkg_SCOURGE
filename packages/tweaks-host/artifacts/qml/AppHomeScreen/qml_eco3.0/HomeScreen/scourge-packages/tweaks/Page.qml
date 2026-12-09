// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Tweaks settings host. Adapter owns the viewport/focus/input shield; this
// page renders only standard contribution delegates and calls the docs/26
// control API. It never patches shared HomeScreen QML.
import QtQuick 2.0
import "../../../component/common"
import "../../../component/scourge-packages/tweaks"

Item {
    id: root
    // Passive package content. AdapterPageHost owns y=90/h=630, visibility,
    // focus and the input shield; this page exposes the generation handshake
    // and requests close through the host.
    property int qmlGeneration: 1
    property var entry: null
    property var pageHost: null
    signal closeRequested()

    property string registryUrl: "file:///rw_data/scourge/ui/registry/tweaks.json"
    property string coreUrl: "http://127.0.0.1:8091"
    property var controls: []
    property var values: ({})
    // The registry revision is a registration generation from the manager.
    // Writable controls use the core's own revision, fetched with each value.
    property string registryRevision: ""
    property string stateRevision: ""
    property string errorText: ""
    property bool serviceOk: false
    property bool loading: false

    function valueFor(id, fallback) {
        return values[id] === undefined ? fallback : values[id]
    }

    function refresh() {
        loadRegistry()
    }

    function loadControlOptions() {
        for (var i = 0; i < controls.length; i++) {
            var c = controls[i]
            if (c.kind !== "timezone" || !c.options_file) continue
            loadTimezoneOptions(c)
        }
    }

    function loadTimezoneOptions(c) {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200 && xhr.status !== 0) return
            try {
                var data = JSON.parse(xhr.responseText)
                c.zones = data.zones ? data.zones : data
                // options_sha256 is verified by the manager/receipt before the
                // registry is published; the host trusts that receipt.
                controls = controls.slice()
            } catch (e) {}
        }
        xhr.open("GET", "file:///rw_data/scourge/packages/"
                 + encodeURIComponent(c.package) + "/ui/"
                 + encodeURIComponent(c.options_file))
        xhr.send()
    }

    function flattenRegistry(doc) {
        if (!doc || doc.contract !== "ui.contributions@1" ||
            doc.schema !== 1 || doc.host !== "tweaks" ||
            !doc.state_revision || !doc.descriptors)
            return null
        var out = []
        for (var i = 0; i < doc.descriptors.length; i++) {
            var desc = doc.descriptors[i]
            if (!desc || desc.type !== "control" || !desc.controls) continue
            for (var j = 0; j < desc.controls.length; j++) {
                var c = desc.controls[j]
                c.package = desc.package
                if (c.kind === "timezone") c.zones = []
                out.push(c)
            }
        }
        out.sort(function(a, b) {
            if (a.order !== b.order) return a.order - b.order
            if (a.package !== b.package) return a.package < b.package ? -1 : 1
            return a.id < b.id ? -1 : (a.id > b.id ? 1 : 0)
        })
        return { controls: out, revision: doc.state_revision }
    }

    function setLocalValue(id, value) {
        var next = {}
        for (var k in values) next[k] = values[k]
        next[id] = value
        values = next
    }

    function loadRegistry() {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status === 200 || xhr.status === 0) {
                try {
                    var flat = flattenRegistry(JSON.parse(xhr.responseText))
                    if (flat) {
                        controls = flat.controls
                        registryRevision = flat.revision
                        stateRevision = ""
                        serviceOk = true
                        errorText = ""
                        loadControlOptions()
                        refreshValues()
                        return
                    }
                } catch (e) {}
            }
            controls = []
            values = ({})
            stateRevision = ""
            errorText = "No Tweaks registry available"
            serviceOk = false
        }
        xhr.open("GET", registryUrl)
        xhr.send()
    }

    function refreshValues() {
        for (var i = 0; i < controls.length; i++) refreshValue(controls[i].id)
    }

    function refreshValue(id) {
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200) return
            try {
                var d = JSON.parse(xhr.responseText)
                if (!d.ok) return
                setLocalValue(id, d.value)
                if (d.state_revision) stateRevision = d.state_revision
                serviceOk = true
            } catch (e) {}
        }
        xhr.open("GET", coreUrl + "/control/" + encodeURIComponent(id))
        xhr.send()
    }

    function applyValue(id, value) {
        if (!serviceOk) return
        if (!stateRevision) { refreshValue(id); errorText = "Refreshing control state…"; return }
        setLocalValue(id, value)
        var xhr = new XMLHttpRequest()
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200) {
                errorText = "Apply failed"
                refreshValue(id)
                return
            }
            try {
                var d = JSON.parse(xhr.responseText)
                if (d.value !== undefined) setLocalValue(id, d.value)
                if (d.state_revision) stateRevision = d.state_revision
                errorText = ""
            } catch (e) { errorText = "Invalid core response" }
        }
        xhr.open("POST", coreUrl + "/control/" + encodeURIComponent(id)
                 + "?value=" + encodeURIComponent(String(value))
                 + "&state_revision=" + encodeURIComponent(stateRevision))
        xhr.send()
    }

    function runAction(id) {
        if (!serviceOk) return
        if (!stateRevision) { refreshValue(id); errorText = "Refreshing control state…"; return }
        var xhr = new XMLHttpRequest()
        xhr.open("POST", coreUrl + "/control/" + encodeURIComponent(id)
                 + "?run=1&state_revision=" + encodeURIComponent(stateRevision))
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE) return
            if (xhr.status !== 200) {
                errorText = "Action unavailable"
                refreshValue(id)
            } else {
                try {
                    var d = JSON.parse(xhr.responseText)
                    if (d.state_revision) stateRevision = d.state_revision
                    errorText = ""
                } catch (e) { errorText = "Invalid action response" }
                refreshValue(id)
            }
        }
        xhr.send()
    }

    Timer {
        interval: 5000
        running: true
        repeat: true
        onTriggered: {
            loadRegistry()
            refreshValues()
        }
    }

    Component.onCompleted: refresh()

    Rectangle {
        anchors.fill: parent
        color: "#0E0E0E"
    }

    Item {
        id: content
        width: Math.min(parent.width, 1180)
        height: parent.height
        anchors.horizontalCenter: parent.horizontalCenter

        QText {
            id: title
            x: 0; y: 4
            text: "Tweaks"
            font.pixelSize: 44
            textBold: true
            color: "#FFFFFF"
        }

        QText {
            id: subtitle
            x: 2; y: 56
            width: parent.width - 180
            text: root.errorText.length ? root.errorText
                  : (root.controls.length ? root.controls.length + " controls"
                     : "No tweak packages installed")
            font.pixelSize: 20
            color: root.errorText.length ? "#FF8A80" : "#9A9A9A"
            elide: Text.ElideRight
        }

        Rectangle {
            id: closeButton
            width: 150; height: 46
            anchors.right: parent.right
            anchors.top: parent.top
            radius: 8
            color: closeArea.pressed ? "#333333" : "#222222"
            border.color: "#444444"
            QText {
                anchors.centerIn: parent
                text: "‹  Close"
                font.pixelSize: 22
                color: "#FFFFFF"
            }
            MouseArea {
                id: closeArea
                anchors.fill: parent
                onClicked: root.closeRequested()
            }
        }

        Flickable {
            id: list
            x: 0
            y: 96
            width: parent.width
            height: parent.height - 96
            clip: true
            contentWidth: width
            contentHeight: column.height
            boundsBehavior: Flickable.StopAtBounds

            Column {
                id: column
                width: list.width
                spacing: 12

                Repeater {
                    model: root.controls
                    delegate: ControlRow {
                        width: column.width
                        control: modelData
                        value: root.valueFor(modelData.id, modelData.default)
                        onValueEdited: root.applyValue(modelData.id, value)
                        onActionRun: root.runAction(modelData.id)
                    }
                }
            }
        }
    }
}
