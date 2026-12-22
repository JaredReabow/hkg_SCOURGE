// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import QtTest 1.0
import "HomeScreen/scourge-packages/battery"
import "component/scourge-packages/battery"

Item {
    id: scene
    width: 1920
    height: 720

    Component { id: pageComponent; Page {} }
    Component { id: tileComponent; Tile {} }

    function statusFixture() {
        return {
            state: "idle", precond_raw: 0, batt_min_c: 7, batt_valid: true,
            batt_raw: "", temp_source: "0x2FC b2", soc_pct: 78.5,
            soc_valid: true, ready: true, utility: false, dash: false,
            factory_nav: false, retries: 0, eta_s: 0, message: "",
            park: true, park_known: true, gear: 0, cable: false,
            cable_known: true, charging: false, door_state: 2, door_known: true,
            door_source: "can", door_warn: 0, door_opt: 0, door_busy: false,
            door_message: "", last_tx: "", ver: "test", send_ok: 0, send_fail: 0,
            batt_cond: 0, batt_cond_known: true, gear_raw: "", gear_b3: -1,
            gear_b4: -1, smack: "", smack_expected: "", smack_ok: true,
            smack_send: "", smack_monitor: "", batt_b2: 7, batt_b4: 0,
            batt_age_ms: 0, temp_byte: 2, micom_name: "", micom_path: "",
            dump_state: "idle", dump_message: "", dump_dir: "", home_seq: 0,
            home_source: "none", last_app_key: -1, home_monitor: false,
            stats: {charge_kw: 0, charge_kw_valid: false, ambient_c: 14,
                    ambient_valid: true, heat_w: 1240, heat_w_valid: true,
                    heat_trusted: true, model_version: 4, stats_sessions: 4,
                    stats_samples: 120, stats_state: "ok"}
        }
    }

    function modelFixture() {
        var curve = []
        for (var t = -5; t <= 30; t++) {
            var kw = 60 + (t + 5) * 2.6
            if (t > 21) kw = 122 - (t - 21) * 2.2
            if (t === 7) kw = 92
            if (t === 21) kw = 120
            curve.push([t, Math.round(kw)])
        }
        return {
            soc_pct: 78.5, model_soc_valid: true, model_temp_c: 7,
            charge_model_kw: 97, charge_model_kw_21: 120,
            charge_model_n: 80, charge_model_source: "model",
            charge_model_21_n: 80, charge_model_21_source: "model",
            charge_model_valid: true, model_version: 4, charge_curve: curve,
            eta_21c_s: 660, eta_low_s: 528, eta_high_s: 825,
            eta_source: "model",
            preheat_curve: {
                active: false, available: true, complete: true,
                elapsed_s: 720, start_temp_c: 12, end_temp_c: 21,
                start_soc_pct: 50.0, end_soc_pct: 50.0,
                energy_wh: 360, peak_w: 1800,
                points: [[0, 12, 1800, 15.0], [240, 13, 1800, 15.0],
                         [420, 16, 1800, 15.0], [720, 21, 0, 15.0]]
            },
            charge_live_curve: {
                active: false, available: true, complete: true,
                elapsed_s: 600, start_temp_c: 25, end_temp_c: 27,
                start_soc_pct: 50.0, end_soc_pct: 58.0,
                energy_wh: 14000, peak_kw: 120.0,
                points: [[50.0, 120.0, 0, 25],
                         [54.0, 110.0, 300, 26],
                         [58.0, 96.0, 600, 27]]
            }
        }
    }

    TestCase {
        name: "BatteryAdapterContract"
        when: windowShown

        function test_page_lifecycle_is_idempotent() {
            var page = pageComponent.createObject(scene, {
                "x": 0, "y": 0, "width": 1920, "height": 630
            })
            verify(page !== null)
            compare(page.requested, false)
            compare(page.visible, false)
            page.open()
            compare(page.requested, true)
            compare(page.visible, true)
            page.open()
            compare(page.requested, true)
            page.close()
            compare(page.requested, false)
            compare(page.visible, false)
            compare(page.detailsOpen, false)
            compare(page.qmlGeneration, 1)
            compare(page.drivingPolicy, "allow")
            page.close()
            compare(page.requested, false)
            page.destroy()
        }

        function test_tile_activation_signal() {
            var tile = tileComponent.createObject(scene, {"x": 0, "y": 0})
            verify(tile !== null)
            compare(tile.qmlGeneration, 1)
            var activated = 0
            var clicked = 0
            tile.activated.connect(function() { activated += 1 })
            tile.clicked.connect(function() { clicked += 1 })
            mouseClick(tile)
            wait(50)
            compare(activated, 1)
            compare(clicked, 1)
            tile.destroy()
        }

        function snap(page, name) {
            var done = false
            page.grabToImage(function(result) {
                done = result.saveToFile("/tmp/opencode/" + name)
            })
            return function() { return done }
        }

        // Renders the page at both widths in both themes and the details
        // sheet in both themes. The harness checks the files for content.
        function test_page_renders_states() {
            var page = pageComponent.createObject(scene, {
                "x": 0, "y": 0, "width": 1920, "height": 630
            })
            verify(page !== null)
            // Stills only: stop the polling timers so no XHR can replace the
            // fixture with the host's real (unavailable) daemon state.
            for (var i = 0; i < page.data.length; i++) {
                var child = page.data[i]
                if (child && child.interval !== undefined
                        && child.running !== undefined)
                    child.running = false
            }
            page.requested = true
            page.serviceOk = true
            page.applyStatus(statusFixture())
            page.applyModel(modelFixture())
            wait(150)
            verify(page.visible)

            var check = snap(page, "battery-adapter-page.png")
            tryVerify(check, 4000)

            AppHomeModel.setDay(true)
            HomeThemeHelper.setDay(true)
            wait(100)
            check = snap(page, "battery-adapter-page-day.png")
            tryVerify(check, 4000)

            page.width = 1280
            wait(100)
            check = snap(page, "battery-adapter-page-narrow.png")
            tryVerify(check, 4000)

            AppHomeModel.setDay(false)
            HomeThemeHelper.setDay(false)
            wait(100)
            check = snap(page, "battery-adapter-page-narrow-night.png")
            tryVerify(check, 4000)

            page.width = 1920
            page.detailsOpen = true
            wait(100)
            check = snap(page, "battery-adapter-details.png")
            tryVerify(check, 4000)

            AppHomeModel.setDay(true)
            HomeThemeHelper.setDay(true)
            wait(100)
            check = snap(page, "battery-adapter-details-day.png")
            tryVerify(check, 4000)

            // Cold-soak/high-temperature edge points must stay in-range.
            page.detailsOpen = false
            var edge = modelFixture()
            edge.preheat_curve.active = false
            edge.preheat_curve.available = true
            edge.preheat_curve.elapsed_s = 600
            edge.preheat_curve.start_temp_c = -30
            edge.preheat_curve.end_temp_c = 55
            edge.preheat_curve.points = [[0, -30, 0, 15.0],
                                         [300, 0, 0, 15.0],
                                         [600, 55, 0, 15.0]]
            page.applyModel(edge)
            wait(120)
            check = snap(page, "battery-adapter-page-cold.png")
            tryVerify(check, 4000)

            // Live charge session curve on the main card.
            var live = statusFixture()
            live.charging = true
            live.stats.charge_kw = 96
            live.stats.charge_kw_valid = true
            live.stats.ambient_c = 15
            page.applyStatus(live)
            var liveModel = modelFixture()
            liveModel.charge_live_curve.active = true
            liveModel.charge_live_curve.complete = false
            page.applyModel(liveModel)
            wait(120)
            verify(page.chargeLiveMode)
            check = snap(page, "battery-adapter-page-charging.png")
            tryVerify(check, 4000)

            page.close()
            page.destroy()
        }

        function test_tile_renders() {
            var tile = tileComponent.createObject(scene, {"x": 0, "y": 0})
            verify(tile !== null)
            wait(80)
            var done = false
            tile.grabToImage(function(result) {
                done = result.saveToFile("/tmp/opencode/battery-adapter-tile.png")
            })
            tryVerify(function() { return done }, 3000)
            tile.destroy()
        }

        // Issue #24: the daemon gates /status "ok" on required-telemetry
        // health.  The page must surface the degraded state and disable
        // Start for feed_missing/feed_stale/invalid — but never disable
        // Stop while preheating, because the heater may still be running.
        function test_preheat_blocked_on_degraded_telemetry() {
            var page = pageComponent.createObject(scene, {
                "x": 0, "y": 0, "width": 1920, "height": 630
            })
            verify(page !== null)
            // Stills only: stop the polling timers so no XHR can replace
            // the fixture with the host's real (unavailable) daemon state.
            for (var i = 0; i < page.data.length; i++) {
                var child = page.data[i]
                if (child && child.interval !== undefined
                        && child.running !== undefined)
                    child.running = false
            }
            page.requested = true
            page.serviceOk = true
            AppPHEVModel.setReady(true)

            var healthy = statusFixture()
            healthy.ok = true
            healthy.telemetry_reason = ""
            page.applyStatus(healthy)
            compare(page.telemetryOk, true)
            compare(page.telemetryReason, "")
            compare(page.preheatButtonEnabled(), true)
            compare(page.statusText, "Live")

            var reasons = ["feed_missing", "feed_stale", "invalid"]
            for (var r = 0; r < reasons.length; r++) {
                var d = statusFixture()
                d.ok = false
                d.telemetry_reason = reasons[r]
                d.blocked = true
                d.blocked_reason = reasons[r]
                page.applyStatus(d)
                compare(page.telemetryOk, false)
                compare(page.telemetryReason, reasons[r])
                compare(page.preheatButtonEnabled(), false)
                compare(page.preheatButtonText(), page.strings.startBlocked)
                verify(page.statusText !== "Live")
                verify(page.preheatHintText().indexOf("Start blocked") >= 0)
            }

            // Stop stays available while preheating on degraded telemetry,
            // including when a previous POST refusal left blockReason set.
            var active = statusFixture()
            active.ok = false
            active.telemetry_reason = "feed_stale"
            active.blocked = true
            active.blocked_reason = "feed_stale"
            active.state = "active"
            page.blockReason = "feed_stale"
            page.applyStatus(active)
            page.preheatRequested = true
            compare(page.preheatOn, true)
            compare(page.preheatButtonEnabled(), true)
            compare(page.preheatButtonText(), page.strings.stop)

            page.preheatRequested = false
            page.close()
            page.destroy()
        }
    }
}
