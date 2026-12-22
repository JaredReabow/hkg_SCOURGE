// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
import QtQuick 6.0
import QtTest 1.0
import "stubs"

Item {
    id: testRoot
    width: 1920
    height: 720

    Component { id: pageComponent; ScourgePage {} }
    Component { id: tileComponent; ScourgeTile {} }

    // Mirrors the patched stock main.qml dimBG visibility: stock
    // switch_current_loader leaves current_loader on the hidden loader, so
    // both content loaders are inspected for scourgeTerminalOsk.
    Component {
        id: dimGuardComponent
        Item {
            id: dimGuard
            function setOsk(v) { loader1.item.scourgeTerminalOsk = v }
            property var current_loader: loader2
            property bool dimVisible: AppHomeModel.sysPopupShowing && !(
                (loader1 !== null && loader1 !== undefined
                 && loader1.item !== null && loader1.item !== undefined
                 && typeof loader1.item.scourgeTerminalOsk !== "undefined"
                 && loader1.item.scourgeTerminalOsk === true)
                || (loader2 !== null && loader2 !== undefined
                    && loader2.item !== null && loader2.item !== undefined
                    && typeof loader2.item.scourgeTerminalOsk !== "undefined"
                    && loader2.item.scourgeTerminalOsk === true))
            QtObject {
                id: loader1
                property var item: QtObject { property bool scourgeTerminalOsk: true }
            }
            QtObject {
                id: loader2
                property var item: null
            }
        }
    }

    // Mirrors the patched stock QRootScreen: the host stays enabled only for
    // the root terminal's focused-OSK state and exposes scourgeTerminalOsk
    // to main.qml's dimBG exemption.
    Component {
        id: terminalHostComponent
        Item {
            id: hostRoot
            width: 1920
            height: 720
            property bool scourgeTerminalOsk: false
            enabled: !AppHomeModel.sysPopupShowing || scourgeTerminalOsk
            property alias page: hostPage
            ScourgePage {
                id: hostPage
                x: 0
                y: 90
                baseUrl: "http://127.0.0.1:18095"
                forcePreviewMode: true
                onTerminalOskActiveChanged: hostRoot.scourgeTerminalOsk = terminalOskActive
            }
        }
    }

    TestCase {
        name: "ScourgeAppOverlay"
        when: windowShown

        function rowValue(page, id) {
            var groups = page.settingsGroups || []
            for (var g = 0; g < groups.length; g++) {
                var rows = groups[g].rows || []
                for (var r = 0; r < rows.length; r++)
                    if (rows[r].id === id) return rows[r].value
            }
            return ""
        }

        function test_five_rail_shell_and_screens() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18095",
                 "forcePreviewMode": true})
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            wait(160)

            verify(page.visible)
            compare(page.railCount, 5)
            compare(page.railWidth, 336)
            compare(page.contentWidth, 1584)
            compare(page.contentOriginY, 0)
            compare(page.height, 630)
            compare(page.needsYouCount, 3)

            var expected = ["Overview", "Packages", "Layout", "Diagnostics", "Settings"]
            for (var i = 0; i < 5; i++) {
                var label = findChild(page, "railLabel_" + i)
                verify(label !== null)
                compare(label.text, expected[i])
            }
            verify(findChild(page, "overviewInbox") !== null)
            verify(findChild(page, "inboxCard_0") !== null)
            verify(findChild(page, "overviewSystemStrip") !== null)
            verify(findChild(page, "overviewQuickActions") !== null)
            capture(page, "overview-1920")

            // Packages list: 108 px rows, counts reconcile, filters/search/sort.
            page.selectDestination(1)
            wait(120)
            compare(page.screen, "root")
            compare(page.packageRowCount, 10)
            verify(findChild(page, "packageList") !== null)
            verify(findChild(page, "packageRow_0") !== null)
            verify(findChild(page, "packageInstallButton") !== null)
            verify(findChild(page, "packageSearch") !== null)
            capture(page, "packages-1920")

            // Detail at 1920 is the 560/960 two-pane, not a pushed column.
            page.openPackage("wifi")
            wait(120)
            compare(page.screen, "detail")
            compare(page.detailPushed, false)
            var identity = findChild(page, "detailIdentity")
            verify(identity !== null)
            verify(identity.text.indexOf("WiFi") >= 0)
            verify(findChild(page, "detailValidation") !== null)
            verify(findChild(page, "detailTiles") !== null)
            verify(findChild(page, "detailServices") !== null)
            verify(findChild(page, "detailCapabilities") !== null)
            verify(findChild(page, "detailRelations") !== null)
            verify(findChild(page, "detailRollback") !== null)
            verify(findChild(page, "detailDanger") !== null)
            capture(page, "detail-1920")

            // Inline plan: two hard warnings, one-by-one consent, stable Apply.
            page.openPlanForKey("sigfree", "detail")
            wait(120)
            compare(page.screen, "plan")
            verify(page.planNeedsWarningsScreen === false)
            verify(page.planApplyEnabled === false)
            var applyInline = findChild(page, "planApplyButton")
            verify(applyInline !== null)
            verify(applyInline.enabled === false)
            var inlineWarnings = page.plan.hardWarnings
            for (var w = 0; w < inlineWarnings.length; w++) page.acceptWarning(inlineWarnings[w].id)
            wait(120)
            verify(page.planApplyEnabled === true)
            verify(applyInline.enabled === true)
            compare(findChild(page, "planConsentSummary").text,
                    "2 of 2 warnings accepted")
            capture(page, "plan-inline-1920")
            page.simulateStalePlan()
            wait(80)
            verify(page.planApplyEnabled === false)

            // Multi-step WiFi plan must use the separate warnings screen.
            page.openPlanFromOverview()
            wait(120)
            compare(page.screen, "plan")
            verify(page.planNeedsWarningsScreen === true)
            verify(page.planApplyEnabled === false)
            capture(page, "plan-wifi-1920")
            page.reviewWarnings()
            wait(120)
            compare(page.screen, "warnings")
            verify(findChild(page, "warningsList") !== null)
            var wifiWarnings = page.plan.hardWarnings
            for (var k = 0; k < wifiWarnings.length; k++) page.acceptWarning(wifiWarnings[k].id)
            wait(120)
            verify(page.warningApplyEnabled === true)
            verify(findChild(page, "warningApplyButton").enabled === true)
            capture(page, "warnings-1920")

            // H1 requires explicit owner confirmation in addition to the checkbox.
            page.openPlanForKey("h1", "detail")
            wait(120)
            verify(page.planNeedsWarningsScreen === true)
            verify(page.planHasH1 === true)
            page.acceptWarning("w-h1-pairing")
            wait(100)
            verify(page.reauthOpen === true)
            capture(page, "reauth-h1-1920")
            page.reauthInput = "owner"
            page.confirmReauth()
            wait(120)
            verify(page.h1Confirmed === true)
            verify(page.acceptedHardCount === 1)
            page.notice = ""
            wait(60)
            capture(page, "plan-h1-1920")

            // One morphing job screen: all five result shapes.
            page.previewJob("success")
            wait(100)
            compare(page.jobState, "success")
            verify(findChild(page, "jobStateTitle").text.indexOf("Installed") >= 0)
            capture(page, "job-success-1920")
            page.previewJob("success_soft")
            wait(100)
            capture(page, "job-success-soft-1920")
            page.previewJob("failed_rolled_back")
            wait(100)
            verify(findChild(page, "jobStateTitle").text.indexOf("rolled back") >= 0)
            capture(page, "job-failed-1920")
            page.previewJob("failed_rollback_incomplete")
            wait(100)
            verify(findChild(page, "jobStateTitle").text.indexOf("incomplete") >= 0)
            capture(page, "job-incomplete-1920")
            page.previewJob("finished_away")
            wait(100)
            verify(findChild(page, "jobStateTitle").text.indexOf("away") >= 0)
            verify(findChild(page, "jobReboot") !== null)
            capture(page, "job-away-1920")

            // Adoption is blocked by one modified managed file; no writes.
            page.openAdoption()
            wait(120)
            compare(page.screen, "adoption")
            verify(findChild(page, "adoptionSummary").text.indexOf("1 modified") >= 0)
            var adoptButton = findChild(page, "adoptionBlockedButton")
            verify(adoptButton !== null)
            verify(adoptButton.label.indexOf("Adopt blocked") >= 0)
            verify(findChild(page, "adoptionNotice") !== null)
            capture(page, "adoption-1920")

            // WiFi migration map and its three one-way/intermediate steps.
            page.openMigration()
            wait(120)
            compare(page.screen, "migration")
            verify(findChild(page, "migrationMap") !== null)
            verify(findChild(page, "migrationSteps") !== null)
            verify(findChild(page, "migrationOneWay").text.indexOf("one-way") >= 0)
            capture(page, "migration-1920")

            // Layout: the captured pages and cells, registry table, explicit
            // All Apps fallback. eco3.0 is 2 pages × 12 cells (6 × 2), never
            // the old phantom third page or 6 × 4 grid.
            page.selectDestination(2)
            wait(120)
            verify(findChild(page, "layoutPages") !== null)
            verify(findChild(page, "layoutRegistry") !== null)
            verify(findChild(page, "layoutFallback") !== null)
            verify(findChild(page, "layoutRebuild") !== null)
            var demoLayout = findChild(page, "layoutScreen")
            compare(demoLayout.pages.length, 2)
            compare(demoLayout.cellCount, 12)
            compare(demoLayout.columns, 6)
            compare(demoLayout.rows, 2)
            capture(page, "layout-1920")
            var demoLayoutData = page.layoutData
            page.layoutData = { pages: [{page: 1, free: [], total: 24}], registry: [],
                                fallback: [], cellsPerPage: 24, revision: 9 }
            wait(60)
            compare(demoLayout.cellCount, 24)
            compare(demoLayout.columns, 6)
            compare(demoLayout.rows, 4)
            page.layoutData = { pages: [], registry: [], fallback: [],
                                cellsPerPage: 0, revision: 0 }
            wait(60)
            compare(demoLayout.cellCount, 0)
            compare(demoLayout.rows, 1)
            page.layoutData = demoLayoutData
            wait(60)
            compare(demoLayout.cellCount, 12)

            // Diagnostics: health facets and bounded logs; terminal is a tool.
            page.selectDestination(3)
            wait(120)
            verify(findChild(page, "diagnosticsHealth") !== null)
            verify(findChild(page, "diagnosticsLogs") !== null)
            verify(findChild(page, "terminalToolButton") !== null)
            capture(page, "diagnostics-1920")

            // Terminal: acknowledgement then 650 ms hold; closes on leave.
            page.openTerminalGate()
            wait(120)
            compare(page.diagnosticsTool, "terminal")
            verify(findChild(page, "terminalGate") !== null)
            page.notice = ""
            wait(60)
            capture(page, "terminal-gate-1920")
            page.terminalAck = true
            page.beginTerminalHold()
            wait(760)
            verify(page.terminalOpen === true)
            verify(findChild(page, "terminalConsole") !== null)
            capture(page, "terminal-1920")
            var termScreen = findChild(page, "terminalScreen")
            verify(termScreen !== null)
            termScreen.oskVisible = true
            wait(60)
            verify(findChild(page, "terminalKeyboard").visible === false)
            verify(termScreen.consoleHeight > 0)
            capture(page, "terminal-osk-1920")
            termScreen.oskVisible = false
            wait(60)
            page.closeTerminal("test")
            wait(80)
            verify(page.terminalOpen === false)

            // Settings: six domains and danger zone; root mode persistence copy.
            page.selectDestination(4)
            wait(120)
            verify(findChild(page, "settingsGroups") !== null)
            verify(findChild(page, "settingsDanger") !== null)
            verify(findChild(page, "settingsRootModeRow") !== null)
            capture(page, "settings-1920")
            page.onSettingsRow("theme")
            compare(rowValue(page, "theme"), "Day")
            page.onSettingsRow("theme")
            page.onSettingsRow("theme")
            compare(rowValue(page, "theme"), "Follow stock")
            page.onSettingsRow("type")
            compare(rowValue(page, "type"), "Large")
            page.onSettingsRow("type")
            page.onSettingsRow("type")
            compare(rowValue(page, "type"), "Stock")
            page.notice = ""
            wait(60)
            page.rootMode = true
            wait(120)
            verify(findChild(page, "settingsRootModeRow") !== null)
            page.notice = ""
            wait(60)
            capture(page, "settings-rootmode-1920")
            page.rootMode = false

            // Six named safe-state cards; signature failure never offers install.
            page.showError("signature_failure")
            wait(120)
            compare(page.errorTitle, "Signature verification failed")
            verify(page.errorCard.next.indexOf("never offered") >= 0)
            verify(findChild(page, "errorScreen") !== null)
            capture(page, "error-signature-1920")
            page.dismissError()
            wait(80)

            // Driving locks mutations, not browsing.
            page.selectDestination(1)
            page.vehicleState = "moving"
            wait(120)
            compare(page.vehicleText, "Vehicle moving — changes locked")
            verify(page.installEnabled === false)
            verify(page.planApplyEnabled === false)
            verify(page.packageRowCount > 0)
            capture(page, "driving-moving-1920")

            page.vehicleState = "unknown"
            wait(120)
            compare(page.vehicleText, "Vehicle state unknown — changes locked")
            verify(page.installEnabled === false)
            capture(page, "driving-unknown-1920")
            page.vehicleState = "parked"

            // 1280: rail 300 + content 980; detail pushes; plan stacks.
            page.width = 1280
            page.height = 630
            wait(140)
            compare(page.railWidth, 300)
            compare(page.contentWidth, 980)
            compare(page.detailPushed, true)
            compare(page.planStacked, true)
            compare(page.warningsPerScreen, 1)

            page.selectDestination(0)
            wait(120)
            capture(page, "overview-1280")
            page.selectDestination(1)
            wait(120)
            capture(page, "packages-1280")
            page.openPackage("wifi")
            wait(120)
            verify(page.detailPushed === true)
            capture(page, "detail-1280")

            page.openPlanFromOverview()
            wait(120)
            verify(page.planStacked === true)
            capture(page, "plan-wifi-1280")
            page.reviewWarnings()
            wait(120)
            verify(page.warningsPerScreen === 1)
            verify(findChild(page, "warningCard") !== null)
            capture(page, "warnings-1280")

            page.openAdoption()
            wait(120)
            capture(page, "adoption-1280")
            page.openMigration()
            wait(120)
            capture(page, "migration-1280")
            page.selectDestination(3)
            wait(120)
            capture(page, "diagnostics-1280")
            page.openTerminalGate()
            wait(100)
            capture(page, "terminal-gate-1280")
            page.terminalAck = true
            page.beginTerminalHold()
            wait(720)
            capture(page, "terminal-1280")
            var termScreen1280 = findChild(page, "terminalScreen")
            verify(termScreen1280 !== null)
            termScreen1280.oskVisible = true
            wait(60)
            capture(page, "terminal-osk-1280")
            termScreen1280.oskVisible = false
            wait(60)
            page.closeTerminal("test")
            page.previewJob("failed_rolled_back")
            wait(120)
            capture(page, "job-1280")

            page.selectDestination(2)
            wait(120)
            capture(page, "layout-1280")
            page.selectDestination(4)
            wait(120)
            capture(page, "settings-1280")
            page.showError("daemon_unavailable")
            wait(120)
            capture(page, "error-1280")
            page.dismissError()

            assertNoDrawingAbove(page, 0)
            page.destroy()
        }

        function test_live_manager_path_1920_1280() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18094"})
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            tryVerify(function() {
                return page.connectionState === "connected" && page.packageRowCount >= 3
            }, 5000)
            verify(page.demoMode === false)
            verify(findChild(page, "railConnection").text === "Manager API · connected")
            verify(findChild(page, "railConnection").text.indexOf("preview") < 0)

            page.selectDestination(1)
            wait(120)
            verify(page.packageRowCount >= 3)
            compare(page.countsData.installed, 3)
            capture(page, "live-packages-1920")

            page.openPackage("wifi")
            tryVerify(function() {
                return page.selectedPackage.lineage === "scourge.wifi"
            }, 3000)
            verify(page.selectedPackage.validation.length >= 1)
            console.log("live detail scope:", page.selectedPackage.scope,
                        "services:", page.selectedPackage.services.length,
                        "tiles:", page.selectedPackage.tiles.length)
            capture(page, "live-detail-1920")

            // The picker itself drives the signed path with the toggle off.
            page.openBundleDialog("detail", "signed picker")
            wait(120)
            var signedPicker = findChild(page, "bundlePicker")
            verify(signedPicker !== null && signedPicker.visible === true)
            compare(signedPicker.allowUnsigned, false)
            compare(page.allowUnsigned, false)
            signedPicker.path = "/fixtures/wifi"
            var signedUse = findChild(signedPicker, "bundlePickerUse")
            verify(signedUse !== null)
            mouseClick(signedUse, signedUse.width / 2, signedUse.height / 2)
            tryVerify(function() {
                return page.screen === "plan" && page.plan.planId.indexOf("plan-wifi-") === 0
            }, 3000)
            verify(page.plan.planSha256.length === 64)
            verify(page.plan.consentFp.length === 64)
            console.log("live plan id:", page.plan.planId, "consent:", page.plan.consentFp)
            compare(page.hardWarningCount, 4)
            compare(page.planNeedsWarningsScreen, true)
            capture(page, "live-plan-1920")
            page.reviewWarnings()
            wait(120)
            capture(page, "live-warnings-1920")
            var wifiWarnings = page.plan.hardWarnings
            for (var i = 0; i < wifiWarnings.length; i++) page.acceptWarning(wifiWarnings[i].id)
            wait(120)
            verify(page.warningApplyEnabled === true)
            page.applyPlan()
            tryVerify(function() { return page.screen === "job" }, 3000)
            tryVerify(function() { return page.jobState === "success" }, 6000)
            verify(page.job.changed.length >= 1)
            compare(page.job.receiptId, "receipt-1")
            capture(page, "live-job-1920")

            var last = null
            page.apiGet(page.baseUrl + "/test/last", function(code, text) {
                if (code === 200) last = JSON.parse(text)
            })
            tryVerify(function() { return last !== null }, 2000)
            verify(last.job.bundle === "/fixtures/wifi")
            verify(last.job.plan_id === page.plan.planId)
            verify(last.job.consent_fp === page.plan.consentFp)
            compare(last.job.accepted_warning_ids.length, 4)
            verify(last.job.confirm_h1 === false)
            verify(last.job.allow_unsigned === false)
            verify(last.plan.allow_unsigned === false)
            // Every stub WiFi hard warning is uncoded legacy: IDs only.
            compare(last.job.accept_warnings.length, 0)

            page.apiGet(page.baseUrl + "/test/reset", function(code, text) {})
            wait(120)
            page.requestPlan("/fixtures/h1", "detail")
            tryVerify(function() {
                return page.screen === "plan" && page.plan.planId.indexOf("plan-h1-") === 0
            }, 3000)
            verify(page.planHasH1 === true)
            console.log("live H1 plan id:", page.plan.planId)
            page.acceptWarning("warn-h1-pairing")
            wait(120)
            verify(page.reauthOpen === true)
            page.reauthInput = "owner"
            page.confirmReauth()
            wait(120)
            verify(page.h1Confirmed === true)
            page.reviewWarnings()
            wait(120)
            page.applyPlan()
            tryVerify(function() { return page.screen === "job" }, 3000)
            tryVerify(function() { return page.jobState === "success" }, 6000)
            last = null
            page.apiGet(page.baseUrl + "/test/last", function(code, text) {
                if (code === 200) last = JSON.parse(text)
            })
            tryVerify(function() { return last !== null }, 2000)
            verify(last.job.confirm_h1 === true)
            verify(last.job.accepted_warning_ids.indexOf("warn-h1-pairing") >= 0)
            compare(last.job.accept_warnings.length, 0)

            // Unsigned bundle: the on-screen picker replaces the untypeable
            // path field; the owner toggle is off by default and never inferred.
            page.apiGet(page.baseUrl + "/test/reset", function(code, text) {})
            wait(120)
            page.bundleDialogOpen = false
            page.bundlePath = ""
            page.openBundleDialog("detail", "unsigned test")
            wait(120)
            var bundlePicker = findChild(page, "bundlePicker")
            verify(bundlePicker !== null)
            verify(bundlePicker.visible === true)
            compare(page.allowUnsigned, false)
            compare(bundlePicker.path, "/media")
            var pickerPath = findChild(bundlePicker, "bundlePickerPath")
            verify(pickerPath !== null)
            compare(pickerPath.text, "/media")
            var folderModel = findChild(bundlePicker, "bundleFolderModel")
            verify(folderModel !== null)
            bundlePicker.path = "/tmp/scourge-picker-fixture"
            tryVerify(function() {
                return folderModel.count === 1
                       && folderModel.get(0, "filePath") === "/tmp/scourge-picker-fixture/child"
            }, 2000)
            compare(pickerPath.text, "/tmp/scourge-picker-fixture")
            var pickerRow = findChild(bundlePicker, "bundleRow0")
            verify(pickerRow !== null)
            mouseClick(pickerRow, pickerRow.width / 2, pickerRow.height / 2)
            tryVerify(function() {
                return bundlePicker.path === "/tmp/scourge-picker-fixture/child"
            }, 2000)
            var pickerUp = findChild(bundlePicker, "bundleUp")
            verify(pickerUp !== null)
            mouseClick(pickerUp, pickerUp.width / 2, pickerUp.height / 2)
            tryVerify(function() {
                return bundlePicker.path === "/tmp/scourge-picker-fixture"
            }, 2000)
            capture(page, "bundle-picker-1920")
            var unsignedToggle = findChild(bundlePicker, "dialogToggle")
            verify(unsignedToggle !== null)
            verify(unsignedToggle.visible === true)
            var unsignedDetail = findChild(bundlePicker, "dialogToggleDetail")
            verify(unsignedDetail.text.indexOf("hard warning") >= 0)
            verify(unsignedDetail.text.indexOf("local testing only") >= 0)
            mouseClick(unsignedToggle, unsignedToggle.width / 2, unsignedToggle.height / 2)
            wait(80)
            verify(bundlePicker.allowUnsigned === true)
            verify(page.allowUnsigned === false)
            bundlePicker.path = "/fixtures/wifi"
            wait(40)
            var useButton = findChild(bundlePicker, "bundlePickerUse")
            verify(useButton !== null)
            mouseClick(useButton, useButton.width / 2, useButton.height / 2)
            tryVerify(function() {
                return page.allowUnsigned === true && page.bundlePath === "/fixtures/wifi"
            }, 2000)
            tryVerify(function() {
                return page.screen === "plan" && page.plan.unsigned === true
            }, 3000)
            compare(page.hardWarningCount, 5)
            var unsignedCode = ""
            for (var uw = 0; uw < page.plan.hardWarnings.length; uw++)
                if (page.plan.hardWarnings[uw].id === "warn-unsigned-bundle")
                    unsignedCode = page.plan.hardWarnings[uw].code
            compare(unsignedCode, "bundle.unsigned")
            var unsignedWarnings = page.plan.hardWarnings
            for (var un = 0; un < unsignedWarnings.length; un++)
                page.acceptWarning(unsignedWarnings[un].id)
            wait(120)
            verify(page.reauthOpen === true)
            page.reauthInput = "owner"
            page.confirmReauth()
            wait(120)
            page.reviewWarnings()
            wait(120)
            page.applyPlan()
            tryVerify(function() { return page.screen === "job" }, 3000)
            tryVerify(function() { return page.jobState === "success" }, 6000)
            last = null
            page.apiGet(page.baseUrl + "/test/last", function(code, text) {
                if (code === 200) last = JSON.parse(text)
            })
            tryVerify(function() { return last !== null }, 2000)
            verify(last.plan.allow_unsigned === true)
            verify(last.job.allow_unsigned === true)
            compare(last.job.accept_warnings.length, 1)
            compare(last.job.accept_warnings[0], "bundle.unsigned")
            compare(last.job.accepted_warning_ids.length, 5)
            verify(last.job.accepted_warning_ids.indexOf("warn-unsigned-bundle") >= 0)
            page.apiGet(page.baseUrl + "/test/reset", function(code, text) {})
            wait(120)
            // Re-opening the bundle picker returns the permission to OFF.
            page.openBundleDialog("detail", "default off")
            wait(80)
            verify(page.allowUnsigned === false)
            verify(bundlePicker.allowUnsigned === false)
            compare(bundlePicker.path, "/fixtures/wifi")
            var cancelButton = findChild(bundlePicker, "bundleCancel")
            verify(cancelButton !== null)
            mouseClick(cancelButton, cancelButton.width / 2, cancelButton.height / 2)
            tryVerify(function() { return page.bundleDialogOpen === false }, 2000)
            page.openBundleDialog("detail", "outside dismissal")
            wait(80)
            verify(bundlePicker.visible === true)
            mouseClick(page, 20, 315)
            tryVerify(function() { return page.bundleDialogOpen === false }, 2000)

            page.adoptionLegacyId = "battery"
            page.openAdoption()
            tryVerify(function() {
                return page.screen === "adoption" && page.adoptionData.managedCount === 2
            }, 3000)
            verify(page.adoptionData.blocked === false)
            page.notice = ""
            wait(60)
            capture(page, "live-adoption-1920")
            page.confirmAdoption()
            tryVerify(function() {
                return page.adoptionData.summary.indexOf("ADOPTED") >= 0
            }, 3000)

            page.selectDestination(2)
            wait(120)
            compare(page.layoutData.revision, 7)
            compare(page.layoutData.pages.length, 2)
            var liveLayout = findChild(page, "layoutScreen")
            compare(liveLayout.cellCount, 12)
            compare(liveLayout.columns, 6)
            compare(liveLayout.rows, 2)
            verify(page.layoutData.registry.length >= 2)
            tryVerify(function() { return page.contributions.tweaks.count === 2 }, 3000)
            compare(page.contributions.network.count, 1)
            page.notice = ""
            wait(60)
            capture(page, "live-layout-1920")
            page.selectDestination(4)
            wait(120)
            capture(page, "live-settings-1920")
            page.onSettingsRow("theme")
            compare(rowValue(page, "theme"), "Day")
            page.onSettingsRow("theme")
            page.onSettingsRow("theme")
            compare(rowValue(page, "theme"), "Follow stock")
            page.onSettingsRow("type")
            compare(rowValue(page, "type"), "Large")
            page.onSettingsRow("type")
            page.onSettingsRow("type")
            compare(rowValue(page, "type"), "Stock")
            page.notice = ""
            wait(60)

            page.width = 1280
            wait(140)
            page.selectDestination(1)
            wait(100)
            capture(page, "live-packages-1280")
            page.openPackage("wifi")
            wait(100)
            capture(page, "live-detail-1280")
            page.requestPlan("/fixtures/wifi", "detail")
            tryVerify(function() { return page.screen === "plan" }, 3000)
            page.reviewWarnings()
            wait(120)
            capture(page, "live-warnings-1280")
            var liveWifi = page.plan.hardWarnings
            for (var lw = 0; lw < liveWifi.length; lw++) page.acceptWarning(liveWifi[lw].id)
            wait(120)
            page.applyPlan()
            tryVerify(function() { return page.screen === "job" }, 3000)
            tryVerify(function() { return page.jobState === "success" }, 6000)
            capture(page, "live-job-1280")

            page.apiGet(page.baseUrl + "/test/reset", function(code, text) {})
            wait(120)
            page.requestPlan("/fixtures/h1", "detail")
            tryVerify(function() { return page.screen === "plan" }, 3000)
            page.acceptWarning("warn-h1-pairing")
            wait(120)
            page.reauthInput = "owner"
            page.confirmReauth()
            wait(120)
            page.reviewWarnings()
            wait(120)
            page.applyPlan()
            tryVerify(function() { return page.screen === "job" }, 3000)
            tryVerify(function() { return page.jobState === "success" }, 6000)
            capture(page, "live-h1-1280")

            page.adoptionLegacyId = "battery"
            page.openAdoption()
            tryVerify(function() { return page.adoptionData.managedCount === 2 }, 3000)
            page.notice = ""
            wait(60)
            capture(page, "live-adoption-1280")
            page.destroy()

            var unavailable = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18095"})
            unavailable.width = 1920
            unavailable.height = 630
            unavailable.open()
            tryVerify(function() { return unavailable.connectionState === "preview" }, 5000)
            verify(unavailable.demoMode === true)
            verify(findChild(unavailable, "railConnection").text.indexOf("unavailable") >= 0)
            verify(unavailable.packageRowCount > 0)
            unavailable.notice = ""
            wait(60)
            capture(unavailable, "live-unavailable-1920")
            unavailable.width = 1280
            wait(140)
            capture(unavailable, "live-unavailable-1280")
            unavailable.destroy()
        }

        function test_live_remove_flow() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18094"})
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            tryVerify(function() {
                return page.connectionState === "connected" && page.packageRowCount >= 3
            }, 5000)
            page.apiGet(page.baseUrl + "/test/reset", function(code, text) {})
            page.selectDestination(1)
            wait(120)
            page.openPackage("wifi")
            wait(120)
            page.requestRemoval()
            tryVerify(function() { return page.removalOpen === true }, 3000)
            verify(findChild(page, "removalDialog") !== null)
            page.confirmRemoval()
            tryVerify(function() {
                return page.notice.toLowerCase().indexOf("wifi") >= 0
            }, 3000)
            var seen = null
            page.apiGet(page.baseUrl + "/test/remove", function(code, text) {
                seen = JSON.parse(text)
            })
            wait(120)
            verify(seen !== null)
            verify(seen.remove !== null)
            compare(seen.remove.approve, true)
            compare(seen.remove.id, "wifi")

            // A migrated receipt returns a plan; the confirm must carry its
            // plan_id, consent_fp, warning code and warning id.
            page.openPackage("battery")
            wait(150)
            compare(page.selectedPackageId, "battery")
            compare(page.selectedPackage.id, "battery")
            page.requestRemoval()
            tryVerify(function() { return page.removalOpen === true }, 3000)
            compare(page.removalId, "battery")
            var removalDialog = findChild(page, "removalDialog")
            verify(removalDialog !== null)
            var removalScroll = findChild(removalDialog, "dialogBodyScroll")
            verify(removalScroll !== null)
            wait(150)
            verify(removalScroll.contentHeight > removalScroll.height)
            page.confirmRemoval()
            tryVerify(function() {
                return page.notice.toLowerCase().indexOf("battery") >= 0
            }, 3000)
            var seenBattery = null
            page.apiGet(page.baseUrl + "/test/remove", function(code, text) {
                seenBattery = JSON.parse(text)
            })
            wait(120)
            verify(seenBattery !== null)
            verify(seenBattery.remove !== null)
            compare(seenBattery.remove.id, "battery")
            compare(seenBattery.remove.plan_id, "plan-battery-1")
            compare(seenBattery.remove.consent_fp, "fp-battery")
            compare(seenBattery.remove.accept_warnings.length, 6)
            compare(seenBattery.remove.accept_warnings[0], "bundle.unsigned")
            compare(seenBattery.remove.accept_warnings.indexOf("remove.owner-data-preserve"), -1)
            compare(seenBattery.remove.accepted_warning_ids.length, 6)
            compare(seenBattery.remove.accepted_warning_ids[0], "warn-unsigned")
            compare(seenBattery.remove.accepted_warning_ids.indexOf("warn-owner"), -1)
            page.destroy()
        }

        function test_tile_still_renders() {
            var tile = tileComponent.createObject(testRoot, {"x": 0, "y": 0})
            verify(tile !== null)
            wait(80)
            compare(tile.width, 306)
            compare(tile.height, 249)
            capture(tile, "tile")
            tile.destroy()
        }

        // ---- issue #11: root shell OSK + prompt rendering -----------------

        function test_terminal_survives_syspopup_when_open() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18095",
                 "forcePreviewMode": true})
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            wait(160)
            page.openTerminalGate()
            wait(120)
            page.terminalAck = true
            page.beginTerminalHold()
            wait(760)
            verify(page.terminalOpen === true)

            // The stock OSK raises sysPopupShowing only once the command field
            // has focus; in that state the page must NOT close (issue #11).
            var input = findChild(page, "terminalInput")
            verify(input !== null)
            input.forceActiveFocus()
            wait(40)
            var termScreen = findChild(page, "terminalScreen")
            verify(termScreen !== null)
            verify(termScreen.inputFocused === true)
            AppHomeModel.sysPopupShowing = true
            wait(40)
            verify(page.terminalOpen === true)
            verify(page.visible === true)
            verify(page.enabled === true)
            AppHomeModel.sysPopupShowing = false
            wait(40)
            verify(page.terminalOpen === true)
            page.closeTerminal("test")
            wait(80)
            verify(page.terminalOpen === false)
            page.destroy()
        }

        function test_terminal_closes_on_non_osk_popup() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18095",
                 "forcePreviewMode": true})
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            wait(160)
            page.openTerminalGate()
            wait(120)
            page.terminalAck = true
            page.beginTerminalHold()
            wait(760)
            verify(page.terminalOpen === true)
            var termScreen = findChild(page, "terminalScreen")
            verify(termScreen !== null)
            verify(termScreen.inputFocused === false)

            // A system popup while the command field is not focused is not
            // the OSK: it must still close the page and its root shell.
            AppHomeModel.sysPopupShowing = true
            wait(40)
            verify(page.terminalOpen === false)
            verify(page.visible === false)
            AppHomeModel.sysPopupShowing = false
            wait(40)
            page.destroy()
        }

        function test_terminal_host_root_osk_exemption() {
            var host = terminalHostComponent.createObject(testRoot)
            verify(host !== null)
            var page = host.page
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            wait(160)
            page.openTerminalGate()
            wait(120)
            page.terminalAck = true
            page.beginTerminalHold()
            wait(760)
            verify(page.terminalOpen === true)
            var input = findChild(page, "terminalInput")
            verify(input !== null)
            input.forceActiveFocus()
            wait(40)
            verify(page.terminalOskActive === true)
            verify(host.scourgeTerminalOsk === true)
            AppHomeModel.sysPopupShowing = true
            wait(40)
            verify(host.enabled === true)
            verify(page.terminalOpen === true)
            AppHomeModel.sysPopupShowing = false
            wait(40)
            page.closeTerminal("test")
            wait(80)
            verify(page.terminalOskActive === false)
            verify(host.scourgeTerminalOsk === false)
            host.destroy()
        }

        function test_dim_bg_guard_checks_both_loaders() {
            AppHomeModel.sysPopupShowing = false
            var guard = dimGuardComponent.createObject(testRoot)
            verify(guard !== null)
            compare(guard.dimVisible, false)
            // Stock post-load state: current_loader points at the empty
            // loader2 while the visible loader1 owns the terminal OSK.
            AppHomeModel.sysPopupShowing = true
            wait(20)
            compare(guard.dimVisible, false)
            guard.setOsk(false)
            wait(20)
            // A real non-OSK system popup still dims and shields the page.
            compare(guard.dimVisible, true)
            AppHomeModel.sysPopupShowing = false
            wait(20)
            guard.destroy()
        }

        function test_terminal_emulator_cr_backspace_eraseline() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18095",
                 "forcePreviewMode": true})
            verify(page !== null)
            page.width = 1920
            page.height = 630

            // Prompt + command echo, then CR + ESC[K redraw (readline style).
            // Without emulation each redraw appends a duplicate prompt.
            page.termReset()
            page.termFeed("$ ls\r\n")
            page.termFeed("file1 file2\r\n")
            page.termFeed("$ ")
            compare(page.terminalText, "$ ls\nfile1 file2\n$ ")

            // Backspace handling: type "abc", then BS BS moves the cursor
            // back; ESC[K erases from the cursor to end of line.
            page.termReset()
            page.termFeed("$ abc")
            page.termFeed("\b\b")
            compare(page.terminalText, "$ abc")
            page.termFeed("\x1b[K")
            compare(page.terminalText, "$ a")

            // CR + ESC[K redraw: prompt is drawn once, not appended.
            page.termReset()
            page.termFeed("$ ls")
            page.termFeed("\r\x1b[K$ ls")
            compare(page.terminalText, "$ ls")

            // EL 1 blanks from the start through the cursor; EL 2 blanks the
            // line without moving the cursor.
            page.termReset()
            page.termFeed("abcdef")
            page.termFeed("\x1b[3D")  // cursor to column 3
            page.termFeed("\x1b[1K")
            compare(page.terminalText, "    ef")
            page.termReset()
            page.termFeed("abc")
            page.termFeed("\x1b[2K")
            compare(page.terminalText, "")

            // Cursor left + overwrite (VT semantics): "ac" -> "ab".
            page.termReset()
            page.termFeed("ac")
            page.termFeed("\x1b[D")  // cursor left
            page.termFeed("b")
            compare(page.terminalText, "ab")

            // ESC[2J clears the screen.
            page.termReset()
            page.termFeed("line1\r\nline2")
            page.termFeed("\x1b[2J")
            compare(page.terminalText, "")

            // Split escape sequence across feeds (pending buffer).
            page.termReset()
            page.termFeed("$ ab\x1b")
            page.termFeed("[D")
            page.termFeed("c")
            compare(page.terminalText, "$ ac")

            // More than the 500-row cap scrolls instead of overwriting the
            // last row; the newest output survives.
            page.termReset()
            for (var ln = 0; ln < 510; ln++)
                page.termFeed("row-" + ln + "-\r\n")
            verify(page.terminalText.indexOf("row-509-") >= 0)
            verify(page.terminalText.indexOf("row-0-") < 0)

            page.destroy()
        }

        function test_terminal_osk_toggle_and_send_button() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18095",
                 "forcePreviewMode": true})
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            wait(160)
            page.openTerminalGate()
            wait(120)
            page.terminalAck = true
            page.beginTerminalHold()
            wait(760)
            verify(page.terminalOpen === true)

            // OSK toggle button exists in the terminal header.
            var oskBtn = findChild(page, "terminalOskButton")
            verify(oskBtn !== null)

            // Send button exists in the input row.
            var sendBtn = findChild(page, "terminalSendButton")
            verify(sendBtn !== null)

            // toggleOsk function exists on the page.
            verify(typeof page.toggleOsk === "function")

            page.closeTerminal("test")
            wait(80)
            page.destroy()
        }

        function test_terminal_editing_keys_and_history() {
            var page = pageComponent.createObject(testRoot,
                {"x": 0, "y": 90, "baseUrl": "http://127.0.0.1:18095",
                 "forcePreviewMode": true})
            verify(page !== null)
            page.width = 1920
            page.height = 630
            page.open()
            wait(160)
            page.openTerminalGate()
            wait(120)
            page.terminalAck = true
            page.beginTerminalHold()
            wait(760)
            verify(page.terminalOpen === true)

            var screen = findChild(page, "terminalScreen")
            verify(screen !== null)
            var input = findChild(page, "terminalInput")
            verify(input !== null)

            // Left/Right and Back edit the local command line.
            screen.insertText("ls")
            compare(input.text, "ls")
            screen.handleKey("Left")
            screen.insertText("-")
            compare(input.text, "l-s")
            screen.handleKey("Back")
            compare(input.text, "ls")
            screen.handleKey("Right")
            screen.insertText(" -l")
            compare(input.text, "ls -l")

            // Enter/Send submits the line once and Up/Down walk history.
            screen.submitInput()
            compare(input.text, "")
            verify(screen.history.length === 1)
            compare(screen.history[0], "ls -l")
            screen.handleKey("Up")
            compare(input.text, "ls -l")
            screen.handleKey("Down")
            compare(input.text, "")

            // Tab is inserted on the same local line Enter submits.
            screen.insertText("ec")
            screen.handleKey("Tab")
            compare(input.text, "ec\t")
            screen.handleKey("Ctrl-C")
            compare(input.text, "")

            // Ctrl-C clears the local line (the page forwards ^C to the PTY).
            screen.insertText("sleep 99")
            screen.handleKey("Ctrl-C")
            compare(input.text, "")

            // In-page QWERTY caps show uppercase but type lowercase for shell
            // without stealing focus (which would raise the stock OSK).
            screen.insertKey("Q")
            compare(input.text, "q")
            verify(input.activeFocus === false)
            screen.handleKey("Ctrl-C")
            compare(input.text, "")

            page.closeTerminal("test")
            wait(80)
            page.destroy()
        }

        function capture(item, name) {
            wait(170)
            var done = false
            item.grabToImage(function(result) {
                done = result.saveToFile("/tmp/opencode/" + name + ".png")
            })
            tryVerify(function() { return done }, 5000)
        }

        // The overlay begins at the adapter's content origin (page y=90 on the
        // panel). Nothing in the page may paint above its own y=0.
        function assertNoDrawingAbove(item, depth) {
            if (depth > 8) return
            var kids = item.children
            if (!kids) return
            for (var i = 0; i < kids.length; i++) {
                var child = kids[i]
                if (child.visible === false) continue
                if (child.y < -0.5) fail("drawing above content origin: y=" + child.y)
                if (child.children && child.children.length > 0)
                    assertNoDrawingAbove(child, depth + 1)
            }
        }
    }
}
