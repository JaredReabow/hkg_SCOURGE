// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// SPIKE gate: a manifest entry that omits subtitle/glyph must not erase what
// the packaged tile declares, and an explicit empty string is not an override.
import QtQuick 6.0
import QtTest 1.0
import "stubs"

Item {
    id: testRoot
    width: 640
    height: 480

    property var activations: []

    TestEnv { id: env }

    Registry {
        id: probe
        source: env.metadataRegistryUrl
        qmlRoot: env.qmlRoot
        polling: false
    }

    Registry {
        id: emptyProbe
        qmlRoot: env.qmlRoot
        polling: false
    }

    AdapterTileDelegate {
        id: cell
        width: 306
        height: 249
        entry: probe.manifests.length > 0 ? probe.manifests[0] : null
        onActivated: function(entry) {
            testRoot.activations = testRoot.activations.concat([entry.id])
        }
    }

    TestCase {
        name: "AdapterMetadata"
        when: windowShown

        function init() {
            testRoot.activations = []
        }

        function waitForEntry() {
            tryCompare(probe, "revision", 1, 15000)
            verify(probe.error === "", "registry error: " + probe.error)
            tryVerify(function() {
                return probe.manifests.length === 1
            }, 5000)
            return probe.manifests[0]
        }

        function test_01_absent_entry_metadata_keeps_tile_values() {
            var entry = waitForEntry()
            verify(entry.subtitle === undefined,
                   "manifest without subtitle invented: " + entry.subtitle)
            verify(entry.glyph === undefined,
                   "manifest without glyph invented: " + entry.glyph)
            compare(entry.title, "Metadata Demo")

            tryVerify(function() {
                return cell.tileItem !== null && cell.generationVerified
            }, 5000)
            compare(cell.activationPending, false)
            compare(cell.loadError, "")

            var tile = cell.tileItem
            compare(tile.title, "Metadata Demo")
            compare(tile.subtitle, "Experimental")
            compare(tile.glyph, "X")
            compare(tile.qmlGeneration, 1)

            mouseClick(tile, 40, 40)
            tryVerify(function() { return testRoot.activations.length === 1 }, 5000)
            compare(testRoot.activations[0], "metadata-demo")
        }

        function test_02_empty_entry_metadata_is_not_an_override() {
            var doc = {
                schema: 1,
                revision: 1,
                manifests: [{
                    id: "metadata-demo",
                    display_name: "Metadata Demo",
                    subtitle: "",
                    glyph: "",
                    order: 10,
                    tile_qml: "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/metadata-demo/Tile.qml",
                    page_qml: "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/metadata-demo/Page.qml",
                    qml_generation: 1
                }]
            }
            verify(emptyProbe.applyText(JSON.stringify(doc)))
            compare(emptyProbe.error, "")
            var entry = emptyProbe.manifests[0]
            verify(entry.subtitle === undefined,
                   "empty subtitle was preserved as an override")
            verify(entry.glyph === undefined,
                   "empty glyph was preserved as an override")
        }
    }
}
