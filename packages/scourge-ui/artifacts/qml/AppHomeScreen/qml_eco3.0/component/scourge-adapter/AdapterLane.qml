// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Platform-owned adapter lane for one OEM Advanced-home page.
// The manager's layout.json owns page/cell placement; this lane joins it to
// registry.json by (package id, tile_id) and renders only the cells assigned to
// this page. It never invents coordinates, never joins the OEM grid model, and
// fails closed (banner, no tiles) when the pair is missing, stale or corrupt.
import QtQuick 2.0

Item {
    id: root
    clip: false

    property var registry: null
    property var layout: null
    property int pageNumber: 1
    property int columns: 6
    property int cellWidth: 306
    property int cellHeight: 249
    property int originX: 0
    property int originY: 0
    property int bandHeight: 630
    property bool allAppsHostAvailable: false

    property var build: computeBuild()
    property var entries: build.entries
    property var overflowEntries: build.overflow
    property int allAppsCount: build.allApps
    property string error: build.error
    property bool blocked: build.error.length > 0
    property bool allAppsBlocked: pageNumber === 1 && build.allApps > 0
                                 && !allAppsHostAvailable
    property string bannerText: build.error.length > 0
                                ? "BLOCKED: " + build.error
                                : (allAppsBlocked
                                   ? "BLOCKED: " + build.allApps
                                     + " tile(s) need the All Apps host; "
                                     + "integration is pending"
                                   : "")

    signal tileActivated(var entry)

    function computeBuild() {
        var out = { entries: [], overflow: [], allApps: 0, error: "" }
        if (!registry || !layout) {
            out.error = "adapter registry/layout sources are not connected"
            return out
        }
        if (!layout.ready) {
            out.error = layout.error.length > 0 ? layout.error
                                                : "layout.json is unavailable"
            return out
        }
        if (!registry.ready) {
            out.error = registry.error.length > 0 ? registry.error
                                                  : "registry.json is unavailable"
            return out
        }
        if (layout.revision !== registry.revision) {
            out.error = "registry/layout revision mismatch ("
                        + registry.revision + " vs " + layout.revision + ")"
            return out
        }
        // The home renders exactly three Advanced pages; a layout that
        // publishes any other page count would place tiles on a page no lane
        // draws. Fail closed instead of rendering a partial home.
        if (layout.pages !== 3) {
            out.error = "layout publishes " + layout.pages
                        + " pages; the home renders 3"
            return out
        }
        var rows = Math.ceil(layout.cellsPerPage / columns)
        if (rows * cellHeight > bandHeight) {
            out.error = "layout needs " + rows + " rows at " + columns
                        + " columns; the " + bandHeight + "px band fits "
                        + Math.floor(bandHeight / cellHeight)
            return out
        }
        var manifests = {}
        var i
        for (i = 0; i < registry.manifests.length; i++) {
            var m = registry.manifests[i]
            manifests[m.id + "/" + m.tile_id] = m
        }
        for (i = 0; i < layout.tiles.length; i++) {
            var t = layout.tiles[i]
            var key = t.package + "/" + t.tile_id
            var entry = manifests[key]
            if (!entry) {
                out.error = "layout tile " + key + " has no registry entry"
                return out
            }
            // The registry is the authoritative QML path source. layout.json
            // currently carries package-relative paths (the manager normalizes
            // only the registry), so the join key is (package, tile_id), not
            // path equality. Order/driving must still agree.
            if (entry.order !== t.order) {
                out.error = "registry/layout order mismatch for " + key
                return out
            }
            if (entry.allow_driving !== t.allow_driving) {
                out.error = "registry/layout driving mismatch for " + key
                return out
            }
            if (t.page !== root.pageNumber)
                continue
            out.entries.push({
                key: key,
                id: entry.id,
                tile_id: entry.tile_id,
                title: entry.title,
                subtitle: entry.subtitle,
                glyph: entry.glyph,
                icon: entry.icon.length > 0 ? entry.icon : t.icon,
                order: entry.order,
                page: t.page,
                cell: t.cell,
                tile_qml: entry.tile_qml,
                page_qml: entry.page_qml,
                qml_generation: entry.qml_generation,
                allow_driving: entry.allow_driving,
                tileUrl: entry.tileUrl,
                pageUrl: entry.pageUrl,
                x: root.originX + (t.cell % root.columns) * root.cellWidth,
                y: root.originY + Math.floor(t.cell / root.columns) * root.cellHeight
            })
        }
        out.entries.sort(function(a, b) {
            if (a.order !== b.order)
                return a.order - b.order
            if (a.id !== b.id)
                return a.id < b.id ? -1 : 1
            if (a.tile_id === b.tile_id)
                return 0
            return a.tile_id < b.tile_id ? -1 : 1
        })
        out.allApps = layout.allApps.length
        out.overflow = layout.allApps
        return out
    }

    function delegateAt(index) {
        if (index < 0 || index >= repeater.count)
            return null
        return repeater.itemAt(index)
    }

    function tileAt(index) {
        var delegate = delegateAt(index)
        return delegate && delegate.tileItem ? delegate.tileItem : null
    }

    function generationVerifiedAt(index) {
        var delegate = delegateAt(index)
        return delegate ? delegate.generationVerified : false
    }

    function activationPendingAt(index) {
        var delegate = delegateAt(index)
        return delegate ? delegate.activationPending : true
    }

    function slotX(index) {
        var entry = index >= 0 && index < entries.length ? entries[index] : null
        return entry ? entry.x : 0
    }

    function slotY(index) {
        var entry = index >= 0 && index < entries.length ? entries[index] : null
        return entry ? entry.y : 0
    }

    Repeater {
        id: repeater
        model: root.entries

        delegate: AdapterTile {
            id: cell
            objectName: "adapterSlot" + index
            x: modelData.x
            y: modelData.y
            width: root.cellWidth
            height: root.cellHeight
            z: 8
            entry: modelData
            cellWidth: root.cellWidth
            cellHeight: root.cellHeight

            onActivated: root.tileActivated(entry)
        }
    }

    Rectangle {
        objectName: "adapterErrorBanner"
        visible: root.blocked
        x: root.originX + 12
        y: root.originY + 8
        width: Math.min(900, Math.max(0, root.width - root.originX - 24))
        height: 64
        radius: 6
        color: "#7a2323"
        border.color: "#c65a5a"
        border.width: 2
        z: 8

        Text {
            anchors.fill: parent
            anchors.leftMargin: 16
            anchors.rightMargin: 16
            verticalAlignment: Text.AlignVCenter
            elide: Text.ElideRight
            color: "#ffe3e3"
            font.pixelSize: 21
            text: root.bannerText
        }
    }

    Rectangle {
        objectName: "adapterAllAppsBanner"
        visible: root.allAppsBlocked
        x: root.originX + 12
        y: root.originY
           + Math.ceil((root.layout ? root.layout.cellsPerPage : 0) / root.columns)
             * root.cellHeight + 8
        width: Math.min(900, Math.max(0, root.width - root.originX - 24))
        height: 56
        radius: 6
        color: "#7a2323"
        border.color: "#c65a5a"
        border.width: 2
        z: 8

        Text {
            anchors.fill: parent
            anchors.leftMargin: 16
            verticalAlignment: Text.AlignVCenter
            color: "#ffe3e3"
            font.pixelSize: 21
            text: root.bannerText
        }
    }
}
