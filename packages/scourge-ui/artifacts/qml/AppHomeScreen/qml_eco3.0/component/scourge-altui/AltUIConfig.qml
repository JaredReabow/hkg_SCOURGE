// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import "AltUILayout.js" as AltUILayout

// Experimental AltUI host-side configuration reader/writer (WIP).
// Reads /rw_data/scourge/ui/altui.json and reloads while AltUI is visible.
// Missing, malformed or structurally invalid files fail open to the stock
// grid (all apps visible, stock order) and never blank the page. Reorder
// saves go through the loopback host writer; a failed save never claims
// success and leaves the displayed layout unchanged.
QtObject {
    id: root

    property string source: "file:///rw_data/scourge/ui/altui.json"
    property string writerUrl: "http://127.0.0.1:8105/ui/altui"
    property bool polling: true
    property int pollInterval: 1000
    property bool ready: true
    property bool present: false
    property bool orderPresent: false
    property string error: ""
    property var hiddenIds: []
    property var orderIds: [[], []]
    property int revision: 0
    property bool saving: false
    property var request: null
    property var saveRequest: null
    property int requestSeq: 0
    property string lastText: "__initial__"
    property string lastSignature: ""

    signal configChanged()
    signal saveFinished(bool ok, string code)

    function stateSignature(hidden, pages, orderOn, presentOn) {
        return String(presentOn) + "|" + String(orderOn) + "|"
                + hidden.join(",") + "|" + pages[0].join(",") + "|"
                + pages[1].join(",")
    }

    function applyState(hidden, pages, orderOn, presentOn) {
        var nextHidden = hidden.slice()
        var nextPages = [pages[0].slice(), pages[1].slice()]
        var sig = root.stateSignature(nextHidden, nextPages, orderOn, presentOn)
        if (sig === root.lastSignature)
            return false
        root.lastSignature = sig
        root.hiddenIds = nextHidden
        root.orderIds = nextPages
        root.orderPresent = orderOn
        root.present = presentOn
        root.revision = (typeof root.revision === "number" ? root.revision : 0) + 1
        root.configChanged()
        return true
    }

    function failOpen(message) {
        root.error = message
        root.ready = true
        if (message.length > 0)
            console.log("ALTUI_CONFIG error: " + message)
        root.applyState([], [[], []], false, false)
    }

    function applyText(text) {
        var t = (text === undefined || text === null) ? "" : String(text)
        if (t === root.lastText)
            return false
        root.lastText = t
        var parsed = AltUILayout.parseConfigText(t)
        if (!parsed.ok) {
            root.failOpen(parsed.error)
            return false
        }
        if (parsed.empty) {
            root.error = ""
            root.ready = true
            console.log("ALTUI_CONFIG missing or empty; using defaults")
            root.applyState([], [[], []], false, false)
            return false
        }
        root.error = ""
        root.ready = true
        var changed = root.applyState(parsed.hiddenIds, parsed.orderIds,
                                      parsed.orderPresent, true)
        if (changed) {
            console.log("ALTUI_CONFIG loaded hidden=" + parsed.hiddenIds.length
                        + " order=" + parsed.orderIds[0].length + "/"
                        + parsed.orderIds[1].length
                        + " orderOn=" + (parsed.orderPresent ? "1" : "0"))
        }
        return changed
    }

    function refresh() {
        if (root.source.length === 0 || (root.request !== null && root.request !== undefined))
            return
        root.requestSeq = (typeof root.requestSeq === "number" ? root.requestSeq : 0) + 1
        var seq = root.requestSeq
        var xhr = new XMLHttpRequest()
        root.request = xhr
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            if (seq !== root.requestSeq)
                return
            if (root.request === xhr)
                root.request = null
            if (xhr.status !== 0 && xhr.status !== 200) {
                root.failOpen("request failed: HTTP " + xhr.status)
                return
            }
            root.applyText(xhr.responseText || "")
        }
        xhr.open("GET", root.source)
        xhr.send()
    }

    // Invalidate any in-flight GET: bump the generation so a late response can
    // never pass the sequence check, and detach the request so the poll loop
    // can start a fresh one. Called around saves so a pre-save GET cannot
    // overwrite the saved text; the detached request finishes harmlessly and
    // its response is ignored by the sequence check.
    function abandonGet() {
        root.requestSeq = (typeof root.requestSeq === "number" ? root.requestSeq : 0) + 1
        root.request = null
    }

    function saveLayout(hidden, orderPages, includeOrder) {
        if (root.saving)
            return false
        var body = AltUILayout.buildConfigText(hidden, orderPages, includeOrder)
        var check = AltUILayout.parseConfigText(body)
        if (!check.ok) {
            console.log("ALTUI_CONFIG save refused: " + check.error)
            root.saveFinished(false, "invalid")
            return true
        }
        root.saving = true
        // A GET that started before this save must not apply its stale
        // response afterwards: invalidate the generation and detach the
        // in-flight request so the saved text stays authoritative.
        root.abandonGet()
        var xhr = new XMLHttpRequest()
        root.saveRequest = xhr
        xhr.onreadystatechange = function() {
            if (xhr.readyState !== XMLHttpRequest.DONE)
                return
            if (root.saveRequest === xhr)
                root.saveRequest = null
            if (xhr.status !== 200) {
                var code = xhr.status === 0 ? "unavailable"
                                           : ("http:" + xhr.status)
                console.log("ALTUI_CONFIG save failed: " + code)
                root.saving = false
                root.saveFinished(false, code)
                return
            }
            // The save is authoritative: invalidate any GET that started
            // while the POST was in flight, then apply the written document
            // before the UI leaves edit mode so the grid never flickers back
            // to a stale pre-edit layout.
            root.abandonGet()
            root.applyText(body)
            root.saving = false
            console.log("ALTUI_CONFIG saved")
            root.saveFinished(true, "")
        }
        xhr.open("POST", root.writerUrl)
        xhr.setRequestHeader("Content-Type", "application/json")
        xhr.send(body)
        return true
    }

    onSourceChanged: {
        root.requestSeq = (typeof root.requestSeq === "number" ? root.requestSeq : 0) + 1
        root.request = null
        root.lastText = "__initial__"
        root.error = ""
        root.ready = true
        root.applyState([], [[], []], false, false)
        root.refresh()
    }
    onPollingChanged: if (root.polling) root.refresh()

    property Timer pollTimer: Timer {
        interval: root.pollInterval
        repeat: true
        running: root.polling && !root.saving && root.source.length > 0
        onTriggered: root.refresh()
    }

    Component.onCompleted: {
        if (root.source.length > 0)
            root.refresh()
    }
}
