// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import QtTest 1.0

Item {
    id: testRoot
    width: 1920
    height: 630

    ConnectPage {
        id: page
        anchors.fill: parent
        actions: [
            { id: "a1", label: "CarPlay", icon: "C", available: true, status: "Ready", source: "test", updated: "now" },
            { id: "a2", label: "Bluetooth", available: false }
        ]
    }

    Page {
        id: adapterPage
        width: 1280
        height: 630
        actions: [{ id: "p1", label: "Profile", available: true, status: "OK" }]
    }

    Tile {
        id: tile
        width: 306
        height: 249
    }

    SignalSpy { id: refreshSpy; target: page; signalName: "refreshRequested" }
    SignalSpy { id: adapterRefreshSpy; target: adapterPage; signalName: "refreshRequested" }
    SignalSpy { id: tileSpy; target: tile; signalName: "activated" }

    function findByName(item, name) {
        if (item.objectName === name) return item;
        for (var i = 0; i < item.children.length; i++) {
            var found = findByName(item.children[i], name);
            if (found) return found;
        }
        return null;
    }

    function findAllByProperty(item, prop, out) {
        if (item[prop] !== undefined) out.push(item);
        for (var i = 0; i < item.children.length; i++)
            findAllByProperty(item.children[i], prop, out);
    }

    function allTexts(item) {
        var out = [];
        findAllByProperty(item, "textFormat", out);
        return out;
    }

    TestCase {
        name: "ConnectPage"
        when: windowShown

        function test_geometry_technical_toggle() {
            compare(page.width, 1920);
            compare(page.height, 630);
            var grid = findByName(page, "tiles");
            verify(grid !== null);
            compare(grid.width, 1920 - 40);
            verify(grid.height > 0);
            var normalH = grid.height;
            page.technical = true;
            verify(grid.height > normalH, "technical mode uses more grid height");
            var overview = findByName(page, "overview");
            compare(overview.visible, false);
            page.technical = false;
            compare(findByName(page, "overview").visible, true);
            compare(grid.height, normalH);
        }

        function test_plain_text_all_text_items() {
            var texts = allTexts(page);
            verify(texts.length >= 6);
            for (var i = 0; i < texts.length; i++)
                compare(texts[i].textFormat, Text.PlainText);
            page.statusText = "<b>markup</b>";
            var statusFound = false;
            var texts2 = allTexts(page);
            for (var j = 0; j < texts2.length; j++) {
                if (texts2[j].text === "<b>markup</b>") {
                    statusFound = true;
                    compare(texts2[j].textFormat, Text.PlainText);
                }
            }
            verify(statusFound);
            page.statusText = "Vehicle status unavailable";
        }

        function test_refresh_signal_and_state() {
            refreshSpy.clear();
            page.refreshing = false;
            var button = findByName(page, "refreshButton");
            verify(button !== null);
            mouseClick(button);
            compare(page.refreshing, true);
            compare(refreshSpy.count, 1);
            mouseClick(button);
            compare(refreshSpy.count, 1);
            page.refreshing = false;
            mouseClick(button);
            compare(refreshSpy.count, 2);
            page.refreshing = false;
        }

        function test_empty_null_and_long_actions() {
            page.actions = [];
            wait(10);
            var grid = findByName(page, "tiles");
            compare(grid.count, 0);
            page.actions = [null, {}, {
                id: "long",
                label: "A very long action label that should elide inside the tile",
                icon: "C",
                available: true,
                status: "A very long status line that should wrap within the tile and not overflow into a neighbour",
                source: "test-source",
                updated: "2026-12-22T12:00:00"
            }];
            wait(20);
            compare(grid.count, 3);
            var all = [];
            findAllByProperty(page, "textFormat", all);
            var inner = grid.cellWidth - 40;
            for (var i = 0; i < all.length; i++) {
                if (all[i].objectName === "actionStatus"
                        || all[i].objectName === "actionUpdated"
                        || all[i].objectName === "actionId") {
                    verify(all[i].width <= inner + 0.5,
                           "text width fits tile: " + all[i].width + " <= " + inner);
                }
            }
            page.actions = [
                { id: "a1", label: "CarPlay", icon: "C", available: true, status: "Ready", source: "test", updated: "now" },
                { id: "a2", label: "Bluetooth", available: false }
            ];
            page.technical = false;
            wait(10);
        }

        function test_adapter_page_and_tile_contract() {
            compare(adapterPage.qmlGeneration, 1);
            compare(adapterPage.entry, null);
            compare(adapterPage.pageHost, null);
            compare(adapterPage.refreshing, false);
            adapterPage.refreshing = true;
            compare(adapterPage.refreshing, true);
            adapterPage.refreshing = false;
            compare(tile.qmlGeneration, 1);
            tile.activated();
            compare(tileSpy.count, 1);
            adapterPage.refreshRequested();
            compare(adapterRefreshSpy.count, 1);
        }

        function test_narrow_width_budget() {
            testRoot.width = 1280;
            wait(10);
            var grid = findByName(page, "tiles");
            compare(page.width, 1280);
            compare(grid.width, 1240);
            verify(grid.height > 0);
            compare(grid.cellWidth, 310);
            testRoot.width = 1920;
            wait(10);
        }
    }
}
