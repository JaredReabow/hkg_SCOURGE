// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//
// Experimental AltUI host-config schema helpers (WIP).
// Pure ES5 so the vendor Qt 5.4 QML engine and the Qt 6 unit tests share one
// implementation of validation, token resolution and page ordering.
.pragma library

// Stable OEM itemIDs captured from the authentic stock-init VM
// (AllMenuPage1Display / AllMenuPage2Display, 260128 EU).
var TOKEN_TO_ID = {
    "ev": 5,
    "map": 1,
    "navigation": 2,
    "phone": 18,
    "phone-projection": 19,
    "voice-memo": 22,
    "valet-mode": 39,
    "radio": 4,
    "media": 401,
    "quiet-mode": 33,
    "bluelink": 20,
    "blue-link": 20,
    "settings": 24,
    "climate": 21,
    "heat-ventilation": 1003,
    "warmer-ventilation": 1003,
    "seat-arrangement": 1004,
    "memory-seat": 1004,
    "sound-mood-lamp": 10,
    "rear-climate": 34,
    "passenger-airbag": 1008,
    "hyundai-live": 29,
    "notifications": 37,
    "tms-notice": 37,
    "messages": 37,
    "manual": 36
}

var ID_TO_TOKEN = {
    5: "ev",
    1: "map",
    2: "navigation",
    18: "phone",
    19: "phone-projection",
    22: "voice-memo",
    39: "valet-mode",
    4: "radio",
    401: "media",
    33: "quiet-mode",
    20: "bluelink",
    24: "settings",
    21: "climate",
    1003: "heat-ventilation",
    1004: "seat-arrangement",
    10: "sound-mood-lamp",
    34: "rear-climate",
    1008: "passenger-airbag",
    29: "hyundai-live",
    37: "notifications",
    36: "manual"
}

var MAX_ENTRIES = 64

function isArray(value) {
    return Object.prototype.toString.call(value) === "[object Array]"
}

function canBeArray(value) {
    return value !== null && value !== undefined && isArray(value)
}

function trim(value) {
    return String(value).replace(/^\s+|\s+$/g, "")
}

function normalizeToken(token) {
    if (typeof token === "number") {
        if (isFinite(token) && Math.floor(token) === token && token >= 0)
            return token
        return -1
    }
    if (typeof token !== "string")
        return -1
    var key = trim(token).toLowerCase().replace(/_/g, "-").replace(/\s+/g, "-")
    if (key.length === 0)
        return -1
    if (TOKEN_TO_ID[key] !== undefined)
        return TOKEN_TO_ID[key]
    if (key.indexOf("id:") === 0) {
        var raw = key.substring(3)
        if (/^[0-9]+$/.test(raw))
            return parseInt(raw, 10)
        return -1
    }
    if (/^[0-9]+$/.test(key))
        return parseInt(key, 10)
    return -1
}

function idToken(id) {
    if (ID_TO_TOKEN[id] !== undefined)
        return ID_TO_TOKEN[id]
    return "id:" + String(id)
}

function tokenId(token) {
    return normalizeToken(token)
}

function tokenForId(id) {
    return idToken(id)
}

function containsId(list, id) {
    for (var i = 0; i < list.length; i++) {
        if (list[i] === id)
            return true
    }
    return false
}

function resolveIdList(rawList, seen) {
    var out = []
    if (!isArray(rawList))
        return out
    for (var i = 0; i < rawList.length; i++) {
        var id = normalizeToken(rawList[i])
        if (id < 0)
            continue
        if (seen !== undefined && seen !== null) {
            if (seen[id])
                continue
            seen[id] = true
        }
        if (!containsId(out, id))
            out.push(id)
    }
    return out
}

function parseConfigText(text) {
    var result = {
        ok: false,
        empty: false,
        error: "",
        hiddenIds: [],
        orderIds: [[], []],
        orderPresent: false
    }
    if (text === null || text === undefined) {
        result.ok = true
        result.empty = true
        return result
    }
    var raw = String(text)
    var body = trim(raw)
    if (body.length === 0) {
        result.ok = true
        result.empty = true
        return result
    }
    var doc
    try {
        doc = JSON.parse(body)
    } catch (e) {
        result.error = "invalid JSON: " + String(e)
        return result
    }
    if (!doc || typeof doc !== "object" || isArray(doc)) {
        result.error = "config must be a JSON object"
        return result
    }
    if (doc.schema !== 1) {
        result.error = "schema must be 1"
        return result
    }
    var hiddenRaw = doc.hidden !== undefined ? doc.hidden : []
    if (!isArray(hiddenRaw)) {
        result.error = "hidden must be an array"
        return result
    }
    if (hiddenRaw.length > MAX_ENTRIES) {
        result.error = "hidden has more than " + MAX_ENTRIES + " entries"
        return result
    }
    var hiddenSeen = {}
    var hidden = resolveIdList(hiddenRaw, hiddenSeen)
    var pages = [[], []]
    var orderPresent = false
    if (doc.order !== undefined) {
        var orderRaw = doc.order
        if (!isArray(orderRaw) || orderRaw.length !== 2) {
            result.error = "order must be an array of exactly two page arrays"
            return result
        }
        orderPresent = true
        var orderSeen = {}
        for (var p = 0; p < 2; p++) {
            if (!isArray(orderRaw[p])) {
                result.error = "order[" + p + "] must be an array"
                return result
            }
            if (orderRaw[p].length > MAX_ENTRIES) {
                result.error = "order[" + p + "] has more than " + MAX_ENTRIES + " entries"
                return result
            }
            pages[p] = resolveIdList(orderRaw[p], orderSeen)
        }
    }
    result.ok = true
    result.hiddenIds = hidden
    result.orderIds = pages
    result.orderPresent = orderPresent
    return result
}

function serializeIds(ids) {
    var out = []
    var seen = {}
    if (!isArray(ids))
        return out
    for (var i = 0; i < ids.length; i++) {
        var id = normalizeToken(ids[i])
        if (id < 0 || seen[id])
            continue
        seen[id] = true
        out.push(idToken(id))
    }
    return out
}

function buildConfigText(hiddenIds, orderPages, includeOrder) {
    var doc = {
        schema: 1,
        hidden: serializeIds(hiddenIds)
    }
    if (includeOrder) {
        var pages = [[], []]
        if (isArray(orderPages)) {
            for (var p = 0; p < 2; p++) {
                if (isArray(orderPages[p]))
                    pages[p] = serializeIds(orderPages[p])
            }
        }
        doc.order = pages
    }
    return JSON.stringify(doc, null, 2)
}

// Merge one page's configured order with the live OEM entries, including
// icons moved from the other page. Icons listed on the other page are
// treated as moved there; unknown or duplicate entries are ignored. Hidden
// icons are omitted. `catalogById` is the metadata map for every captured OEM
// app (both pages).
function mergeCatalogOrder(orderIds, hiddenIds, pageIndex, ownDefaultIds, catalogById) {
    var out = []
    var hidden = {}
    var other = {}
    var i
    if (isArray(hiddenIds)) {
        for (i = 0; i < hiddenIds.length; i++)
            hidden[hiddenIds[i]] = true
    }
    var ownOrder = []
    var otherOrder = []
    if (isArray(orderIds)) {
        if (isArray(orderIds[pageIndex]))
            ownOrder = orderIds[pageIndex]
        if (isArray(orderIds[1 - pageIndex]))
            otherOrder = orderIds[1 - pageIndex]
    }
    for (i = 0; i < otherOrder.length; i++)
        other[otherOrder[i]] = true
    for (i = 0; i < ownOrder.length; i++) {
        var id = ownOrder[i]
        if (hidden[id] || containsId(out, id))
            continue
        if (!catalogEntryUsable(catalogById ? catalogById[id] : undefined))
            continue
        out.push(id)
    }
    if (isArray(ownDefaultIds)) {
        for (i = 0; i < ownDefaultIds.length; i++) {
            var did = ownDefaultIds[i]
            if (hidden[did] || other[did] || containsId(out, did))
                continue
            out.push(did)
        }
    }
    return out
}

// Legacy helper kept for the pure layout tests and callers with no cross-page
// catalog: same merge against a single page's default id list.
function catalogEntryUsable(entry) {
    if (!entry || entry.itemID === undefined || entry.itemID < 0)
        return false
    if (entry.visible === false || entry.isdummy === true)
        return false
    return true
}

function filterCatalog(catalog) {
    var out = {}
    if (!catalog)
        return out
    for (var key in catalog) {
        if (!catalog.hasOwnProperty(key))
            continue
        var entry = catalog[key]
        if (catalogEntryUsable(entry))
            out[entry.itemID] = entry
    }
    return out
}

// Drop every catalog entry owned by one OEM page before that page's grid
// re-enumerates its live model, so removed/disabled apps cannot linger in
// ordered layouts or edit drafts.
function pruneCatalogPage(catalog, pageIndex) {
    var out = {}
    if (!catalog)
        return out
    for (var key in catalog) {
        if (!catalog.hasOwnProperty(key))
            continue
        var entry = catalog[key]
        if (entry && entry.defaultPage === pageIndex)
            continue
        out[key] = entry
    }
    return out
}

function mergeOrder(orderIds, hiddenIds, pageIndex, defaultIds) {
    var out = []
    var hidden = {}
    var other = {}
    var i
    if (isArray(hiddenIds)) {
        for (i = 0; i < hiddenIds.length; i++)
            hidden[hiddenIds[i]] = true
    }
    var ownOrder = []
    var otherOrder = []
    if (isArray(orderIds)) {
        if (isArray(orderIds[pageIndex]))
            ownOrder = orderIds[pageIndex]
        if (isArray(orderIds[1 - pageIndex]))
            otherOrder = orderIds[1 - pageIndex]
    }
    for (i = 0; i < otherOrder.length; i++)
        other[otherOrder[i]] = true
    for (i = 0; i < ownOrder.length; i++) {
        var id = ownOrder[i]
        if (hidden[id] || !containsId(defaultIds, id) || containsId(out, id))
            continue
        out.push(id)
    }
    for (i = 0; i < defaultIds.length; i++) {
        var did = defaultIds[i]
        if (hidden[did] || other[did] || containsId(out, did))
            continue
        out.push(did)
    }
    return out
}

function placeInCells(ids, reservedCells, capacity) {
    var cells = []
    var reserved = {}
    var i
    if (isArray(reservedCells)) {
        for (i = 0; i < reservedCells.length; i++)
            reserved[reservedCells[i]] = true
    }
    var next = 0
    for (i = 0; i < capacity; i++) {
        if (reserved[i]) {
            cells.push(-1)
            continue
        }
        if (next < ids.length) {
            cells.push(ids[next])
            next += 1
        } else {
            cells.push(-1)
        }
    }
    return {
        cells: cells,
        overflow: next < ids.length
    }
}

// Move one selected icon within or across the two AltUI pages. Returns a new
// page array on success; capacity is checked against the destination's
// available (non-reserved) slots. Pure so tests can cover the reorder rules.
function moveSelected(editPages, selectedId, dstPage, rawInsertIndex, dstSlots) {
    if (!isArray(editPages) || editPages.length !== 2
            || !isArray(editPages[0]) || !isArray(editPages[1]))
        return { ok: false, reason: "missing", pages: editPages }
    if (dstPage < 0 || dstPage > 1)
        return { ok: false, reason: "missing", pages: editPages }
    var srcPage = -1
    var srcIndex = -1
    for (var p = 0; p < 2; p++) {
        var at = editPages[p].indexOf(selectedId)
        if (at >= 0) {
            srcPage = p
            srcIndex = at
            break
        }
    }
    if (srcPage < 0)
        return { ok: false, reason: "missing", pages: editPages }
    var next = [editPages[0].slice(), editPages[1].slice()]
    next[srcPage].splice(srcIndex, 1)
    var destArr = next[dstPage]
    if (typeof dstSlots === "number" && destArr.length + 1 > dstSlots)
        return { ok: false, reason: "no-slot", pages: editPages }
    var insertAt = Math.max(0, Math.min(rawInsertIndex, destArr.length))
    destArr.splice(insertAt, 0, selectedId)
    return { ok: true, pages: next }
}

function sameOrderPages(a, b) {
    if (!isArray(a) || !isArray(b) || a.length !== 2 || b.length !== 2)
        return false
    for (var p = 0; p < 2; p++) {
        if (!isArray(a[p]) || !isArray(b[p]) || a[p].length !== b[p].length)
            return false
        for (var i = 0; i < a[p].length; i++) {
            if (a[p][i] !== b[p][i])
                return false
        }
    }
    return true
}
