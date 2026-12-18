// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline Qt 6 test for the Tweaks settings page. It proves the grouped row
// model, the stock touch layer, the slider, the in-page pickers, the confirm
// popup, dependency gating, per-row errors and the close handshake. It does
// not prove vendor Qt 5.4, the manager, the bridge or a car install.
import QtQuick 2.0
import QtTest 1.0
import ScourgeStubs 1.0
import "HomeScreen/scourge-packages/tweaks" as TweaksPage
import "component/scourge-packages/tweaks" as TweaksRows

Item {
    id: testRoot
    width: @WIDTH@
    height: 630

    // Replaced by test_page.sh before the test runs.
    property string base: "@BASE_URL@"
    property string outDir: "@OUT_DIR@"

    Rectangle {
        anchors.fill: parent
        color: "#eef1f2"
    }

    Component { id: pageComponent; TweaksPage.Page {} }
    Component { id: tileComponent; TweaksRows.Tile {} }

    SignalSpy { id: closeSpy; signalName: "closeRequested" }

    TestCase {
        name: "TweaksPage"
        when: windowShown

        function init() {
            AppHomeModel.textUpdate = 0
            AppHomeModel.dayLightSuffix = "#GUI_DAY"
            var xhr = new XMLHttpRequest()
            var done = false
            xhr.onreadystatechange = function() {
                if (xhr.readyState === XMLHttpRequest.DONE) done = true
            }
            xhr.open("GET", base + "/reset")
            xhr.send()
            tryVerify(function() { return done }, 5000)
        }

        function makePage(path, core, bridge) {
            var page = pageComponent.createObject(testRoot, {
                "x": 0,
                "y": 0,
                "registryUrl": base + path,
                "coreUrl": core ? core : base,
                "bridgeUrl": bridge ? bridge : base + "/v1/apply",
                "packagesRoot": base + "/packages"
            })
            verify(page !== null)
            return page
        }

        function fetchState() {
            var xhr = new XMLHttpRequest()
            var done = false
            var data = null
            xhr.onreadystatechange = function() {
                if (xhr.readyState !== XMLHttpRequest.DONE) return
                done = true
                try { data = JSON.parse(xhr.responseText) } catch (e) { data = null }
            }
            xhr.open("GET", base + "/state")
            xhr.send()
            tryVerify(function() { return done }, 5000)
            verify(data !== null)
            return data
        }

        function requestCount() {
            return fetchState().requests.length
        }

        function destroyPage(page) {
            wait(200)
            page.destroy()
        }

        function capture(item, path) {
            var done = false
            item.grabToImage(function(result) {
                done = result.saveToFile(path)
            })
            tryVerify(function() { return done }, 5000)
        }

        function rowFor(page, id) {
            return findChild(page, "tweaksRow-" + id)
        }

        function controlFor(page, id) {
            var row = rowFor(page, id)
            verify(row !== null)
            var loader = findChild(row, "tweaksRowControl")
            verify(loader !== null)
            tryVerify(function() { return loader.item !== null }, 5000)
            return loader
        }

        function scrollToRow(page, row) {
            var list = findChild(page, "tweaksList")
            verify(list !== null)
            var position = row.mapToItem(list, 0, 0)
            var target = list.contentY + position.y - 120
            list.contentY = Math.max(0, Math.min(list.contentHeight - list.height,
                                                 target))
            wait(50)
        }

        // ---- layout and contract -------------------------------------------
        function test_grouped_rows_and_count() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            compare(page.countText, "8 settings · 2 actions")
            compare(page.groups.length, 6)
            compare(page.groups[0].name, "Night mode")
            compare(page.groups[0].controls[0].id, "night-mode.cluster")
            compare(page.groups[0].packagesText, "tweaks-night-mode")
            var groups = ["Night mode", "Display", "Safety", "Clock",
                          "Updates", "Diagnostics"]
            for (var i = 0; i < groups.length; i++) {
                compare(page.groups[i].name, groups[i])
                var header = findChild(page, "tweaksGroup-" + groups[i])
                verify(header !== null)
                verify(header.visible)
            }
            compare(page.groups[0].controls.length, 2)
            compare(page.groups[5].controls.length, 2)
            capture(testRoot, outDir + "/page.png")
            var list = findChild(page, "tweaksList")
            verify(list !== null)
            list.contentY = Math.max(0, list.contentHeight - list.height)
            wait(100)
            capture(testRoot, outDir + "/page-bottom.png")
            destroyPage(page)
        }

        function test_default_on_toggle_flips_off_and_on() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            var loader = controlFor(page, "night-mode.cluster")
            compare(loader.item.value, true)
            compare(loader.item.Accessible.checked, true)
            compare(loader.item.Accessible.role, Accessible.CheckBox)
            // The car QItem is a base without input or beep; the product
            // Toggle must provide both. The stub deliberately cannot.
            verify(findChild(loader.item, "tweaksToggleInput") !== null)
            QML_Handler.lastEvent = -1
            mouseClick(loader.item)
            tryVerify(function() { return page.rowBusy("night-mode.cluster") })
            verify(!loader.enabled)
            compare(QML_Handler.lastEvent, 0)
            tryVerify(function() {
                return page.values["night-mode.cluster"] === false
            }, 5000)
            tryVerify(function() {
                return !page.rowBusy("night-mode.cluster")
            }, 5000)
            compare(loader.item.value, false)
            compare(loader.item.Accessible.checked, false)
            QML_Handler.lastEvent = -1
            mouseClick(loader.item)
            tryVerify(function() {
                return page.values["night-mode.cluster"] === true
            }, 5000)
            tryVerify(function() {
                return !page.rowBusy("night-mode.cluster")
            }, 5000)
            compare(loader.item.value, true)
            compare(QML_Handler.lastEvent, 0)
            destroyPage(page)
        }

        function test_row_grid_does_not_overlap() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            var ids = ["night-mode.cluster", "deep-red.enabled",
                       "disclaimer.timeout", "auto-dst.zone",
                       "ota-block.enabled", "night-mode.release"]
            for (var i = 0; i < ids.length; i++) {
                var row = rowFor(page, ids[i])
                verify(row !== null)
                var title = findChild(row, "tweaksRowTitle")
                var loader = findChild(row, "tweaksRowControl")
                verify(title !== null)
                verify(loader !== null)
                verify(title.width > 0)
                verify(loader.x >= title.x + title.width)
                verify(title.width + title.x <= row.width)
            }
            destroyPage(page)
        }

        function test_descriptor_metadata_is_rendered() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            for (var g = 0; g < page.groups.length; g++) {
                var controls = page.groups[g].controls
                for (var i = 0; i < controls.length; i++) {
                    verify(controls[i].description.length > 0)
                    verify(controls[i].group.length > 0)
                }
            }
            var release = rowFor(page, "night-mode.release")
            var identify = rowFor(page, "night-mode.identify-front")
            compare(release.control.danger, true)
            verify(identify.control.danger === undefined)
            var description = findChild(release, "tweaksRowDescription")
            verify(description.visible)
            verify(description.text.length > 0)
            compare(findChild(identify, "tweaksRowControl").item.label,
                    "Identify")
            compare(findChild(release, "tweaksRowControl").item.label,
                    "Release")
            verify(findChild(release, "tweaksRowState").visible)
            verify(findChild(identify, "tweaksRowState").visible === false)
            destroyPage(page)
        }

        function test_page_background_day_night() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            var background = findChild(page, "tweaksBackground")
            var title = findChild(page, "tweaksTitle")
            verify(background !== null)
            verify(title !== null)
            verify(background.color.r > 0.9)
            var dayText = String(title.color)
            AppHomeModel.dayLightSuffix = "#GUI_NIGHT"
            tryVerify(function() { return background.color.r < 0.1 })
            tryVerify(function() { return String(title.color) !== dayText })
            // Large body text on the night surface: light text, dark ground.
            verify(title.color.r > 0.5)
            verify(background.color.r < 0.1)
            capture(testRoot, outDir + "/page-night.png")
            AppHomeModel.dayLightSuffix = "#GUI_DAY"
            tryVerify(function() { return background.color.r > 0.9 })
            destroyPage(page)
        }

        function test_localized_chrome_reevaluates() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            var close = findChild(page, "tweaksClose")
            var title = findChild(page, "tweaksTitle")
            var count = findChild(page, "tweaksCount")
            compare(close.label, "Close")
            compare(title.text, "Tweaks")
            compare(count.text, "8 settings · 2 actions")
            AppHomeModel.textUpdate = 1
            tryVerify(function() { return close.label === "Schließen" })
            compare(count.text, "8 Einstellungen · 2 Aktionen")
            // Descriptor titles stay package-provided, not page chrome.
            compare(findChild(rowFor(page, "night-mode.cluster"),
                              "tweaksRowTitle").text, "Cluster night mode")
            capture(testRoot, outDir + "/localized.png")
            AppHomeModel.textUpdate = 0
            tryVerify(function() { return close.label === "Close" })
            destroyPage(page)
        }

        function test_confirm_long_copy_clamps() {
            var page = makePage("/registry/tweaks.json?case=longconfirm")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "night-mode.identify-front"))
            mouseClick(controlFor(page, "night-mode.identify-front").item)
            tryVerify(function() { return page.confirmControl !== null })
            wait(100)
            var body = findChild(page, "tweaksConfirmBody")
            var card = findChild(page, "tweaksConfirmCard")
            compare(body.maximumLineCount, 7)
            compare(body.lineCount, 7)
            verify(body.truncated)
            verify(card.height <= 590)
            verify(body.y + body.height <= card.height - 90)
            capture(testRoot, outDir + "/confirm-long.png")
            page.closeConfirm()
            destroyPage(page)
        }

        function test_long_timezone_elides() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "auto-dst.zone"))
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null })
            wait(100)
            mouseClick(findChild(page, "tweaksPickerOption-America"))
            compare(page.pickerLevel, "zone")
            var longName = "America/Argentina/ComodRivadavia_Test_Only_Very_Long_Zone"
            wait(100)
            var option = findChild(page, "tweaksPickerOptionText-" + longName)
            verify(option !== null)
            verify(option.truncated)
            mouseClick(findChild(page, "tweaksPickerOption-" + longName))
            tryVerify(function() { return page.pickerControl === null })
            tryVerify(function() {
                return page.values["auto-dst.zone"] === longName
            }, 5000)
            tryVerify(function() { return !page.rowBusy("auto-dst.zone") }, 5000)
            var value = findChild(controlFor(page, "auto-dst.zone").item,
                                  "tweaksTimezoneValue")
            verify(value !== null)
            verify(value.truncated)
            capture(testRoot, outDir + "/timezone-long.png")
            destroyPage(page)
        }

        function test_unknown_kind_fallback() {
            var page = makePage("/registry/tweaks.json?case=unknown")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            var row = rowFor(page, "fixture.unknown")
            verify(row !== null)
            var fallback = findChild(row, "tweaksRowUnsupported")
            verify(fallback !== null)
            verify(fallback.visible)
            compare(fallback.text, "Unsupported: mystery")
            scrollToRow(page, row)
            capture(testRoot, outDir + "/unknown.png")
            destroyPage(page)
        }

        function test_touch_targets_and_scrollbar() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            var ids = ["night-mode.cluster", "deep-red.enabled",
                       "disclaimer.timeout", "auto-dst.zone",
                       "ota-block.enabled", "night-mode.identify-front"]
            for (var i = 0; i < ids.length; i++) {
                var row = rowFor(page, ids[i])
                verify(row.height >= 108)
                var loader = findChild(row, "tweaksRowControl")
                verify(loader.height >= 54)
                verify(loader.y >= 0)
            }
            compare(findChild(page, "tweaksClose").height, 78)
            verify(findChild(page, "tweaksScrollBar").visible)
            destroyPage(page)
        }

        function test_tile_label_below_icon_and_day_night() {
            var tile = tileComponent.createObject(testRoot, {"x": 0, "y": 0})
            verify(tile !== null)
            var icon = findChild(tile, "tweaksTileIcon")
            var label = findChild(tile, "tweaksTileLabel")
            verify(icon !== null)
            verify(label !== null)
            verify(label.y >= icon.y + icon.height)
            verify(String(icon.source).indexOf("tweaks_icon_d.png") >= 0)
            AppHomeModel.dayLightSuffix = "#GUI_NIGHT"
            tryVerify(function() {
                return String(icon.source).indexOf("tweaks_icon_n.png") >= 0
            }, 2000)
            AppHomeModel.dayLightSuffix = "#GUI_DAY"
            compare(tile.Accessible.name, "Tweaks")
            compare(tile.Accessible.role, Accessible.Button)
            capture(tile, outDir + "/tile.png")
            tile.destroy()
        }

        function test_slider_steps_seconds_and_click() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            var row = rowFor(page, "disclaimer.timeout")
            scrollToRow(page, row)
            var loader = controlFor(page, "disclaimer.timeout")
            compare(loader.item.value, 2000)
            var label = findChild(loader.item, "tweaksSliderLabel")
            compare(label.text, "2.0 s")
            compare(loader.item.snapValue(2123), 2000)
            compare(loader.item.snapValue(2249), 2250)
            compare(loader.item.snapValue(500), 1000)
            mouseClick(findChild(loader.item, "tweaksSliderPlus"))
            tryVerify(function() {
                return page.values["disclaimer.timeout"] === 2250
            }, 5000)
            tryVerify(function() {
                return !page.rowBusy("disclaimer.timeout")
            }, 5000)
            compare(label.text, "2.3 s")
            mouseClick(findChild(loader.item, "tweaksSliderMinus"))
            tryVerify(function() {
                return page.values["disclaimer.timeout"] === 2000
            }, 5000)
            compare(label.text, "2.0 s")
            var track = findChild(loader.item, "tweaksSliderTrack")
            verify(track !== null)
            tryVerify(function() {
                return !page.rowBusy("disclaimer.timeout")
            }, 5000)
            mouseClick(track, track.width * 0.6, track.height / 2)
            tryVerify(function() {
                return page.values["disclaimer.timeout"] === 6500
            }, 5000)
            compare(label.text, "6.5 s")
            tryVerify(function() {
                return !page.rowBusy("disclaimer.timeout")
            }, 5000)
            capture(testRoot, outDir + "/slider.png")
            destroyPage(page)
        }

        function test_slider_real_drag_and_beep() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            var row = rowFor(page, "disclaimer.timeout")
            scrollToRow(page, row)
            var loader = controlFor(page, "disclaimer.timeout")
            var track = findChild(loader.item, "tweaksSliderTrack")
            verify(track !== null)
            QML_Handler.lastEvent = -1
            mousePress(track, track.width * 0.2, track.height / 2,
                       Qt.LeftButton, Qt.NoModifier, 20)
            mouseMove(track, track.width * 0.6, track.height / 2, 20,
                      Qt.LeftButton)
            mouseRelease(track, track.width * 0.6, track.height / 2,
                         Qt.LeftButton, Qt.NoModifier, 20)
            tryVerify(function() {
                return page.values["disclaimer.timeout"] === 6500
            }, 5000)
            compare(QML_Handler.lastEvent, 0) // EVT_HOME_SOUND_BEEP_PLAY
            tryVerify(function() {
                return !page.rowBusy("disclaimer.timeout")
            }, 5000)
            compare(findChild(loader.item, "tweaksSliderLabel").text, "6.5 s")
            capture(testRoot, outDir + "/drag.png")
            destroyPage(page)
        }

        function test_timer_stops_when_hidden() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            var timer = findChild(page, "tweaksPollTimer")
            verify(timer !== null)
            verify(timer.running)
            page.visible = false
            tryVerify(function() { return !timer.running }, 2000)
            page.visible = true
            tryVerify(function() { return timer.running }, 2000)
            destroyPage(page)
        }

        function test_scrollbar_hidden_without_overflow() {
            var page = makePage("/registry/tweaks.json?case=short")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            var scrollBar = findChild(page, "tweaksScrollBar")
            verify(scrollBar !== null)
            verify(!scrollBar.visible)
            capture(testRoot, outDir + "/short.png")
            destroyPage(page)
        }

        function test_multipackage_group_keeps_ids() {
            var page = makePage("/registry/tweaks.json?case=multipkg")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            compare(page.groups[0].name, "Night mode")
            verify(page.groups[0].packagesText.indexOf("tweaks-night-mode") >= 0)
            verify(page.groups[0].packagesText.indexOf("tweaks-fixture") >= 0)
            verify(page.groups[0].packagesText.indexOf("·") >= 0)
            var header = findChild(page, "tweaksGroupPackages-Night mode")
            verify(header !== null)
            verify(header.text.indexOf("tweaks-night-mode") >= 0)
            capture(testRoot, outDir + "/multipkg.png")
            destroyPage(page)
        }

        function test_disclaimer_dependency_pair() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "disclaimer.enabled"))
            var parent = controlFor(page, "disclaimer.enabled")
            mouseClick(parent.item)
            tryVerify(function() {
                return page.values["disclaimer.enabled"] === false
            }, 5000)
            tryVerify(function() {
                return !page.rowBusy("disclaimer.enabled")
            }, 5000)
            var row = rowFor(page, "disclaimer.timeout")
            compare(row.hint, "Enable auto-accept first.")
            verify(!row.available)
            verify(!findChild(row, "tweaksRowControl").enabled)
            compare(findChild(row, "tweaksRowState").text,
                    "Enable auto-accept first.")
            scrollToRow(page, row)
            capture(testRoot, outDir + "/dependency-disclaimer.png")
            mouseClick(parent.item)
            tryVerify(function() { return row.available }, 5000)
            destroyPage(page)
        }

        function test_service_lock_blocks_writes() {
            var page = makePage("/registry/tweaks.json", "http://127.0.0.1:1")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.serviceUnavailable }, 8000)
            var before = requestCount()
            page.applyValue("night-mode.cluster", false)
            page.runAction("night-mode.identify-front")
            wait(200)
            compare(requestCount(), before)
            verify(page.bannerText.indexOf("unavailable") >= 0)
            verify(!findChild(rowFor(page, "night-mode.cluster"),
                              "tweaksRowControl").enabled)
            capture(testRoot, outDir + "/service-locked.png")
            destroyPage(page)
        }

        function test_action_only_page_reports_state_gap() {
            var page = makePage("/registry/tweaks.json?case=actionsonly")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            compare(page.stateRevision, "")
            var before = requestCount()
            page.runAction("night-mode.identify-front")
            wait(100)
            compare(requestCount(), before)
            verify(page.bannerText.indexOf("actions are locked") >= 0)
            capture(testRoot, outDir + "/actions-only.png")
            destroyPage(page)
        }

        // ---- pickers -------------------------------------------------------
        function test_timezone_picker_region_then_zone() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "auto-dst.zone"))
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null }, 3000)
            wait(100)
            compare(page.pickerLevel, "region")
            verify(findChild(page, "tweaksPicker").visible)
            verify(findChild(page, "tweaksPickerOption-Europe") !== null)
            verify(findChild(page, "tweaksPickerOption-UTC") !== null)
            mouseClick(findChild(page, "tweaksPickerOption-Europe"))
            compare(page.pickerLevel, "zone")
            wait(100)
            compare(page.pickerOptions.length, 2)
            compare(page.values["auto-dst.zone"], "Europe/Amsterdam")
            verify(findChild(page, "tweaksPickerOption-Europe/Amsterdam") !== null)
            verify(findChild(page, "tweaksPickerOption-Europe/Dublin") !== null)
            capture(testRoot, outDir + "/picker.png")
            mouseClick(findChild(page, "tweaksPickerOption-Europe/Dublin"))
            tryVerify(function() { return page.pickerControl === null })
            tryVerify(function() {
                return page.values["auto-dst.zone"] === "Europe/Dublin"
            }, 5000)
            tryVerify(function() { return !page.rowBusy("auto-dst.zone") })
            destroyPage(page)
        }

        function test_timezone_picker_cancel_keeps_value() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "auto-dst.zone"))
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null })
            wait(100)
            mouseClick(findChild(page, "tweaksPickerOption-Europe"))
            compare(page.pickerLevel, "zone")
            wait(100)
            mouseClick(findChild(page, "tweaksPickerBack"))
            compare(page.pickerLevel, "region")
            mouseClick(findChild(page, "tweaksPickerCancel"))
            tryVerify(function() { return page.pickerControl === null })
            compare(page.values["auto-dst.zone"], "Europe/Amsterdam")
            compare(fetchState().requests.length, 0)
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null })
            mouseClick(findChild(page, "tweaksPicker"), 10, 10)
            tryVerify(function() { return page.pickerControl === null })
            destroyPage(page)
        }

        function test_select_picker() {
            var page = makePage("/registry/tweaks.json?case=select")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            compare(page.countText, "9 settings · 2 actions")
            scrollToRow(page, rowFor(page, "fixture.select"))
            mouseClick(controlFor(page, "fixture.select").item)
            tryVerify(function() { return page.pickerControl !== null })
            wait(100)
            compare(page.pickerLevel, "options")
            compare(page.pickerOptions.length, 2)
            verify(page.pickerIsSelected("a"))
            mouseClick(findChild(page, "tweaksPickerOption-b"))
            tryVerify(function() { return page.pickerControl === null })
            tryVerify(function() {
                return page.values["fixture.select"] === "b"
            }, 5000)
            destroyPage(page)
        }

        function test_picker_scrolls_selected_zone() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            page.setLocalValue("auto-dst.zone", "Test/Zone19")
            scrollToRow(page, rowFor(page, "auto-dst.zone"))
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null })
            wait(100)
            mouseClick(findChild(page, "tweaksPickerOption-Test"))
            compare(page.pickerLevel, "zone")
            var pickerList = findChild(page, "tweaksPickerList")
            tryVerify(function() { return pickerList.contentY > 0 }, 3000)
            var selected = findChild(page,
                "tweaksPickerOptionText-Test/Zone19")
            var first = findChild(page,
                "tweaksPickerOptionText-Test/Zone00")
            verify(selected !== null)
            verify(first !== null)
            compare(selected.x, 70)
            compare(first.x, 70)
            var mapped = selected.mapToItem(pickerList, 0, 0)
            verify(mapped.y >= -1)
            verify(mapped.y + selected.height <= pickerList.height + 1)
            capture(testRoot, outDir + "/picker-scroll.png")
            page.closePicker()
            destroyPage(page)
        }

        // ---- action confirmation -------------------------------------------
        function test_action_confirm_body_and_ok() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "night-mode.identify-front"))
            mouseClick(controlFor(page, "night-mode.identify-front").item)
            tryVerify(function() { return page.confirmControl !== null })
            var body = findChild(page, "tweaksConfirmBody")
            compare(body.text, "Tint the front display for 3 seconds?")
            verify(findChild(page, "tweaksConfirmWarning").visible === false)
            capture(testRoot, outDir + "/confirm.png")
            page.registryUrl = base + "/registry/tweaks.json?case=revision2"
            page.refresh()
            tryVerify(function() {
                return page.registryRevision === "fixture-registry-2"
            }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            verify(page.confirmControl !== null)
            compare(page.confirmControl.id, "night-mode.identify-front")
            mouseClick(findChild(page, "tweaksConfirmOk"))
            tryVerify(function() { return page.confirmControl === null })
            tryVerify(function() {
                return !page.rowBusy("night-mode.identify-front")
            }, 5000)
            tryVerify(function() { return requestCount() > 0 }, 5000)
            var requests = fetchState().requests
            compare(requests[requests.length - 1].run, true)
            destroyPage(page)
        }

        function test_action_confirm_cancel_and_danger() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            compare(fetchState().requests.length, 0)
            scrollToRow(page, rowFor(page, "night-mode.release"))
            mouseClick(controlFor(page, "night-mode.release").item)
            tryVerify(function() { return page.confirmControl !== null })
            verify(findChild(page, "tweaksConfirmWarning").visible)
            compare(findChild(page, "tweaksConfirmBody").text,
                    "Release front and cluster overrides?")
            capture(testRoot, outDir + "/confirm-danger.png")
            mouseClick(findChild(page, "tweaksConfirmCancel"))
            tryVerify(function() { return page.confirmControl === null })
            compare(fetchState().requests.length, 0)
            destroyPage(page)
        }

        // ---- dependency gating ---------------------------------------------
        function test_dependency_gating() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "auto-dst.enabled"))
            var parent = controlFor(page, "auto-dst.enabled")
            mouseClick(parent.item)
            tryVerify(function() {
                return page.values["auto-dst.enabled"] === false
            }, 5000)
            tryVerify(function() {
                return !page.rowBusy("auto-dst.enabled")
            }, 5000)
            var row = rowFor(page, "auto-dst.zone")
            compare(row.hint, "Enable Automatic DST first.")
            verify(!row.available)
            var loader = findChild(row, "tweaksRowControl")
            verify(!loader.enabled)
            var stateLine = findChild(row, "tweaksRowState")
            verify(stateLine.visible)
            compare(stateLine.text, "Enable Automatic DST first.")
            scrollToRow(page, row)
            capture(testRoot, outDir + "/dependency.png")
            mouseClick(loader.item)
            wait(100)
            verify(page.pickerControl === null)
            mouseClick(parent.item)
            tryVerify(function() {
                return page.values["auto-dst.enabled"] === true
            }, 5000)
            tryVerify(function() { return row.available }, 5000)
            destroyPage(page)
        }

        // ---- overlay lifecycle ---------------------------------------------
        function test_picker_closes_on_foreground_loss() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "auto-dst.zone"))
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null })
            AppHomeModel.isAtOtherApp = true
            tryVerify(function() { return page.pickerControl === null })
            AppHomeModel.isAtOtherApp = false
            page.pageHost = {"requested": true}
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null })
            page.pageHost = {"requested": false}
            tryVerify(function() { return page.pickerControl === null })
            destroyPage(page)
        }

        function test_picker_survives_registry_refresh() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "auto-dst.zone"))
            mouseClick(controlFor(page, "auto-dst.zone").item)
            tryVerify(function() { return page.pickerControl !== null })
            page.registryUrl = base + "/registry/tweaks.json?case=revision2"
            page.refresh()
            wait(700)
            verify(page.pickerControl !== null)
            compare(page.pickerControl.id, "auto-dst.zone")
            compare(page.registryRevision, "fixture-registry-2")
            page.closePicker()
            destroyPage(page)
        }

        function test_confirm_survives_registry_refresh() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            scrollToRow(page, rowFor(page, "night-mode.release"))
            mouseClick(controlFor(page, "night-mode.release").item)
            tryVerify(function() { return page.confirmControl !== null })
            page.registryUrl = base + "/registry/tweaks.json?case=revision2"
            page.refresh()
            wait(700)
            verify(page.confirmControl !== null)
            compare(page.confirmControl.id, "night-mode.release")
            compare(page.registryRevision, "fixture-registry-2")
            verify(findChild(page, "tweaksConfirmWarning").visible)
            mouseClick(findChild(page, "tweaksConfirmCancel"))
            tryVerify(function() { return page.confirmControl === null })
            destroyPage(page)
        }

        // ---- per-row failures ----------------------------------------------
        function test_row_error_and_retry() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            page.bridgeUrl = base + "/v1/apply-fail"
            mouseClick(controlFor(page, "night-mode.cluster").item)
            tryVerify(function() {
                return !page.rowBusy("night-mode.cluster")
            }, 5000)
            var row = rowFor(page, "night-mode.cluster")
            verify(row.rowError.length > 0)
            // A 5xx is a final response: it must be relayed as HTTP 503 and
            // must not trigger the status-0 GET fallback (which would be 404).
            verify(row.rowError.indexOf("HTTP 503") >= 0)
            // Immediate rollback: the value is back before any read returns.
            compare(page.values["night-mode.cluster"], true)
            var stateLine = findChild(row, "tweaksRowState")
            verify(stateLine.visible)
            compare(stateLine.text, row.rowError)
            var banner = findChild(page, "tweaksBanner")
            verify(banner.visible)
            verify(banner.text.indexOf("Could not apply") === 0)
            var retry = findChild(page, "tweaksRetry")
            verify(retry.visible)
            capture(testRoot, outDir + "/row-error.png")
            page.bridgeUrl = base + "/v1/apply"
            mouseClick(retry)
            tryVerify(function() {
                return !page.rowBusy("night-mode.cluster")
            }, 5000)
            tryVerify(function() {
                return page.values["night-mode.cluster"] === false
            }, 5000)
            tryVerify(function() { return row.rowError === "" }, 3000)
            verify(!retry.visible)
            destroyPage(page)
        }

        function test_status_zero_value_post_falls_back_to_get() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            // The fixture's core read revision and manager registry revision
            // are deliberately different; the bridge must send the registry.
            compare(page.stateRevision, "core-rev-1")
            compare(page.registryRevision, "fixture-registry-1")
            // The drop endpoint closes the POST without an HTTP response, so
            // Qt reports XHR status 0; the value apply must retry as GET.
            page.bridgeUrl = base + "/v1/apply-drop"
            page.applyValue("night-mode.cluster", false)
            tryVerify(function() {
                return !page.rowBusy("night-mode.cluster")
            }, 6000)
            tryVerify(function() {
                return page.values["night-mode.cluster"] === false
            }, 5000)
            compare(page.rowErrorFor("night-mode.cluster"), "")
            var state = fetchState()
            var dropped = 0
            var applied = 0
            for (var i = 0; i < state.requests.length; i++) {
                var request = state.requests[i]
                if (request.method === "POST" &&
                        request.path === "/v1/apply-drop")
                    dropped++
                if (request.method === "GET" &&
                        request.id === "night-mode.cluster") {
                    applied++
                    compare(request.state_revision, "fixture-registry-1")
                }
            }
            compare(dropped, 1)
            compare(applied, 1)
            // The bridge response advances the registry generation but never
            // overwrites the core's own read counter.
            compare(page.stateRevision, "core-rev-1")
            compare(page.registryRevision, "fixture-registry-2")
            destroyPage(page)
        }

        function test_status_zero_action_is_not_replayed() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            page.bridgeUrl = base + "/v1/apply-drop"
            page.runAction("night-mode.identify-front")
            tryVerify(function() {
                return !page.rowBusy("night-mode.identify-front")
            }, 6000)
            var error = page.rowErrorFor("night-mode.identify-front")
            verify(error.indexOf("HTTP 0") >= 0)
            var state = fetchState()
            var dropped = 0
            var gets = 0
            for (var j = 0; j < state.requests.length; j++) {
                var request = state.requests[j]
                if (request.method === "POST" &&
                        request.path === "/v1/apply-drop")
                    dropped++
                if (request.method === "GET")
                    gets++
            }
            compare(dropped, 1)
            compare(gets, 0)
            destroyPage(page)
        }

        function test_two_row_retry_replays_each_failure() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            page.bridgeUrl = base + "/v1/apply-fail"
            scrollToRow(page, rowFor(page, "night-mode.cluster"))
            mouseClick(controlFor(page, "night-mode.cluster").item)
            tryVerify(function() {
                return page.rowErrorFor("night-mode.cluster").length > 0
            }, 5000)
            scrollToRow(page, rowFor(page, "night-mode.projection"))
            mouseClick(controlFor(page, "night-mode.projection").item)
            tryVerify(function() {
                return page.rowErrorFor("night-mode.projection").length > 0
            }, 5000)
            var retry = findChild(page, "tweaksRetry")
            verify(retry.visible)
            page.bridgeUrl = base + "/v1/apply"
            mouseClick(retry)
            tryVerify(function() {
                return !page.rowBusy("night-mode.cluster")
            }, 5000)
            tryVerify(function() {
                return page.rowErrorFor("night-mode.cluster") === ""
            }, 3000)
            tryVerify(function() { return retry.visible }, 3000)
            mouseClick(retry)
            tryVerify(function() {
                return !page.rowBusy("night-mode.projection")
            }, 5000)
            tryVerify(function() {
                return page.rowErrorFor("night-mode.projection") === ""
            }, 3000)
            tryVerify(function() { return !retry.visible }, 3000)
            var requests = fetchState().requests
            verify(requests.length >= 2)
            var ids = [requests[requests.length - 2].id,
                       requests[requests.length - 1].id]
            verify(ids.indexOf("night-mode.cluster") >= 0)
            verify(ids.indexOf("night-mode.projection") >= 0)
            destroyPage(page)
        }

        function test_delayed_read_rollback_restores_default() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            // Simulate "no previous value was loaded": the fallback must be
            // restored, not an undefined map entry.
            page.values = ({})
            page.coreUrl = base + "/slow"
            page.bridgeUrl = base + "/v1/apply-fail"
            page.applyValue("night-mode.cluster", false)
            tryVerify(function() {
                return page.rowErrorFor("night-mode.cluster").length > 0
            }, 5000)
            compare(page.values["night-mode.cluster"], true)
            compare(findChild(rowFor(page, "night-mode.cluster"),
                              "tweaksRowControl").item.value, true)
            wait(1200) // let the deliberately slow read finish
            destroyPage(page)
        }

        // ---- page states ---------------------------------------------------
        function test_loading_state() {
            var page = makePage("/registry/tweaks.json?case=slow")
            compare(page.registryState, "loading")
            var state = findChild(page, "tweaksState")
            verify(state.visible)
            compare(state.text, "Loading tweaks…")
            capture(testRoot, outDir + "/loading.png")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            destroyPage(page)
        }

        function test_empty_registry() {
            var page = makePage("/registry/tweaks.json?case=empty")
            tryVerify(function() { return page.registryState === "empty" }, 5000)
            compare(page.countText, "")
            var state = findChild(page, "tweaksState")
            verify(state.visible)
            compare(state.text, "No tweak packages installed")
            verify(findChild(page, "tweaksRow-night-mode.cluster") === null)
            capture(testRoot, outDir + "/empty.png")
            destroyPage(page)
        }

        function test_registry_error_banner() {
            var page = makePage("/registry/tweaks.json?case=missing")
            tryVerify(function() { return page.registryState === "error" }, 5000)
            var banner = findChild(page, "tweaksBanner")
            verify(banner.visible)
            compare(banner.text, "No Tweaks registry available.")
            verify(page.bannerError)
            capture(testRoot, outDir + "/error.png")
            destroyPage(page)
        }

        function test_service_unavailable_banner() {
            var page = makePage("/registry/tweaks.json", "http://127.0.0.1:1")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.serviceUnavailable }, 8000)
            var banner = findChild(page, "tweaksBanner")
            verify(banner.visible)
            compare(banner.text,
                    "Tweaks service unavailable — changes are locked.")
            capture(testRoot, outDir + "/unavailable.png")
            destroyPage(page)
        }

        function test_close_button_requests_close() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            closeSpy.target = page
            closeSpy.clear()
            mouseClick(findChild(page, "tweaksClose"))
            compare(closeSpy.count, 1)
            destroyPage(page)
        }

        function test_same_revision_keeps_the_row_model() {
            var page = makePage("/registry/tweaks.json")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            var before = page.controls
            page.refresh()
            wait(800)
            verify(page.controls === before)
            destroyPage(page)
        }

        function test_dlt_dynamic_options_and_metadata() {
            var page = makePage("/registry/tweaks.json?case=dlt")
            tryVerify(function() { return page.registryState === "ok" }, 5000)
            tryVerify(function() { return page.stateRevision !== "" }, 5000)
            compare(page.countText, "2 settings")
            compare(page.dynamicOptions["dlt.context"].length, 2)
            var contextRow = rowFor(page, "dlt.context")
            verify(contextRow !== null)
            verify(contextRow.height > 108)
            var meta = findChild(contextRow, "tweaksRowMeta")
            verify(meta !== null)
            verify(meta.visible)
            verify(meta.text.indexOf("Context of main dlt system manager") >= 0)
            verify(meta.text.indexOf("Level: Warning (3)") >= 0)
            verify(meta.text.indexOf("Log footprint:") >= 0)
            scrollToRow(page, contextRow)
            var contextValue = findChild(controlFor(page, "dlt.context").item,
                                         "tweaksSelectValue")
            verify(contextValue !== null)
            verify(contextValue.text.indexOf("Context of main dlt system manager") >= 0)
            mouseClick(controlFor(page, "dlt.context").item)
            tryVerify(function() { return page.pickerControl !== null }, 3000)
            wait(100)
            compare(page.pickerLevel, "options")
            compare(page.pickerOptions.length, 2)
            verify(findChild(page, "tweaksPickerOptionText-SYS:AP2") !== null)
            capture(testRoot, outDir + "/dlt-context.png")
            mouseClick(findChild(page, "tweaksPickerOption-SYS:AP2"))
            tryVerify(function() { return page.pickerControl === null })
            tryVerify(function() {
                return page.values["dlt.context"] === "SYS:AP2"
            }, 5000)
            tryVerify(function() {
                return !page.rowBusy("dlt.context")
            }, 5000)
            // The page refreshes both DLT controls after a successful apply:
            // the level follows the newly selected context and metadata updates.
            tryVerify(function() { return page.values["dlt.level"] === 5 }, 5000)
            tryVerify(function() {
                return rowFor(page, "dlt.context").control !== null
                       && page.metaFor("dlt.context").indexOf("Secondary context") >= 0
                       && findChild(controlFor(page, "dlt.context").item,
                                    "tweaksSelectValue").text
                          .indexOf("Secondary context") >= 0
            }, 5000)
            scrollToRow(page, rowFor(page, "dlt.level"))
            mouseClick(controlFor(page, "dlt.level").item)
            tryVerify(function() { return page.pickerControl !== null }, 3000)
            wait(100)
            compare(page.pickerOptions.length, 7)
            // The picker scrolled to the selected level (5); bring row 2 back.
            findChild(page, "tweaksPickerList").contentY = 0
            wait(50)
            mouseClick(findChild(page, "tweaksPickerOption-2"))
            tryVerify(function() { return page.pickerControl === null })
            tryVerify(function() {
                return page.values["dlt.level"] === 2
            }, 5000)
            tryVerify(function() {
                return !page.rowBusy("dlt.level")
            }, 5000)
            var requests = fetchState().requests
            verify(requests.length >= 2)
            destroyPage(page)
        }
    }
}
