// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 2.0
import QtTest 1.0
import "HomeScreen"

Item {
    id: scene
    width: 1920
    height: 720
    property string lastPost: ""
    property int postCount: 0

    BatteryPage {
        id: page
        width: scene.width
        height: 630
        // Never touch the daemon socket in a host test; record the endpoint
        // the real toggle would have called.
        function post(path) {
            scene.lastPost = path
            scene.postCount++
        }
        function refresh() {}
    }

    function baseStatus() {
        return {
            state: "idle", precond_raw: 0, precond_confirmed: false,
            batt_min_c: 7, batt_valid: true, batt_raw: "", temp_source: "0x2FC b2",
            soc_pct: 78.5, soc_valid: true, ready: true, utility: false,
            dash: false, factory_nav: false, retries: 0, eta_s: 0, message: "",
            park: true, park_known: true, gear: 0, cable: false, cable_known: true,
            charging: false, door_state: 2, door_known: true, door_source: "can",
            door_warn: 0, door_opt: 0, door_busy: false, door_message: "",
            last_tx: "", ver: "test", send_ok: 0, send_fail: 0,
            batt_cond: 0, batt_cond_known: false, gear_raw: "", gear_b3: -1, gear_b4: -1,
            smack: "", smack_expected: "", smack_ok: true, smack_send: "", smack_monitor: "",
            batt_b2: 7, batt_b4: 0, batt_age_ms: 0, temp_byte: 2,
            micom_name: "", micom_path: "", dump_state: "idle", dump_message: "", dump_dir: "",
            home_seq: 0, home_source: "none", last_app_key: -1, home_monitor: false
        }
    }

    TestCase {
        name: "BatteryPreheat"
        when: windowShown

        function init() {
            page.serviceOk = true
            page.heaterState = "idle"
            page.preheatPending = false
            page.preheatRequested = false
            page.preheatRequestedAt = 0
            page.preheatRetries = 0
            page.blockReason = ""
            page.battValid = true
            page.battMin = 7
            page.daemonDoorAllowed = true
            page.daemonDoorBlock = ""
            page.doorBlockLocal = ""
            page.chargeModelKw = -1
            page.chargeModelKw21 = -1
            page.chargeModelN = 0
            page.chargeModel21N = 0
            page.chargeModelSource = "none"
            page.chargeModel21Source = "none"
            page.chargeModelValid = false
            page.chargeCurve = []
            page.preheatCurve = ({})
            page.chargeLiveCurve = ({})
            page.curveSoc = 0
            page.modelTempC = 0
            page.modelStale = false
            page.daemonMessage = ""
            page.eta21S = -1
            page.etaLowS = -1
            page.etaHighS = -1
            page.etaSource = "none"
            page.statsExportState = "idle"
            page.detailsOpen = false
            page.requested = false
            page.statsSessions = 0
            page.statsSamples = 0
            page.modelVersion = 0
            AppPHEVModel.setReady(true)
            AppPHEVModel.setInstantPower(-1, -1)
            AppPHEVModel.setHeatPercent(-1)
            scene.lastPost = ""
            scene.postCount = 0
        }

        // Regression: preheatPending was set before reading preheatOn, and
        // preheatOn includes preheatPending, so Start always sent /stop.
        function test_start_selects_start() {
            page.togglePreheat()
            compare(scene.lastPost, "/start")
            compare(page.preheatRequested, true)
        }

        function test_stop_selects_stop() {
            page.preheatRequested = true
            page.preheatPending = false
            page.togglePreheat()
            compare(scene.lastPost, "/stop")
            compare(page.preheatRequested, false)
        }

        // The 21 C cutoff must block starting only.
        function test_hot_battery_blocks_start() {
            page.battMin = 25
            page.togglePreheat()
            compare(scene.postCount, 0)
            compare(page.preheatPending, false)
        }

        function test_hot_battery_allows_stop() {
            page.battMin = 25
            page.heaterState = "active"
            page.togglePreheat()
            compare(scene.lastPost, "/stop")
        }

        // READY is a hard Start gate.  The factory model may expose either
        // a bool or 1/0; both must work, and false must not send /start.
        function test_ready_bool_true_allows_start() {
            AppPHEVModel.setReady(true)
            page.togglePreheat()
            compare(scene.lastPost, "/start")
        }

        function test_ready_int_one_allows_start() {
            AppPHEVModel.setReady(1)
            page.togglePreheat()
            compare(scene.lastPost, "/start")
        }

        function test_not_ready_blocks_start() {
            AppPHEVModel.setReady(false)
            page.togglePreheat()
            compare(scene.postCount, 0)
            compare(page.preheatPending, false)
        }

        function test_charging_warning() {
            page.charging = true
            verify(page.warnings.join(" ").indexOf("Charging") >= 0)
        }

        // The daemon can stay "starting" for four 70 s retries.  The QML
        // must not expire the request during that window; the switch stays
        // On and a tap still sends /stop.
        function test_starting_keeps_stop_affordance() {
            page.preheatRequested = false
            page.heaterState = "starting"
            compare(page.preheatOn, true)
            page.togglePreheat()
            compare(scene.lastPost, "/stop")
        }

        function test_stopping_disables_start() {
            page.preheatRequested = false
            page.preheatPending = false
            page.heaterState = "stopping"
            compare(page.preheatOn, true)
            compare(page.preheatButtonEnabled(), false)
            compare(page.preheatButtonText(), "Stopping\u2026")
            page.togglePreheat()
            compare(scene.postCount, 0)
        }

        function test_stale_starting_request_not_expired() {
            page.preheatRequested = true
            page.preheatRequestedAt = Date.now() - 200000
            page.heaterState = "starting"
            page.expireStaleRequest()
            compare(page.preheatRequested, true)
        }

        function test_duplicate_click_suppressed() {
            page.preheatPending = true
            page.togglePreheat()
            compare(scene.postCount, 0)
        }

        // A timeout is an unconfirmed request, not success. Keep the switch
        // On so the user still has a Stop action: the heater may be running
        // without a visible 0x2AD status.
        function test_timeout_keeps_stop_affordance() {
            page.preheatRequested = true
            page.preheatRequestedAt = 0
            var d = baseStatus()
            d.state = "timeout"
            page.applyStatus(d)
            compare(page.preheatRequested, true)
            verify(page.heaterSubText().indexOf("tap to stop") >= 0)
            page.togglePreheat()
            compare(scene.lastPost, "/stop")
        }

        // A status poll that still says "timeout" must not cancel a request
        // whose POST is still in flight.
        function test_fresh_request_not_cleared_by_timeout() {
            page.preheatRequested = true
            page.preheatRequestedAt = Date.now()
            var d = baseStatus()
            d.state = "timeout"
            page.applyStatus(d)
            compare(page.preheatRequested, true)
        }

        // Battery-care instant power is the heater indicator; the rounded
        // heatBatteryPercent share is deliberately not used.
        function test_instant_power_kw() {
            AppPHEVModel.setInstantPower(1240, 0)
            compare(page.heatInstantW, 1240)
            compare(page.heatInstantText, "1.24 kW")
            page.heaterState = "active"
            verify(page.heaterSubText().indexOf("Battery care 1.24 kW") >= 0)
        }

        function test_instant_power_zero_and_unavailable() {
            AppPHEVModel.setInstantPower(0, 0)
            compare(page.heatInstantW, 0)
            compare(page.heatInstantText, "0 W")
            AppPHEVModel.setInstantPower(-1, -1)
            compare(page.heatInstantW, -1)
            compare(page.heatInstantText, "\u2014")
        }

        // The rounded electricity-use share must never activate the heater
        // or the switch; only the daemon state and instant power matter.
        function test_share_does_not_activate_heater() {
            AppPHEVModel.setHeatPercent(80)
            AppPHEVModel.setInstantPower(-1, -1)
            page.heaterState = "idle"
            compare(page.heaterActive, false)
            compare(page.preheatOn, false)
            verify(page.heaterSubText().indexOf("80%") < 0)
        }

        function test_one_channel_power() {
            AppPHEVModel.setInstantPower(-1, 900)
            compare(page.heatInstantW, 900)
            compare(page.heatInstantText, "0.90 kW")
        }

        function test_retry_suppressed_by_power() {
            page.preheatRequested = true
            page.heaterState = "starting"
            AppPHEVModel.setInstantPower(500, 0)
            compare(page.retryArmed, false)
            AppPHEVModel.setInstantPower(-1, -1)
            compare(page.retryArmed, true)
        }

        function test_stale_timeout_keeps_stop() {
            page.preheatRequested = true
            page.preheatRequestedAt = Date.now() - 200000
            page.heaterState = "timeout"
            page.expireStaleRequest()
            compare(page.preheatRequested, true)
        }

        function test_stale_idle_request_expires() {
            page.preheatRequested = true
            page.preheatRequestedAt = Date.now() - 350000
            page.heaterState = "idle"
            page.expireStaleRequest()
            compare(page.preheatRequested, false)
        }

        // A freshly reloaded page has no local request, but the daemon's
        // timeout state still needs a working Stop action.
        function test_fresh_timeout_keeps_stop() {
            page.preheatRequested = false
            page.heaterState = "timeout"
            AppPHEVModel.setInstantPower(900, 0)
            compare(page.preheatOn, true)
            compare(page.heaterText(), "Not confirmed")
            verify(page.heaterSubText().indexOf("tap to stop") >= 0)
            page.togglePreheat()
            compare(scene.lastPost, "/stop")
        }

        function test_preparing_fallback_without_power() {
            page.heaterState = "preparing"
            page.etaS = 42
            AppPHEVModel.setInstantPower(-1, -1)
            verify(page.heaterSubText().indexOf("Battery heater") >= 0)
            verify(page.heaterSubText().indexOf("42") >= 0)
        }

        function test_timeout_with_power_keeps_stop() {
            AppPHEVModel.setInstantPower(900, 0)
            page.preheatRequested = true
            page.preheatRequestedAt = 0
            var d = baseStatus()
            d.state = "timeout"
            page.applyStatus(d)
            verify(page.heaterSubText().indexOf("battery care 0.90 kW") >= 0)
            page.togglePreheat()
            compare(scene.lastPost, "/stop")
        }

        // Once the daemon reports idle/stopped, the optimistic request ends.
        function test_idle_clears_request() {
            page.preheatRequested = true
            page.preheatRequestedAt = 0
            var d = baseStatus()
            d.state = "idle"
            page.applyStatus(d)
            compare(page.preheatRequested, false)
        }

        // ---- charge model / battery layout ----------------------------
        function test_model_markers_and_curve() {
            page.statsSessions = 4
            var m = {
                v: 1, model_version: 4, soc_pct: 62,
                model_temp_c: 7,
                charge_model_kw: 97, charge_model_kw_21: 120,
                charge_model_n: 80, charge_model_source: "model",
                charge_model_21_n: 80, charge_model_21_source: "model",
                charge_model_valid: true,
                charge_curve: [[7, 80], [10, 92], [15, 110], [21, 120]],
                eta_21c_s: 660, eta_low_s: 528, eta_high_s: 825,
                eta_source: "model"
            }
            page.applyModel(m)
            compare(page.curveSoc, 62)
            compare(page.chargeCurve.length, 4)
            compare(page.chargeModelKw, 97)
            compare(page.chargeModelKw21, 120)
            compare(page.chargeModelAvailable, true)
            compare(page.markerNowText, "Now 7\u00b0C \u00b7 97 kW")
            compare(page.marker21Text, "21\u00b0C \u00b7 120 kW")
            compare(page.warmEtaText(), "11 min")
            compare(page.warmEtaRangeText(), "9\u201314 min")
            compare(page.etaSourceText(), "Model from your preheat sessions")
            compare(page.modelSourceText(), "Estimate \u00b7 4 DC sessions")
        }

        function test_model_nearest_label() {
            page.chargeModelKw = 97
            page.chargeModelKw21 = -1
            page.chargeModelSource = "nearest"
            page.chargeModelValid = true
            compare(page.chargeModelAvailable, true)
            compare(page.marker21Text, "21\u00b0C \u2014")
            verify(page.modelSourceText().indexOf("nearest") >= 0)
        }

        function test_marker_source_text() {
            page.modelStale = false
            compare(page.markerSourceText("model", 80), "model \u00b7 80 samples")
            compare(page.markerSourceText("nearest", 12), "nearest cell \u00b7 12 samples")
            compare(page.markerSourceText("none", 0), "no data")
        }

        function curveModelFixture() {
            return {
                v: 1, model_version: 5, soc_pct: 62,
                model_soc_valid: true, model_temp_c: 7,
                charge_model_kw: 97, charge_model_kw_21: 120,
                charge_model_n: 80, charge_model_source: "model",
                charge_model_21_n: 80, charge_model_21_source: "model",
                charge_model_valid: true,
                charge_curve: [[7, 80], [15, 110], [21, 120]],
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
                    active: true, available: true, complete: false,
                    elapsed_s: 600, start_temp_c: 25, end_temp_c: 27,
                    start_soc_pct: 50.0, end_soc_pct: 58.0,
                    energy_wh: 14000, peak_kw: 120.0,
                    points: [[50.0, 120.0, 0, 25],
                             [54.0, 110.0, 300, 26],
                             [58.0, 96.0, 600, 27]]
                }
            }
        }

        function test_preheat_curve_parsing() {
            page.applyModel(curveModelFixture())
            compare(page.preheatCurveAvailable, true)
            compare(page.preheatCurveActive, false)
            compare(page.preheatPoints.length, 4)
            compare(page.preheatPoints[3][1], 21)
            verify(page.preheatCurveCaption.indexOf("Last preheat") === 0)
            verify(page.preheatCurveCaption.indexOf("12 min") > 0)
        }

        function test_preheat_curve_edge_temperatures() {
            var model = curveModelFixture()
            model.preheat_curve.points = [[0, -30, 0, 15.0],
                                          [300, 0, 0, 15.0],
                                          [600, 55, 0, 15.0]]
            model.preheat_curve.start_temp_c = -30
            model.preheat_curve.end_temp_c = 55
            page.applyModel(model)
            compare(page.preheatCurveAvailable, true)
            compare(page.preheatPoints[0][1], -30)
            compare(page.preheatPoints[2][1], 55)
            verify(page.preheatCurveCaption.indexOf("Last preheat") === 0)
        }

        function test_charge_live_curve_mode() {
            var d = baseStatus()
            d.charging = true
            d.stats = {charge_kw: 96, charge_kw_valid: true,
                       ambient_c: 15, ambient_valid: true,
                       heat_w: 0, heat_w_valid: true, heat_trusted: false,
                       model_version: 5, stats_sessions: 1,
                       stats_samples: 24, stats_state: "ok"}
            page.serviceOk = true
            page.applyStatus(d)
            page.applyModel(curveModelFixture())
            compare(page.chargeLiveAvailable, true)
            compare(page.chargeLiveMode, true)
            compare(page.hasChargeChart, true)
            compare(page.chargeLivePeakKw, 120.0)
            verify(page.chargeLiveEnergyKwh > 13.9)
            compare(page.chargeLivePoints.length, 3)
            d.charging = false
            page.applyStatus(d)
            compare(page.chargeLiveMode, false)
            compare(page.hasChargeModel, true)
        }

        function test_curves_clear_with_stale_model() {
            page.applyModel(curveModelFixture())
            compare(page.preheatCurveAvailable, true)
            page.modelFetchedAt = 0
            page.modelStale = false
            page.applyStatus(baseStatus())
            compare(page.modelStale, true)
            compare(page.preheatCurveAvailable, false)
            compare(page.chargeLiveAvailable, false)
            compare(page.preheatPoints.length, 0)
        }

        function test_stale_model_clears_snapshot() {
            page.modelFetchedAt = 0
            page.modelStale = false
            page.chargeModelKw = 97
            page.chargeCurve = [[7, 80]]
            page.preheatCurve = ({available: true, points: [[0, 12], [60, 13]]})
            page.eta21S = 660
            page.applyStatus(baseStatus())
            compare(page.modelStale, true)
            compare(page.chargeModelKw, -1)
            compare(page.chargeCurve.length, 0)
            compare(page.preheatCurveAvailable, false)
            compare(page.eta21S, -1)
        }

        function test_stop_unconfirmed_keeps_stop() {
            page.heaterState = "idle"
            page.daemonMessage = "stop_failed"
            page.preheatRequested = false
            page.preheatPending = false
            compare(page.preheatOn, true)
            compare(page.heaterText(), "Stop not confirmed")
            verify(page.heaterSubText().indexOf("may still be running") >= 0)
            page.togglePreheat()
            compare(scene.lastPost, "/stop")
        }

        function test_stopped_by_vehicle_advisory() {
            page.heaterState = "idle"
            page.daemonMessage = "stopped_by_vehicle"
            page.preheatRequested = false
            page.preheatPending = false
            verify(page.warnings.join(" ").indexOf("stopped by the vehicle") >= 0)
            compare(page.preheatOn, false)
        }

        function test_stopping_disables_retry_nudge() {
            page.preheatRequested = true
            page.heaterState = "stopping"
            AppPHEVModel.setInstantPower(-1, -1)
            compare(page.retryArmed, false)
        }

        function test_eta_formats() {
            page.eta21S = 45
            compare(page.warmEtaText(), "45 s")
            page.eta21S = 0
            compare(page.warmEtaText(), "Target reached")
            page.eta21S = 3720
            compare(page.warmEtaText(), "1 h 02")
            page.eta21S = -1
            compare(page.warmEtaText(), "\u2014")
        }

        // The model estimate is visible before the preheater is started;
        // only the label changes to "If started now".
        function test_eta_visible_when_preheater_off() {
            page.heaterState = "idle"
            page.preheatRequested = false
            page.preheatPending = false
            page.eta21S = 660
            page.etaLowS = 528
            page.etaHighS = 825
            page.etaSource = "model"
            compare(page.preheatOn, false)
            compare(page.etaLabelText(), "If started now")
            compare(page.warmEtaText(), "11 min")
            compare(page.warmEtaRangeText(), "9\u201314 min")
        }

        // The page must not invent a Park or cable gate; it follows the
        // daemon's door_allowed flag and shows the daemon's reason.
        function test_door_uses_daemon_guardrail_only() {
            var d = baseStatus()
            d.park = false
            d.park_known = true
            d.cable_known = false
            d.door_allowed = true
            d.door_block_reason = ""
            page.applyStatus(d)
            compare(page.doorAllowed, true)

            d.door_allowed = false
            d.door_block_reason = "cable_plugged"
            page.applyStatus(d)
            compare(page.doorAllowed, false)
            compare(page.doorSubText(), "Unplug the charging cable first")
        }

        // Stats are exported separately from diagnostic logs.
        function test_stats_export_endpoint() {
            page.post("/stats/export")
            compare(scene.lastPost, "/stats/export")
        }

        function test_service_unavailable_blocks_door() {
            page.serviceOk = false
            page.daemonDoorAllowed = true
            compare(page.doorAllowed, false)
        }

        // The band, the two lower panels and the margins must fill the 630 px
        // page exactly, at both panel widths.
        function test_layout_budget_fits_content_band() {
            page.width = 1920
            compare(page.wide, true)
            compare(page.bandH, 228)
            compare(page.bottomH, 302)
            compare(page.bandTextShare, 0.58)
            verify(page.packW < page.dcW)
            verify(Math.abs(page.packW / (page.dcW + page.packW) - 0.38) < 0.001)
            verify(Math.abs(page.dcW + page.gap + page.packW - page.contentW) < 0.001)
            page.width = 1280
            compare(page.wide, false)
            verify(Math.abs(page.packW / (page.dcW + page.packW) - 0.37) < 0.001)
            verify(Math.abs(page.dcW + page.gap + page.packW - page.contentW) < 0.001)
            compare(page.bodyTop + page.bandH + page.gap + page.bottomH,
                    page.height - page.gap)
            compare(page.bodyTop + page.bodyHeight, page.height - page.gap)
            page.width = 1920
        }

        function test_header_does_not_overlap_body() {
            compare(page.headerTop, 0)
            compare(page.headerHeight, 64)
            verify(page.bodyTop >= page.headerTop + page.headerHeight)
            verify(page.bodyTop + page.bodyHeight <= page.height)
        }

        // A refused request names the daemon's reason before the READY gate.
        function test_block_reason_beats_ready_gate() {
            page.blockReason = "cable_plugged"
            AppPHEVModel.setReady(false)
            compare(page.preheatHintText(), "Blocked: Unplug the charging cable first")
            compare(page.heaterChipText, "Off")
            page.serviceOk = false
            compare(page.heaterChipText, "Unknown")
            page.serviceOk = true
            page.blockReason = ""
            AppPHEVModel.setReady(true)
        }

        // A pack at or above 21 C needs no warm-up: the ETA must not keep
        // advertising a model estimate while Start is blocked.
        function test_target_reached_hides_eta() {
            page.battMin = 25
            page.eta21S = 660
            compare(page.warmEtaText(), "Target reached")
            compare(page.warmEtaRangeText(), "")
            compare(page.etaCaptionText, "No warm-up needed")
            page.battMin = 7
        }

        // A missing daemon must never be reported as "Not charging"; the page
        // says the charge state is unknown instead.
        function test_charge_state_unknown_when_service_down() {
            page.charging = true
            page.serviceOk = false
            compare(page.chargeChipActive, false)
            compare(page.chargeChipText, "Charge state unknown")
            compare(page.statusText, "Service unavailable")
            page.charging = false
            page.serviceOk = true
        }

        // While the heater runs, the line under the ETA carries the live
        // battery-care power rather than the idle Start hint.
        function test_preheat_hint_carries_live_heat_power() {
            page.heaterState = "active"
            page.preheatRequested = true
            AppPHEVModel.setInstantPower(1240, 0)
            verify(page.preheatHintLine.indexOf("Battery care 1.24 kW") >= 0)
            AppPHEVModel.setInstantPower(-1, -1)
        }

        function test_close_closes_details_sheet() {
            page.requested = true
            page.detailsOpen = true
            page.close()
            compare(page.requested, false)
            compare(page.detailsOpen, false)
        }

        function test_env_heartbeat_stays_on_when_hidden_during_preheat() {
            page.requested = false
            page.heaterState = "active"
            page.preheatRequested = false
            compare(page.visible, false)
            compare(page.envHeartbeatActive, true)
        }
    }
}
