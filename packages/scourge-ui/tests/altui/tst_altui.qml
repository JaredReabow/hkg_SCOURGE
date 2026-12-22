// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 6.0
import QtTest 1.0
import "AltUILayout.js" as Layout
import "AltUITranslations.js" as Strings

Item {
    id: testRoot
    width: 640
    height: 480

    AltUIConfig {
        id: cfgEmpty
        source: ""
        polling: false
    }
    AltUIConfig {
        id: cfgFile
        source: "@FILE_URL@"
        polling: false
    }
    AltUIConfig {
        id: cfgSeq
        source: "@BASE@/sequence.json"
        polling: false
    }
    AltUIConfig {
        id: cfgWrite
        source: ""
        writerUrl: "@BASE@/ui/altui"
        polling: false
    }
    AltUIConfig {
        id: cfgFail
        source: ""
        writerUrl: "@BASE@/ui/fail"
        polling: false
    }
    AltUIConfig {
        id: cfgSlow
        source: ""
        writerUrl: "@BASE@/ui/altui-race"
        polling: false
    }

    TestCase {
        name: "AltUILayout"
        when: windowShown

        function test_01_tokens() {
            compare(Layout.tokenId("phone"), 18)
            compare(Layout.tokenId("Phone"), 18)
            compare(Layout.tokenId("blue-link"), 20)
            compare(Layout.tokenId("bluelink"), 20)
            compare(Layout.tokenId("hyundai_live"), 29)
            compare(Layout.tokenId("voice-memo"), 22)
            compare(Layout.tokenId("notifications"), 37)
            compare(Layout.tokenId("manual"), 36)
            compare(Layout.tokenId("ID:18"), 18)
            compare(Layout.tokenId("18"), 18)
            compare(Layout.tokenId("not-an-app"), -1)
            compare(Layout.idToken(18), "phone")
            compare(Layout.idToken(9999), "id:9999")
        }

        function test_02_parse_valid_and_defaults() {
            var parsed = Layout.parseConfigText(JSON.stringify({
                schema: 1,
                hidden: ["phone", "bluelink", "hyundai-live",
                         "voice-memo", "notifications", "manual", "unknown"],
                order: [["ev", "map"], ["manual", "notifications", "manual"]]
            }))
            compare(parsed.ok, true)
            compare(parsed.orderPresent, true)
            compare(parsed.hiddenIds.length, 6)
            compare(parsed.hiddenIds.indexOf(18) >= 0, true)
            compare(parsed.hiddenIds.indexOf(20) >= 0, true)
            compare(parsed.hiddenIds.indexOf(29) >= 0, true)
            compare(parsed.hiddenIds.indexOf(22) >= 0, true)
            compare(parsed.hiddenIds.indexOf(37) >= 0, true)
            compare(parsed.hiddenIds.indexOf(36) >= 0, true)
            compare(parsed.orderIds[0], [5, 1])
            compare(parsed.orderIds[1], [36, 37])

            var empty = Layout.parseConfigText("   ")
            compare(empty.ok, true)
            compare(empty.empty, true)
            var noOrder = Layout.parseConfigText('{"schema":1,"hidden":[]}')
            compare(noOrder.ok, true)
            compare(noOrder.orderPresent, false)
        }

        function test_03_parse_errors() {
            var bad = Layout.parseConfigText("{bad")
            compare(bad.ok, false)
            compare(Layout.parseConfigText("[]").ok, false)
            compare(Layout.parseConfigText('{"schema":2}').ok, false)
            compare(Layout.parseConfigText('{"schema":1,"hidden":"phone"}').ok, false)
            compare(Layout.parseConfigText('{"schema":1,"hidden":[]').ok, false)
            compare(Layout.parseConfigText('{"schema":1,"order":[[]]}').ok, false)
            compare(Layout.parseConfigText('{"schema":1,"order":[[],[],[]]}').ok, false)
            compare(Layout.parseConfigText('{"schema":1,"order":[[],{}]}').ok, false)
            var longHidden = []
            for (var i = 0; i < 65; i++)
                longHidden.push("id:" + i)
            compare(Layout.parseConfigText(JSON.stringify({
                schema: 1, hidden: longHidden
            })).ok, false)
        }

        function test_04_merge_and_cells() {
            var catalog = {
                5: { itemID: 5, label: "STR_HOME_EV" },
                1: { itemID: 1, label: "STR_HOME_MAP" },
                18: { itemID: 18, label: "STR_HOME_PHONE" },
                29: { itemID: 29, label: "STR_HOME_HYUNDAI_LIVE" },
                36: { itemID: 36, label: "STR_HOME_MANUAL" }
            }
            var pages = [[18, 5], [36]]
            compare(Layout.mergeCatalogOrder(pages, [18], 0, [5, 18], catalog),
                    [5])
            compare(Layout.mergeCatalogOrder(pages, [], 0, [5, 18], catalog),
                    [18, 5])
            // 5 is listed on page 0; page 1 lists 36 then appends its own live items.
            compare(Layout.mergeCatalogOrder([[], [18, 36]], [], 1, [29, 36],
                                             catalog), [18, 36, 29])
            compare(Layout.mergeCatalogOrder([[], [18, 36]], [], 0, [5, 18],
                                             catalog), [5])
            var placed = Layout.placeInCells([5, 1, 18], [1, 2], 5)
            compare(placed.cells, [5, -1, -1, 1, 18])
            compare(placed.overflow, false)
            var over = Layout.placeInCells([5, 1, 18], [], 2)
            compare(over.cells, [5, 1])
            compare(over.overflow, true)
            compare(Layout.buildConfigText([18], [[5], [36]], true)
                    .indexOf('"phone"') > 0, true)
        }

        function test_05_catalog_filter_and_prune() {
            var catalog = {
                5: { itemID: 5, label: "EV", visible: true, isdummy: false },
                29: { itemID: 29, label: "Live", visible: true, isdummy: false },
                99: { itemID: 99, label: "Hidden", visible: false, isdummy: false },
                1004: { itemID: 1004, label: "Dummy", visible: true, isdummy: true }
            }
            var filtered = Layout.filterCatalog(catalog)
            compare(filtered[5] !== undefined, true)
            compare(filtered[29] !== undefined, true)
            compare(filtered[99] === undefined, true)
            compare(filtered[1004] === undefined, true)
            compare(Layout.mergeCatalogOrder([[99, 1004, 5], []], [], 0,
                                             [5], catalog), [5])
            compare(Layout.mergeCatalogOrder([[29], []], [], 0,
                                             [5, 29], filtered), [29, 5])
            var stale = {
                5: { itemID: 5, defaultPage: 0 },
                29: { itemID: 29, defaultPage: 1 }
            }
            var pruned = Layout.pruneCatalogPage(stale, 0)
            compare(pruned[5] === undefined, true)
            compare(pruned[29] !== undefined, true)
        }

        function test_06_move_selected_rules() {
            var base = [[5, 1, 2], [29, 37, 36]]
            var r1 = Layout.moveSelected(base, 5, 0, 2, 12)
            compare(r1.ok, true)
            compare(r1.pages[0], [1, 2, 5])
            compare(r1.pages[1], [29, 37, 36])
            compare(base[0], [5, 1, 2])
            var r2 = Layout.moveSelected(base, 5, 1, 1, 12)
            compare(r2.ok, true)
            compare(r2.pages[0], [1, 2])
            compare(r2.pages[1], [29, 5, 37, 36])
            var r3 = Layout.moveSelected(base, 36, 1, 0, 12)
            compare(r3.ok, true)
            compare(r3.pages[1], [36, 29, 37])
            var r4 = Layout.moveSelected(base, 5, 1, 0, 3)
            compare(r4.ok, false)
            compare(r4.reason, "no-slot")
            var r5 = Layout.moveSelected(base, 999, 0, 0, 12)
            compare(r5.ok, false)
            compare(r5.reason, "missing")
        }

        function test_07_translations_all_locales() {
            var tags = Strings.localeTags()
            compare(tags.length, 25)
            for (var i = 0; i < tags.length; i++)
                compare(Strings.tagComplete(tags[i]), true, tags[i])
            for (var id = 1; id <= 33; id++) {
                var saved = Strings.tr("saved", id)
                verify(saved.length > 0 && saved !== "saved", "lang " + id)
                verify(Strings.tr("move", id, "EV").indexOf("EV") >= 0,
                       "move lang " + id)
            }
            compare(Strings.tr("saved", 10), "Layout gemt")
            compare(Strings.tr("saved", 3), "Layout saved")
            compare(Strings.tr("fixedTile", 10).length > 0, true)
        }
    }

    TestCase {
        name: "AltUIConfig"
        when: windowShown

        function test_10_apply_text_state() {
            cfgEmpty.applyText('{"schema":1,"hidden":["phone"],"order":[["ev"],[]]}')
            compare(cfgEmpty.present, true)
            compare(cfgEmpty.orderPresent, true)
            compare(cfgEmpty.hiddenIds, [18])
            compare(cfgEmpty.orderIds, [[5], []])
            compare(cfgEmpty.error, "")
            var rev = cfgEmpty.revision
            cfgEmpty.applyText('{"schema":1,"hidden":["phone"],"order":[["ev"],[]]}')
            compare(cfgEmpty.revision, rev)
            cfgEmpty.applyText('{"schema":1,"hidden":["manual"]}')
            compare(cfgEmpty.hiddenIds, [36])
            compare(cfgEmpty.orderPresent, false)
            cfgEmpty.applyText('{bad')
            compare(cfgEmpty.error.length > 0, true)
            compare(cfgEmpty.hiddenIds, [])
            compare(cfgEmpty.orderPresent, false)
            compare(cfgEmpty.present, false)
            cfgEmpty.applyText('')
            compare(cfgEmpty.error, "")
            compare(cfgEmpty.hiddenIds, [])
        }

        function test_11_file_and_sequence_reload() {
            tryVerify(function() { return cfgFile.revision >= 1 && cfgFile.hiddenIds.length === 1 },
                      5000)
            compare(cfgFile.hiddenIds, [18])
            compare(JSON.stringify(cfgFile.orderIds), JSON.stringify([[5, 1], []]))
            compare(cfgFile.orderPresent, true)
            tryVerify(function() { return cfgSeq.hiddenIds.length === 1 }, 5000)
            compare(cfgSeq.hiddenIds, [18])
            cfgSeq.refresh()
            tryVerify(function() { return cfgSeq.hiddenIds.length === 2 }, 5000)
            compare(cfgSeq.hiddenIds, [18, 36])
            cfgSeq.source = "@BASE@/invalid.json"
            tryVerify(function() { return cfgSeq.error.length > 0 }, 5000)
            compare(cfgSeq.hiddenIds, [])
            cfgSeq.source = "@BASE@/empty.json"
            tryVerify(function() { return cfgSeq.error === "" }, 5000)
            compare(cfgSeq.hiddenIds, [])
        }

        function test_12_save_success_and_failure() {
            var result = { called: false, ok: false, code: "" }
            var onSaved = function(ok, code) {
                result = { called: true, ok: ok, code: code }
            }
            cfgWrite.saveFinished.connect(onSaved)
            cfgWrite.saveLayout([18, 22], [[5, 1], [29, 36]], true)
            tryVerify(function() { return result.called }, 5000)
            compare(result.ok, true)
            compare(result.code, "")
            compare(cfgWrite.hiddenIds, [18, 22])
            compare(JSON.stringify(cfgWrite.orderIds), JSON.stringify([[5, 1], [29, 36]]))
            compare(cfgWrite.orderPresent, true)
            cfgWrite.saveFinished.disconnect(onSaved)

            var result2 = { called: false, ok: true, code: "" }
            var onFailed = function(ok, code) {
                result2 = { called: true, ok: ok, code: code }
            }
            cfgFail.saveFinished.connect(onFailed)
            cfgFail.applyText('{"schema":1,"hidden":["manual"]}')
            cfgFail.saveLayout([18], [[5], []], true)
            tryVerify(function() { return result2.called }, 5000)
            compare(result2.ok, false)
            compare(result2.code, "http:503")
            compare(cfgFail.hiddenIds, [36])
            compare(JSON.stringify(cfgFail.orderIds), JSON.stringify([[], []]))
            cfgFail.saveFinished.disconnect(onFailed)
        }

        function test_13_stale_get_cannot_overwrite_save() {
            // A GET that is in flight when a save starts must not apply its
            // stale response afterwards: saveLayout invalidates the GET
            // generation, so the late response fails the sequence check.
            cfgSlow.source = "@BASE@/slow.json"
            var saved = { called: false, ok: false, code: "" }
            var onSaved = function(ok, code) {
                saved = { called: true, ok: ok, code: code }
            }
            cfgSlow.saveFinished.connect(onSaved)
            cfgSlow.saveLayout([36], [[5], [29]], true)
            tryVerify(function() { return saved.called }, 5000)
            compare(saved.ok, true)
            compare(cfgSlow.hiddenIds, [36])
            compare(JSON.stringify(cfgSlow.orderIds), JSON.stringify([[5], [29]]))
            compare(cfgSlow.orderPresent, true)
            var savedText = cfgSlow.lastText
            var savedRevision = cfgSlow.revision

            // Release the delayed GET; its pre-save response must be ignored.
            var released = false
            var xhr = new XMLHttpRequest()
            xhr.onreadystatechange = function() {
                if (xhr.readyState === XMLHttpRequest.DONE)
                    released = true
            }
            xhr.open("GET", "@BASE@/release-slow")
            xhr.send()
            tryVerify(function() { return released }, 5000)
            wait(400)
            compare(cfgSlow.hiddenIds, [36])
            compare(JSON.stringify(cfgSlow.orderIds), JSON.stringify([[5], [29]]))
            compare(cfgSlow.lastText, savedText)
            compare(cfgSlow.revision, savedRevision)
            cfgSlow.saveFinished.disconnect(onSaved)
        }
    }
}
