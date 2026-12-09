// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Platform-owned layout reader for /rw_data/scourge/ui/layout.json.
// The manager owns page/cell placement; the adapter only renders the cells it
// publishes. A missing, stale or corrupt layout fails closed: the lane renders
// no tiles rather than guessing a grid position.
import QtQuick 2.0

QtObject {
    id: root

    property string source: ""
    property int revision: -1
    property int pages: 0
    property int cellsPerPage: 0
    property bool fallbackAvailable: false
    property var tiles: []
    property var allApps: []
    property bool ready: false
    property string error: ""
    property int pollInterval: 1000
    property bool polling: true
    property var request: null
    property int requestSeq: 0

    signal reloaded(int revision)

    onSourceChanged: {
        requestSeq++
        request = null
        revision = -1
        pages = 0
        cellsPerPage = 0
        fallbackAvailable = false
        tiles = []
        allApps = []
        ready = false
        error = ""
        refresh()
    }

    property Timer pollTimer: Timer {
        interval: root.pollInterval
        repeat: true
        running: root.polling && root.source.length > 0
        onTriggered: root.refresh()
    }

    function isInteger(value) {
        return typeof value === "number" && Math.floor(value) === value
    }

    function refresh() {
        if (root.source.length === 0 || root.request !== null)
            return
        var seq = root.requestSeq + 1
        root.requestSeq = seq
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
                root.fail("layout request failed: HTTP " + xhr.status)
                return
            }
            root.applyText(xhr.responseText)
        }
        xhr.open("GET", root.source)
        xhr.send()
    }

    function fail(message) {
        root.error = message
        root.ready = false
        root.revision = -1
        root.pages = 0
        root.cellsPerPage = 0
        root.fallbackAvailable = false
        root.tiles = []
        root.allApps = []
    }

    function applyText(text) {
        var doc
        try {
            doc = JSON.parse(text)
        } catch (e) {
            root.fail("layout is not JSON: " + e)
            return false
        }
        if (!doc || doc.schema !== 1) {
            root.fail("layout schema must be 1")
            return false
        }
        if (!root.isInteger(doc.revision) || doc.revision < 1) {
            root.fail("layout revision must be a positive integer")
            return false
        }
        if (!root.isInteger(doc.pages) || doc.pages < 1 || doc.pages > 10) {
            root.fail("layout pages must be an integer between 1 and 10")
            return false
        }
        if (!root.isInteger(doc.cells_per_page) || doc.cells_per_page < 1 ||
                doc.cells_per_page > 64) {
            root.fail("layout cells_per_page must be an integer between 1 and 64")
            return false
        }
        if (typeof doc.fallback_available !== "boolean") {
            root.fail("layout fallback_available must be a boolean")
            return false
        }
        if (!doc.tiles || typeof doc.tiles.length !== "number") {
            root.fail("layout tiles must be an array")
            return false
        }
        if (!doc.all_apps || typeof doc.all_apps.length !== "number") {
            root.fail("layout all_apps must be an array")
            return false
        }
        var parsed = []
        var seenTiles = {}
        var seenCells = {}
        for (var i = 0; i < doc.tiles.length; i++) {
            var item = doc.tiles[i]
            if (!item || typeof item.package !== "string" || item.package.length === 0
                    || typeof item.tile_id !== "string" || item.tile_id.length === 0) {
                root.fail("layout tile " + i + " has no package/tile_id")
                return false
            }
            var key = item.package + "/" + item.tile_id
            if (seenTiles[key]) {
                root.fail("duplicate layout tile: " + key)
                return false
            }
            seenTiles[key] = true
            if (!root.isInteger(item.order)) {
                root.fail("layout tile " + key + " has invalid order")
                return false
            }
            if (!root.isInteger(item.page) || item.page < 1 || item.page > doc.pages) {
                root.fail("layout tile " + key + " has invalid page")
                return false
            }
            if (!root.isInteger(item.cell) || item.cell < 0 ||
                    item.cell >= doc.cells_per_page) {
                root.fail("layout tile " + key + " has invalid cell")
                return false
            }
            var cellKey = item.page + ":" + item.cell
            if (seenCells[cellKey]) {
                root.fail("layout assigns two tiles to page " + item.page
                          + " cell " + item.cell)
                return false
            }
            seenCells[cellKey] = true
            if (typeof item.tile_qml !== "string" || typeof item.page_qml !== "string") {
                root.fail("layout tile " + key + " has no QML paths")
                return false
            }
            parsed.push({
                package: item.package,
                tile_id: item.tile_id,
                order: item.order,
                page: item.page,
                cell: item.cell,
                tile_qml: item.tile_qml,
                page_qml: item.page_qml,
                icon: typeof item.icon === "string" ? item.icon : "",
                allow_driving: item.allow_driving === true
            })
        }
        var fallback = []
        for (var j = 0; j < doc.all_apps.length; j++) {
            var entry = doc.all_apps[j]
            if (!entry || typeof entry.package !== "string" ||
                    typeof entry.tile_id !== "string") {
                root.fail("layout all_apps entry " + j + " has no package/tile_id")
                return false
            }
            fallback.push({
                package: entry.package,
                tile_id: entry.tile_id,
                order: root.isInteger(entry.order) ? entry.order : 0,
                tile_qml: typeof entry.tile_qml === "string" ? entry.tile_qml : "",
                page_qml: typeof entry.page_qml === "string" ? entry.page_qml : "",
                icon: typeof entry.icon === "string" ? entry.icon : "",
                allow_driving: entry.allow_driving === true,
                reason: typeof entry.reason === "string" ? entry.reason : ""
            })
        }
        // Same revision means the previous snapshot stays authoritative.
        if (doc.revision === root.revision)
            return false
        root.tiles = parsed
        root.allApps = fallback
        root.pages = doc.pages
        root.cellsPerPage = doc.cells_per_page
        root.fallbackAvailable = doc.fallback_available
        root.revision = doc.revision
        root.ready = true
        root.error = ""
        root.reloaded(doc.revision)
        return true
    }
}
