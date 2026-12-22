// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 6.0
import QtTest 1.0
import "component/scourge-altui"
import "component/scourge-altui/AltUILayout.js" as AltUILayout

Item {
    id: testRoot
    width: 1920
    height: 720
    property var catalog: ({})

    ListModel { id: page0 }
    ListModel { id: page1 }

    AltUIGrid {
        id: grid
        pageModel: null
        pageIndex: 0
        cellWidth: 306
        cellHeight: 249
        nbrItemsPerPage: 12
        oemCatalog: testRoot.catalog
    }

    TestCase {
        name: "AltUIGrid"
        when: windowShown

        function entry(itemID, visible, isdummy) {
            return {
                itemID: itemID,
                label: "STR_HOME_" + itemID,
                iconN: "n", iconP: "p", iconF: "f", iconD: "d",
                tonedown: false,
                isdummy: isdummy === true,
                visible: visible !== false,
                visibleForEdit: true
            }
        }

        function installModels() {
            testRoot.catalog = ({})
            grid.hiddenOemIds = []
            grid.orderIds = [[], []]
            grid.orderPresent = false
            grid.editMode = false
            grid.editIds = []
            grid.selectedId = -1
            grid.reservedCells = []
            page0.clear()
            page1.clear()
            var rows = [
                entry(5, true, false),
                entry(1, true, false),
                entry(2, true, false),
                entry(18, true, false),
                entry(19, true, false),
                entry(22, true, false),
                entry(7, true, true),      // dummy: never render
                entry(4, false, false),    // invisible: never render
                entry(401, true, false),
                entry(33, true, false),
                entry(20, true, false),
                entry(24, true, false)
            ]
            for (var i = 0; i < rows.length; i++)
                page0.append(rows[i])
            page1.append(entry(29, true, false))
            page1.append(entry(37, true, false))
            page1.append(entry(36, true, false))
            grid.pageModel = null
            grid.pageModel = page0
        }

        function entriesReady(count) {
            return grid.built && grid.entries().length === count
        }

        function test_01_default_hidden_and_usability() {
            installModels()
            tryVerify(function() {
                return entriesReady(12) && grid.entries()[0].itemID === 5
            }, 5000)
            var e = grid.entries()
            compare(e[0].kind, "oem")
            compare(e[0].itemID, 5)
            compare(e[6].kind, "empty")
            compare(e[7].kind, "empty")
            compare(e[11].itemID, 24)
            compare(JSON.stringify(grid.visibleDefaultIds()),
                    JSON.stringify([5, 1, 2, 18, 19, 22, 401, 33, 20, 24]))

            grid.hiddenOemIds = [18, 22]
            tryVerify(function() { return grid.built && grid.entries()[3].kind === "empty" }, 5000)
            e = grid.entries()
            compare(e[5].kind, "empty")
            compare(e.length, 12)
            verify(grid.visibleDefaultIds().indexOf(18) < 0)
            verify(grid.visibleDefaultIds().indexOf(22) < 0)
        }

        function test_02_reserved_cells() {
            installModels()
            tryVerify(function() { return entriesReady(12) }, 5000)
            grid.reservedCells = [1, 11]
            tryVerify(function() { return grid.built && grid.entries()[1].kind === "reserved" }, 5000)
            var e = grid.entries()
            compare(e[1].kind, "reserved")
            compare(e[11].kind, "reserved")
            compare(e[0].itemID, 5)
            compare(e[2].itemID, 2)
        }

        function test_03_order_filter_cross_page_and_overflow() {
            installModels()
            tryVerify(function() { return entriesReady(12) }, 5000)
            grid.hiddenOemIds = [22]
            testRoot.catalog = ({
                29: entry(29, true, false),
                99: entry(99, false, false),
                1004: entry(1004, true, true)
            })
            grid.orderIds = [[24, 5, 29, 99, 1004], [37, 36]]
            grid.orderPresent = true
            tryVerify(function() {
                return grid.built && grid.entries()[0].itemID === 24
                       && grid.entries().length === 12
            }, 5000)
            var e = grid.entries()
            compare(e[0].itemID, 24)
            compare(e[1].itemID, 5)
            compare(e[2].itemID, 29)
            compare(e[3].itemID, 1)
            var ids = []
            var sawDummy = false
            var sawHidden = false
            for (var i = 0; i < e.length; i++) {
                if (e[i].kind === "oem") {
                    ids.push(e[i].itemID)
                    if (e[i].itemID === 99)
                        sawHidden = true
                    if (e[i].itemID === 1004)
                        sawDummy = true
                }
            }
            verify(ids.indexOf(22) < 0)
            verify(!sawHidden)
            verify(!sawDummy)
            compare(ids.length, 10) // 24,5,29 + 1,2,18,19,401,33,20
            compare(JSON.stringify(grid.displayedVisibleIds()),
                    JSON.stringify([24, 5, 29, 1, 2, 18, 19, 401, 33, 20]))

            // Overflow falls back to the stock layout and stays visibly marked.
            grid.reservedCells = [0, 1, 2, 3]
            tryVerify(function() { return grid.built && grid.overflowed === true }, 5000)
            compare(grid.entries()[0].kind, "reserved")
            verify(grid.entries()[3].kind === "reserved")
        }

        function test_04_edit_draft_cells_and_slots() {
            installModels()
            tryVerify(function() { return entriesReady(12) }, 5000)
            grid.editMode = true
            grid.editIds = [24, 5, 18]
            grid.reservedCells = [1]
            tryVerify(function() {
                return grid.built && grid.entries()[2].itemID === 5
            }, 5000)
            var e = grid.entries()
            compare(e[0].itemID, 24)
            compare(e[1].kind, "reserved")
            compare(e[2].itemID, 5)
            compare(e[2].slotIndex, 1)
            compare(e[3].itemID, 18)
            compare(e[3].slotIndex, 2)
            compare(e[4].kind, "empty")
            compare(e[4].slotIndex, 3)
            compare(JSON.stringify(grid.displayedVisibleIds()),
                    JSON.stringify([24, 5, 18]))

            // Every trailing blank cell owns a distinct slot index, so an
            // empty-cell tap maps to a unique insertion position.
            var empties = []
            for (var i = 4; i < e.length; i++) {
                if (e[i].kind === "empty")
                    empties.push(e[i])
            }
            compare(empties.length, 8)
            var seenSlots = {}
            for (var j = 0; j < empties.length; j++) {
                verify(empties[j].slotIndex >= 0)
                verify(seenSlots[empties[j].slotIndex] === undefined,
                       "duplicate empty slotIndex " + empties[j].slotIndex)
                seenSlots[empties[j].slotIndex] = true
            }
            compare(empties[0].slotIndex, 3)
            compare(empties[1].slotIndex, 4)
            compare(empties[empties.length - 1].slotIndex, 10)

            // Reorder through an empty-cell tap: the page passes the cell's
            // slotIndex as the insertion index; the move must succeed and
            // land the selected icon at the end of the draft page (or on the
            // other page for a cross-page move).
            var draft = [[24, 5, 18], []]
            var first = AltUILayout.moveSelected(draft, 24, 0, empties[0].slotIndex, 12)
            compare(first.ok, true)
            compare(first.pages[0], [5, 18, 24])
            compare(first.pages[1], [])
            var last = AltUILayout.moveSelected(draft, 24, 0,
                                                empties[empties.length - 1].slotIndex, 12)
            compare(last.ok, true)
            compare(last.pages[0], [5, 18, 24])
            var cross = AltUILayout.moveSelected(draft, 24, 1, empties[0].slotIndex, 12)
            compare(cross.ok, true)
            compare(cross.pages[0], [5, 18])
            compare(cross.pages[1], [24])
        }
    }
}
