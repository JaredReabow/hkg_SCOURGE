// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Platform-owned adapter registry reader.
// /rw_data/scourge/ui/registry.json is a projection of installed receipts.
// The manifest's tile_qml/page_qml are authoritative; the adapter never derives
// either path from an id and never accepts a package-supplied path.
import QtQuick 2.0

QtObject {
    id: root

    // Package QML root per docs/25 §3. Production uses the image-baked theme
    // directory; the offline gate points it at a throwaway tree.
    property string qmlRoot: "file:///app/share/AppHomeScreen/qml_eco3.0/"
    // file:///rw_data/scourge/ui/registry.json in production; a fixture in the
    // offline gate. HTTP is accepted so a revision bump test can mutate a file
    // through a helper while this object polls the same source.
    property string source: ""
    property int revision: -1
    property var manifests: []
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
        manifests = []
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

    function oemRoot() {
        return "/app/share/AppHomeScreen/qml_eco3.0/"
    }

    function manifestRelative(path) {
        if (path.indexOf(root.oemRoot()) === 0)
            return path.substring(root.oemRoot().length)
        return path
    }

    function resolveManifestPath(path) {
        return root.qmlRoot + root.manifestRelative(path)
    }

    function resolvedUnderQmlRoot(path) {
        var base = String(Qt.resolvedUrl(root.qmlRoot))
        if (base.charAt(base.length - 1) !== "/")
            base += "/"
        var resolved = String(Qt.resolvedUrl(root.resolveManifestPath(path)))
        return resolved.indexOf(base) === 0
    }

    function generationUrl(path, generation) {
        var resolved = root.resolveManifestPath(path)
        if (generation > 0)
            return resolved + "#scourge-gen=" + generation
        return resolved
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
            // A source change invalidates the in-flight request; never apply
            // text fetched for a previous registry source.
            if (seq !== root.requestSeq)
                return
            if (root.request === xhr)
                root.request = null
            if (xhr.status !== 0 && xhr.status !== 200) {
                root.fail("registry request failed: HTTP " + xhr.status)
                return
            }
            root.applyText(xhr.responseText)
        }
        xhr.open("GET", root.source)
        xhr.send()
    }

    function safeSegments(path) {
        var parts = path.split("/")
        for (var i = 0; i < parts.length; i++) {
            if (parts[i] === "." || parts[i] === "..")
                return false
        }
        return path.indexOf("\\") < 0
    }

    function safeManifestPath(path, kind) {
        if (typeof path !== "string" || path.length === 0)
            return false
        var relative = root.manifestRelative(path)
        if (relative.charAt(0) === "/" || relative.charAt(0) === "\\")
            return false
        if (relative.indexOf(":") >= 0)
            return false
        // QML decodes percent escapes at load time; never let an encoded
        // path escape the manifest root (or smuggle a query/fragment).
        if (relative.indexOf("%") >= 0 || relative.indexOf("?") >= 0
                || relative.indexOf("#") >= 0)
            return false
        if (!root.safeSegments(relative))
            return false
        if (relative.split("/").indexOf("") >= 0)
            return false
        if (kind === "tile" && relative.indexOf("component/scourge-packages/") !== 0)
            return false
        if (kind === "page" && relative.indexOf("HomeScreen/scourge-packages/") !== 0)
            return false
        return root.resolvedUnderQmlRoot(path)
    }

    function fail(message) {
        // Fail closed: a bad registry must not leave the previous snapshot
        // rendering as if it were the current generation.
        root.error = message
        root.ready = false
        root.revision = -1
        root.manifests = []
    }

    function applyText(text) {
        var doc
        try {
            doc = JSON.parse(text)
        } catch (e) {
            root.fail("registry is not JSON: " + e)
            return false
        }
        if (!doc || doc.schema !== 1) {
            root.fail("registry schema must be 1")
            return false
        }
        var nextRevision = doc.revision
        if (typeof nextRevision !== "number" || nextRevision < 1 ||
                Math.floor(nextRevision) !== nextRevision) {
            root.fail("registry revision must be a positive integer")
            return false
        }
        if (!doc.manifests || typeof doc.manifests.length !== "number") {
            root.fail("registry manifests must be an array")
            return false
        }
        var parsed = []
        var seen = {}
        for (var i = 0; i < doc.manifests.length; i++) {
            var item = doc.manifests[i]
            if (!item || typeof item.id !== "string" || item.id.length === 0) {
                root.fail("manifest " + i + " has no id")
                return false
            }
            var tileId = typeof item.tile_id === "string" ? item.tile_id : ""
            var key = item.id + "/" + tileId
            if (seen[key]) {
                root.fail("duplicate manifest id/tile: " + key)
                return false
            }
            seen[key] = true
            if (!root.safeManifestPath(item.tile_qml, "tile") ||
                    !root.safeManifestPath(item.page_qml, "page")) {
                root.fail("manifest " + key + " has a non-conforming QML path")
                return false
            }
            if (item.tile_qml.slice(-9) !== "/Tile.qml" ||
                    item.page_qml.slice(-9) !== "/Page.qml") {
                root.fail("manifest " + key + " tile_qml/page_qml must end in "
                          + "Tile.qml/Page.qml")
                return false
            }
            var generation = 0
            if (item.qml_generation !== undefined) {
                if (typeof item.qml_generation !== "number" ||
                        item.qml_generation < 1 ||
                        Math.floor(item.qml_generation) !== item.qml_generation) {
                    root.fail("manifest " + key + " has invalid qml_generation")
                    return false
                }
                generation = item.qml_generation
            }
            var order = 1000
            if (item.order !== undefined) {
                if (typeof item.order !== "number" ||
                        Math.floor(item.order) !== item.order) {
                    root.fail("manifest " + key + " has invalid order")
                    return false
                }
                order = item.order
            }
            var icon = typeof item.icon === "string" ? item.icon : ""
            var entry = {
                id: item.id,
                tile_id: tileId,
                order: order,
                icon: icon,
                tile_qml: item.tile_qml,
                page_qml: item.page_qml,
                qml_generation: generation,
                allow_driving: item.allow_driving === true,
                activationPending: generation <= 0,
                tileUrl: root.generationUrl(item.tile_qml, generation),
                pageUrl: root.generationUrl(item.page_qml, generation)
            }
            // title/subtitle/glyph are optional presentation overrides. Omit
            // each field when the manifest carries no non-empty string so the
            // packaged tile keeps the values it declares.
            if (typeof item.display_name === "string" && item.display_name.length > 0)
                entry.title = item.display_name
            else if (typeof item.title === "string" && item.title.length > 0)
                entry.title = item.title
            if (typeof item.subtitle === "string" && item.subtitle.length > 0)
                entry.subtitle = item.subtitle
            if (typeof item.glyph === "string" && item.glyph.length > 0)
                entry.glyph = item.glyph
            parsed.push(entry)
        }
        parsed.sort(function(a, b) {
            if (a.order !== b.order)
                return a.order - b.order
            if (a.id !== b.id)
                return a.id < b.id ? -1 : 1
            if (a.tile_id === b.tile_id)
                return 0
            return a.tile_id < b.tile_id ? -1 : 1
        })
        // Same revision means the previous snapshot stays authoritative. A
        // content edit without a revision bump is intentionally ignored.
        if (nextRevision === root.revision)
            return false
        root.manifests = parsed
        root.revision = nextRevision
        root.ready = true
        root.error = ""
        root.reloaded(nextRevision)
        return true
    }
}
