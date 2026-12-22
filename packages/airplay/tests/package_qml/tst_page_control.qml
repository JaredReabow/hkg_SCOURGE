// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Offline Qt 6 control-plane gate for the packaged AirPlay page. It drives the
// page against the loopback stdlib stub (stub_server.py): the manager route
// refuses a body without `approve`, an unknown or missing receiver state must
// never read as On, and Stop only returns Home once the receiver is confirmed
// Off. This is not vendor Qt 5 and it is not a car claim.
import QtQuick 6.0
import QtTest 1.0
import "."

Item {
    id: testRoot
    width: 1280
    height: 720

    property string serviceUrl: "@STUB_SERVICE@"
    property string service403Url: "@STUB_SERVICE403@"
    property string statusUrl: "@STUB_STATUS@"
    property string requestsUrl: "@STUB_REQUESTS@"
    property string configUrl: "@CONFIG_URL@"
    property string cachedStatusUrl: "@CACHED_STATUS@"

    Component { id: pageComponent; Page {} }

    TestCase {
        name: "AirPlayPageControl"
        when: windowShown

        // requested stays false until the test calls open(), so every poll
        // starts from a page whose serviceUrl/statusUrl are already set. A
        // missing config keeps loadConfig() from polling on its own.
        function makePage(status, service) {
            var page = pageComponent.createObject(testRoot, {
                "visible": false,
                "configFile": "file:///nonexistent/scourge/airplay.json",
                "statusUrl": status,
                "serviceUrl": service
            })
            verify(page !== null)
            return page
        }

        function pollText(url) {
            var xhr = new XMLHttpRequest()
            var done = false
            xhr.onreadystatechange = function() {
                if (xhr.readyState === XMLHttpRequest.DONE)
                    done = true
            }
            xhr.open("GET", url)
            xhr.send()
            var tries = 0
            while (!done && tries < 200) {
                wait(10)
                tries++
            }
            return (done && xhr.status === 200) ? xhr.responseText : ""
        }

        function requests() {
            var text = pollText(testRoot.requestsUrl)
            verify(text !== "")
            return JSON.parse(text)
        }

        function waitRequestCount(count) {
            var tries = 0
            while (requests().length < count && tries < 200) {
                wait(10)
                tries++
            }
            compare(requests().length, count)
        }

        // The real package config keeps configError empty, so the visible
        // message is the control error and not a masked config failure.
        function waitConfig(page) {
            page.configFile = testRoot.configUrl
            page.loadConfig()
            tryVerify(function() { return page.httpBase !== "" }, 3000)
            compare(page.configError, "")
        }

        function waitRefreshIdle(page) {
            var tries = 0
            while (page.refreshBusy && tries < 300) {
                wait(10)
                tries++
            }
            verify(!page.refreshBusy)
        }

        function test_start_and_stop_send_approval() {
            var page = makePage(testRoot.statusUrl + "?state=off",
                                testRoot.serviceUrl)
            page.open()
            waitRefreshIdle(page)
            compare(page.phase, "off")
            var before = requests().length

            page.requestStart()
            compare(page.confirmMode, "start")
            page.confirmStart()
            waitRequestCount(before + 1)
            var startBody = JSON.parse(requests()[before].body)
            compare(startBody.id, "airplay")
            compare(startBody.action, "start")
            compare(startBody.approve, true)

            // The stub still answers Off, so Start must not fake on.
            compare(page.phase, "starting")
            page.statusUrl = testRoot.statusUrl + "?state=on"
            page.refresh()
            waitRefreshIdle(page)
            tryCompare(page, "phase", "on", 5000)

            page.requestStop()
            compare(page.confirmMode, "")   // not streaming: no second ask
            waitRequestCount(before + 2)
            var stopBody = JSON.parse(requests()[before + 1].body)
            compare(stopBody.id, "airplay")
            compare(stopBody.action, "stop")
            compare(stopBody.approve, true)
            wait(300)
            // The receiver still reports On, so Stop keeps waiting.
            compare(page.phase, "stopping")
            page.destroy()
        }

        function test_missing_or_unknown_state_never_renders_on() {
            var page = makePage(testRoot.statusUrl + "?state=missing",
                                testRoot.serviceUrl)
            page.open()
            waitRefreshIdle(page)
            compare(page.phase, "off")
            compare(page.statusOnline, false)
            verify(page.stateText() !== "On")

            page.statusUrl = testRoot.statusUrl + "?state=unknown"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "off")
            compare(page.statusOnline, false)
            verify(page.stateText() !== "On")

            // No usable state is not confirmation, in any shape.
            compare(page.applyStatus("{}", "http"), false)
            compare(page.applyStatus('{"state":"unknown"}', "http"), false)
            compare(page.applyStatus('{"state":null}', "http"), false)
            compare(page.applyStatus('{"state":42}', "http"), false)
            compare(page.phase, "off")
            compare(page.statusOnline, false)
            verify(page.stateText() !== "On")

            // An unmapped value is data, but it is not On either.
            compare(page.applyStatus('{"state":"bogus"}', "http"), true)
            compare(page.phase, "unknown")
            verify(page.stateText() !== "On")
            page.destroy()
        }

        function test_stop_waits_for_off_before_returning_home() {
            var page = makePage(testRoot.statusUrl + "?state=streaming",
                                testRoot.serviceUrl)
            var spy = Qt.createQmlObject('import QtTest 1.0; SignalSpy {}',
                                         testRoot, "goHomeSpy")
            spy.target = page
            spy.signalName = "goHome"
            page.open()
            waitRefreshIdle(page)
            compare(page.phase, "streaming")

            var before = requests().length
            page.requestStop()
            compare(page.confirmMode, "stop")   // streaming asks first
            page.confirmStop()
            waitRequestCount(before + 1)
            wait(300)
            compare(page.phase, "stopping")     // still up: wait, do not lie
            compare(spy.count, 0)

            page.statusUrl = testRoot.statusUrl + "?state=off"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "off")
            compare(spy.count, 1)               // Home only after Off
            spy.destroy()
            page.destroy()
        }

        function test_malformed_live_answer_ignores_cached_mirror() {
            var page = makePage(testRoot.statusUrl + "?state=on",
                                testRoot.serviceUrl)
            waitConfig(page)
            page.statusFile = testRoot.cachedStatusUrl
            page.open()
            waitRefreshIdle(page)
            compare(page.phase, "on")
            compare(page.statusOnline, true)
            verify(pollText(testRoot.cachedStatusUrl).indexOf('"on"') >= 0)

            // The live answer carries no usable state. The mirror says On;
            // it must not be consulted, and On must not survive.
            page.statusUrl = testRoot.statusUrl + "?state=missing"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "error")
            compare(page.statusOnline, false)
            compare(page.errorText(), "Receiver status unavailable")

            // Back to a live On, then an explicit unknown answer.
            page.statusUrl = testRoot.statusUrl + "?state=on"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "on")
            page.statusUrl = testRoot.statusUrl + "?state=unknown"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "error")
            compare(page.statusOnline, false)
            page.destroy()
        }

        function test_cold_page_never_promotes_cached_mirror() {
            // Port 1 is closed on the test host: the live status request is
            // refused, while the cached mirror says On. A cold page must stay
            // Off and must not trust the mirror.
            var page = makePage("http://127.0.0.1:1/status",
                                testRoot.serviceUrl)
            page.statusFile = testRoot.cachedStatusUrl
            page.open()
            waitRefreshIdle(page)
            compare(page.phase, "off")
            compare(page.statusOnline, false)
            compare(page.statusSource, "")
            verify(page.stateText() !== "On")
            page.destroy()
        }

        function test_403_reports_control_unavailable() {
            var page = makePage(testRoot.statusUrl + "?state=off",
                                testRoot.service403Url)
            waitConfig(page)
            page.open()
            waitRefreshIdle(page)
            page.requestStart()
            page.confirmStart()
            tryCompare(page, "phase", "error", 5000)
            compare(page.localError, "Package manager control unavailable")
            compare(page.failedAction, "start")
            compare(page.stateText(), "Error")
            compare(page.errorText(), "Package manager control unavailable")
            page.destroy()
        }

        function test_stop_dead_status_port_is_not_confirmation() {
            // A refused status connection (XHR status 0) during Stop is a
            // network error, not proof the receiver stopped: the page keeps
            // waiting and must not return Home. visible is pinned false so
            // the 1 s auto-poll cannot race the manual refreshes below.
            var page = makePage(testRoot.statusUrl + "?state=streaming",
                                testRoot.serviceUrl)
            var spy = Qt.createQmlObject('import QtTest 1.0; SignalSpy {}',
                                         testRoot, "goHomeSpy")
            spy.target = page
            spy.signalName = "goHome"
            page.open()
            page.visible = false
            waitRefreshIdle(page)
            compare(page.phase, "streaming")

            var before = requests().length
            page.requestStop()
            compare(page.confirmMode, "stop")   // streaming asks first
            page.confirmStop()
            waitRequestCount(before + 1)
            wait(300)
            waitRefreshIdle(page)
            compare(page.phase, "stopping")
            compare(spy.count, 0)

            // Dead port: the connection is refused (status 0). Not Off.
            page.statusUrl = "http://127.0.0.1:1/status"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "stopping")
            compare(page.statusOnline, false)
            compare(spy.count, 0)
            compare(page.stateText(), "Stopping")

            // Positive evidence still finishes the stop and returns Home.
            page.statusUrl = testRoot.statusUrl + "?state=off"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "off")
            compare(spy.count, 1)
            spy.destroy()
            page.destroy()
        }

        function test_stop_times_out_honestly_without_positive_evidence() {
            // Without positive Off evidence the only local escape is the
            // 20 s bound, and it fails honestly instead of confirming.
            var page = makePage(testRoot.statusUrl + "?state=on",
                                testRoot.serviceUrl)
            var spy = Qt.createQmlObject('import QtTest 1.0; SignalSpy {}',
                                         testRoot, "goHomeSpy")
            spy.target = page
            spy.signalName = "goHome"
            page.open()
            page.visible = false
            waitRefreshIdle(page)
            compare(page.phase, "on")

            var before = requests().length
            page.requestStop()              // not streaming: no second ask
            compare(page.confirmMode, "")
            waitRequestCount(before + 1)
            wait(300)
            waitRefreshIdle(page)
            compare(page.phase, "stopping")

            page.statusUrl = "http://127.0.0.1:1/status"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "stopping")
            compare(spy.count, 0)

            // Even an explicit Off string inside an ok:false answer is not
            // confirmation.
            page.statusUrl = testRoot.statusUrl + "?state=off&ok=0"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.phase, "stopping")
            compare(spy.count, 0)

            page.phaseStartedAt = Date.now() - 21000
            page.checkTimeouts()
            compare(page.phase, "error")
            compare(page.localError, "Stop timed out after 20 s")
            compare(page.failedAction, "stop")
            compare(spy.count, 0)
            spy.destroy()
            page.destroy()
        }

        function test_status_answers_fail_closed() {
            var page = makePage(testRoot.statusUrl + "?state=off",
                                testRoot.serviceUrl)
            page.open()
            page.visible = false
            waitRefreshIdle(page)
            compare(page.phase, "off")

            // An explicit ok:false is negative even when a state string
            // rides along; it must never be applied.
            compare(page.applyStatus('{"ok":false,"state":"on"}', "http"), false)
            compare(page.applyStatus('{"ok":false,"state":"off"}', "http"), false)
            compare(page.phase, "off")

            // A remote "streaming" claim without media progress is demoted
            // to On: a bare claim must not render Streaming.
            compare(page.applyStatus(
                        '{"state":"streaming","video_active":true,"video_frames":0}',
                        "http"), true)
            compare(page.remotePhase(), "on")
            compare(page.phase, "on")
            compare(page.stateText(), "On")

            // The live path fails closed on ok:false as well.
            page.statusUrl = testRoot.statusUrl + "?state=on&ok=0"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.statusOnline, false)
            compare(page.phase, "error")
            compare(page.localError, "Receiver status unavailable")

            // With decoded frames the streaming claim is honored again.
            page.statusUrl = testRoot.statusUrl + "?state=streaming"
            page.refresh()
            waitRefreshIdle(page)
            compare(page.remotePhase(), "streaming")
            compare(page.phase, "streaming")
            compare(page.stateText(), "Streaming")

            // Explicit stopped/inactive answers are positive Off evidence.
            compare(page.applyStatus('{"state":"stopped"}', "http"), true)
            compare(page.remotePhase(), "off")
            compare(page.applyStatus('{"state":"inactive"}', "http"), true)
            compare(page.remotePhase(), "off")
            page.destroy()
        }
    }
}
