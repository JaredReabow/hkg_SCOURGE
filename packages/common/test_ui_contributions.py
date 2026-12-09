#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Tests for the shared ui.contributions@1 contract validator."""
from __future__ import annotations

import copy
import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import ui_contributions as contract  # noqa: E402


HASH = "0123456789abcdef" * 4
PORTS = {"tweaks-core": 8091}
GRANTS = {"tweaks.night-mode": {"tweaks-core"}}
PACKAGES = {"tweaks.night-mode", "tweaks-core", "scourge-wifi-client"}
ZONES = {"Europe/Amsterdam", "Europe/Dublin", "UTC"}
FILES = {
    "tweaks.night-mode": {"zones.json": HASH},
    "scourge-wifi-client": {
        "scourge-packages/scourge-wifi-client/Page.qml": HASH,
        "scourge-packages/scourge-wifi-client/component/Row.qml": HASH,
    },
}


def toggle(control_id: str = "night-mode.cluster", **extra) -> dict:
    value = {
        "id": control_id,
        "kind": "toggle",
        "title": "Cluster night mode",
        "order": 10,
        "default": True,
        "apply": {"kind": "http", "service": "tweaks-core"},
    }
    value.update(extra)
    return value


def slider(control_id: str = "disclaimer.timeout") -> dict:
    return {
        "id": control_id,
        "kind": "slider",
        "title": "Disclaimer delay",
        "order": 20,
        "min": 1000,
        "max": 10000,
        "step": 250,
        "base": 1000,
        "unit": "ms",
        "default": 2000,
        "apply": {"kind": "http", "service": "tweaks-core"},
    }


def tweaks_descriptor(controls=None) -> dict:
    return {
        "contract": contract.CONTRACT,
        "schema": 1,
        "host": "tweaks",
        "host_abi": "ui.host.tweaks@1",
        "package": "tweaks.night-mode",
        "type": "control",
        "controls": controls if controls is not None else [toggle()],
    }


def page_descriptor(package: str = "scourge-wifi-client", page_id: str = "wifi") -> dict:
    return {
        "contract": contract.CONTRACT,
        "schema": 1,
        "host": "network",
        "host_abi": "ui.host.network@1",
        "package": package,
        "type": "page",
        "contributions": [
            {
                "id": page_id,
                "type": "page",
                "title": "WiFi",
                "order": 10,
                "path": f"scourge-packages/{package}/Page.qml",
                "sha256": HASH,
                "generation": "2026-12-09T00:00:00Z",
                "imports": [
                    {
                        "path": f"scourge-packages/{package}/component/Row.qml",
                        "sha256": HASH,
                    }
                ],
            }
        ],
    }


def valid(doc: dict, **overrides) -> list[str]:
    params = dict(
        package_ports=PORTS,
        package_files=FILES,
        service_grants=GRANTS,
        installed_packages=PACKAGES,
        available_hosts={"tweaks"},
        timezone_catalog=ZONES,
    )
    if doc.get("host") == "network":
        params["available_hosts"] = {"network"}
    params.update(overrides)
    return contract.validate_descriptor(doc, **params)


class Base(unittest.TestCase):
    def assert_error(self, errors: list[str], needle: str) -> None:
        self.assertTrue(
            any(needle in error for error in errors),
            f"missing {needle!r} in {errors!r}",
        )


class DescriptorTests(Base):
    def test_valid_control_descriptor(self) -> None:
        self.assertEqual(valid(tweaks_descriptor()), [])

    def test_valid_page_descriptor(self) -> None:
        self.assertEqual(
            valid(page_descriptor(), available_hosts={"network"}), []
        )

    def test_contract_and_host_abi_are_exact(self) -> None:
        bad = tweaks_descriptor()
        bad["contract"] = "ui.contributions@2"
        self.assert_error(valid(bad), "contract")

        bad = tweaks_descriptor()
        bad["host_abi"] = "ui.host.tweaks@2"
        self.assert_error(valid(bad), "exact supported ABI")

    def test_host_type_capabilities_are_not_interchangeable(self) -> None:
        bad = tweaks_descriptor()
        bad["type"] = "page"
        bad["contributions"] = page_descriptor()["contributions"]
        bad.pop("controls")
        self.assert_error(valid(bad), "accepts control")

        bad = page_descriptor()
        bad["type"] = "control"
        bad["controls"] = [toggle()]
        bad.pop("contributions")
        self.assert_error(valid(bad), "accepts page")

    def test_unknown_fields_are_rejected(self) -> None:
        bad = tweaks_descriptor()
        bad["provider"] = "legacy"
        self.assert_error(valid(bad), "unknown field")

        bad = tweaks_descriptor()
        bad["controls"][0]["script"] = "reboot"
        self.assert_error(valid(bad), "unknown field")

    def test_optional_text_rejects_explicit_null(self) -> None:
        bad = tweaks_descriptor()
        bad["description"] = None
        self.assert_error(valid(bad), "description must be a string")

        bad = tweaks_descriptor()
        bad["controls"][0]["description"] = None
        self.assert_error(valid(bad), "description must be a string")

        bad = tweaks_descriptor()
        bad["controls"][0]["group"] = None
        self.assert_error(valid(bad), "group must be a string")

        bad = page_descriptor()
        bad["contributions"][0]["description"] = None
        self.assert_error(valid(bad), "description must be a string")

    def test_duplicate_control_id_inside_descriptor(self) -> None:
        bad = tweaks_descriptor([toggle(), toggle()])
        self.assert_error(valid(bad), "duplicate control id")

    def test_duplicate_host_id_across_packages_is_blocked(self) -> None:
        first = tweaks_descriptor()
        second = tweaks_descriptor()
        second["package"] = "tweaks.deep-red"
        errors = contract.validate_registry(
            [first, second], host="tweaks", state_revision="rev-1",
            package_ports=PORTS, service_grants={
                "tweaks.night-mode": {"tweaks-core"},
                "tweaks.deep-red": {"tweaks-core"},
            }, installed_packages=PACKAGES | {"tweaks.deep-red"},
            available_hosts={"tweaks"}, package_files=FILES,
        )
        self.assert_error(errors, "duplicate (tweaks, 'night-mode.cluster')")

    def test_duplicate_page_id_across_packages_is_blocked(self) -> None:
        first = page_descriptor("scourge-wifi-client", "wifi")
        second = page_descriptor("scourge-airplay", "wifi")
        errors = contract.validate_registry(
            [first, second], host="network", state_revision="rev-1",
            installed_packages=PACKAGES | {"scourge-airplay"},
            available_hosts={"network"},
        )
        self.assert_error(errors, "duplicate (network, 'wifi')")

    def test_cross_host_same_id_is_not_a_duplicate(self) -> None:
        control = tweaks_descriptor()
        page = page_descriptor(page_id="night-mode.cluster")
        self.assertEqual(
            contract.validate_registry(
                [control], host="tweaks", state_revision="rev-1",
                package_ports=PORTS, service_grants=GRANTS,
                installed_packages=PACKAGES, available_hosts={"tweaks"},
                package_files=FILES,
            ),
            [],
        )
        self.assertEqual(
            contract.validate_registry(
                [page], host="network", state_revision="rev-1",
                package_files=FILES, installed_packages=PACKAGES,
                available_hosts={"network"},
            ),
            [],
        )

    def test_installed_package_and_host_are_checked(self) -> None:
        errors = valid(
            tweaks_descriptor(),
            installed_packages={"tweaks-core"},
            available_hosts={"network"},
        )
        self.assert_error(errors, "is not installed")

    def test_registry_state_revision_is_required(self) -> None:
        self.assert_error(
            contract.validate_registry(
                [tweaks_descriptor()], host="tweaks",
                package_ports=PORTS, service_grants=GRANTS,
                installed_packages=PACKAGES, available_hosts={"tweaks"},
            ),
            "state_revision is required",
        )
        self.assertEqual(
            contract.validate_registry(
                [tweaks_descriptor()], host="tweaks", state_revision="rev-1",
                package_ports=PORTS, service_grants=GRANTS,
                installed_packages=PACKAGES, available_hosts={"tweaks"},
            ),
            [],
        )

    def test_registry_document_is_validated(self) -> None:
        doc = {
            "contract": contract.CONTRACT,
            "schema": 1,
            "host": "tweaks",
            "state_revision": "rev-1",
            "descriptors": [tweaks_descriptor()],
        }
        self.assertEqual(
            contract.validate_registry_document(
                doc, host="tweaks", package_ports=PORTS,
                service_grants=GRANTS, installed_packages=PACKAGES,
                available_hosts={"tweaks"}, package_files=FILES,
            ),
            [],
        )
        bad = copy.deepcopy(doc)
        bad["state_revision"] = ""
        self.assert_error(
            contract.validate_registry_document(bad, host="tweaks"),
            "state_revision",
        )
        bad = copy.deepcopy(doc)
        bad["descriptors"] = [tweaks_descriptor([slider(), toggle()])]
        self.assert_error(
            contract.validate_registry_document(
                bad, host="tweaks", package_ports=PORTS,
                service_grants=GRANTS, installed_packages=PACKAGES,
                available_hosts={"tweaks"}, package_files=FILES,
            ),
            "sort order",
        )

    def manager_document(self, *, generation: int = 7, descriptors=None, tombstones=None) -> dict:
        """A document in the exact shape the manager publishes (docs/26 §3)."""
        descriptor = tweaks_descriptor()
        descriptor["owner"] = {
            "package": "tweaks.night-mode",
            "manifest_sha256": HASH,
            "generation": generation,
        }
        return {
            "contract": contract.CONTRACT,
            "schema": 1,
            "host": "tweaks",
            "state_revision": str(generation),
            "descriptors": descriptors if descriptors is not None else [descriptor],
            "tombstones": tombstones if tombstones is not None else [],
        }

    def check_document(self, document: dict, **kwargs) -> list[str]:
        return contract.validate_registry_document(
            document,
            host=document.get("host", "tweaks"),
            package_ports=kwargs.get("package_ports", PORTS),
            service_grants=kwargs.get("service_grants", GRANTS),
            installed_packages=kwargs.get("installed_packages", PACKAGES),
            available_hosts=kwargs.get("available_hosts", {"tweaks"}),
            package_files=kwargs.get("package_files", FILES),
        )

    def test_manager_published_document_with_owner_and_tombstones_validates(self) -> None:
        tombstone = {
            "host": "tweaks",
            "id": "old.cluster",
            "prior_package": "tweaks.night-mode",
            "prior_generation": 6,
            "reason": "transferred",
        }
        self.assertEqual(self.check_document(self.manager_document(tombstones=[tombstone])), [])

    def test_owner_must_match_the_descriptor_package(self) -> None:
        document = self.manager_document()
        document["descriptors"][0]["owner"]["package"] = "tweaks.deep-red"
        self.assert_error(
            self.check_document(document), "is not the descriptor's package"
        )

    def test_owner_generation_must_match_state_revision(self) -> None:
        document = self.manager_document()
        document["descriptors"][0]["owner"]["generation"] = 6
        self.assert_error(self.check_document(document), "does not match state_revision")
        document["descriptors"][0]["owner"]["generation"] = "7"
        self.assert_error(self.check_document(document), "non-negative integer")

    def test_owner_manifest_hash_is_strict_but_may_be_legacy_empty(self) -> None:
        document = self.manager_document()
        document["descriptors"][0]["owner"]["manifest_sha256"] = "ABC"
        self.assert_error(self.check_document(document), "lowercase sha256")
        document["descriptors"][0]["owner"]["manifest_sha256"] = ""
        self.assertEqual(self.check_document(document), [])
        document["descriptors"][0]["owner"]["provider"] = "legacy"
        self.assert_error(self.check_document(document), "owner: unknown field")

    def test_manifest_descriptor_still_rejects_an_owner_block(self) -> None:
        bad = tweaks_descriptor()
        bad["owner"] = {
            "package": "tweaks.night-mode",
            "manifest_sha256": HASH,
            "generation": 7,
        }
        # A package manifest keeps rejecting it; a published registry entry
        # accepts the very same descriptor because the manager derived it.
        self.assert_error(valid(bad), "unknown field")
        self.assertEqual(
            contract.validate_descriptor(
                bad, expected_host="tweaks", registry=True, generation=7,
            ),
            [],
        )

    def test_tombstone_must_not_overlap_the_live_owner(self) -> None:
        tombstone = {
            "host": "tweaks",
            "id": "night-mode.cluster",
            "prior_package": "tweaks.night-mode",
            "prior_generation": 6,
            "reason": "removed",
        }
        self.assert_error(
            self.check_document(self.manager_document(tombstones=[tombstone])),
            "is live for 'tweaks.night-mode' and tombstoned",
        )

    def test_expired_tombstone_is_rejected(self) -> None:
        tombstone = {
            "host": "tweaks",
            "id": "old.cluster",
            "prior_package": "tweaks.old",
            "prior_generation": 3,
            "reason": "removed",
        }
        self.assert_error(
            self.check_document(self.manager_document(generation=7, tombstones=[tombstone])),
            "expired at generation 7",
        )
        tombstone["prior_generation"] = 5
        self.assertEqual(
            self.check_document(self.manager_document(generation=7, tombstones=[tombstone])),
            [],
        )

    def test_tombstone_shape_is_strict(self) -> None:
        good = {
            "host": "tweaks",
            "id": "old.cluster",
            "prior_package": "tweaks.old",
            "prior_generation": 6,
            "reason": "removed",
        }
        for field, value, needle in (
            ("host", "network", "does not match the requested host"),
            ("id", "Bad Id", "invalid id"),
            ("prior_package", "", "invalid prior_package"),
            ("prior_generation", -1, "non-negative integer"),
            ("reason", "expired", "reason must be one of"),
        ):
            bad = dict(good)
            bad[field] = value
            self.assert_error(
                self.check_document(self.manager_document(tombstones=[bad])), needle
            )
        extra = dict(good)
        extra["owner"] = "nope"
        self.assert_error(
            self.check_document(self.manager_document(tombstones=[extra])),
            "tombstones[0]: unknown field",
        )
        missing = dict(good)
        missing.pop("reason")
        self.assert_error(
            self.check_document(self.manager_document(tombstones=[missing])),
            "missing field",
        )
        self.assert_error(
            self.check_document(self.manager_document(tombstones=[good, good])),
            "duplicate tombstone",
        )

    def test_registry_filename_and_sort_key(self) -> None:
        self.assertEqual(contract.registry_filename("tweaks"), "tweaks.json")
        self.assertEqual(contract.registry_filename("network"), "network.json")
        self.assertEqual(contract.REGISTRY_SORT, ("host", "order", "package", "id"))


class ControlKindTests(Base):
    def test_slider_is_strict_bounded_integer(self) -> None:
        doc = tweaks_descriptor([slider()])
        self.assertEqual(valid(doc), [])
        for field, value, needle in (
            ("step", 0, "positive integer"),
            ("default", 2001, "align"),
            ("default", 2000.0, "must be an integer"),
            ("base", 500, "base"),
            ("min", 1000.0, "must be an integer"),
        ):
            bad = copy.deepcopy(doc)
            bad["controls"][0][field] = value
            self.assert_error(valid(bad), needle)

    def test_disclaimer_zero_sentinel_is_rejected(self) -> None:
        bad = tweaks_descriptor([slider()])
        bad["controls"][0]["min"] = 0
        bad["controls"][0]["base"] = 0
        bad["controls"][0]["default"] = 0
        errors = valid(bad)
        self.assert_error(errors, "disclaimer.timeout min must be 1000")
        self.assert_error(errors, "disclaimer.timeout base must be 1000")

    def test_select_uses_stable_option_ids(self) -> None:
        control = {
            "id": "profile",
            "kind": "select",
            "title": "Profile",
            "order": 30,
            "options": [
                {"id": "profile_a", "label": "A"},
                {"id": "profile_b", "label": "B"},
            ],
            "default": "profile_a",
            "apply": {"kind": "http", "service": "tweaks-core"},
        }
        self.assertEqual(valid(tweaks_descriptor([control])), [])
        bad = copy.deepcopy(control)
        bad["default"] = "profile_c"
        self.assert_error(valid(tweaks_descriptor([bad])), "default must match")
        bad = copy.deepcopy(control)
        bad["options"][0]["id"] = "Profile A"
        self.assert_error(valid(tweaks_descriptor([bad])), "stable identifier")

    def test_timezone_requires_catalog_and_receipt_hash(self) -> None:
        control = {
            "id": "auto-dst.zone",
            "kind": "timezone",
            "title": "DST zone",
            "order": 40,
            "default": "Europe/Amsterdam",
            "options_file": "zones.json",
            "options_sha256": HASH,
            "apply": {"kind": "http", "service": "tweaks-core"},
        }
        doc = tweaks_descriptor([control])
        self.assertEqual(valid(doc), [])
        self.assert_error(valid(doc, timezone_catalog=None), "installed IANA catalog")
        self.assert_error(valid(doc, package_files=None), "package_files is required")
        self.assert_error(
            valid(doc, package_files={"tweaks.night-mode": {"zones.json": "a" * 64}}),
            "does not match",
        )
        bad = copy.deepcopy(doc)
        bad["controls"][0]["default"] = "Mars/Olympus"
        self.assert_error(valid(bad), "not in the installed catalog")

    def test_action_has_no_value(self) -> None:
        control = {
            "id": "night-mode.identify-front",
            "kind": "action",
            "title": "Identify front display",
            "order": 50,
            "confirm": "Tint the front display for 3 seconds?",
            "apply": {"kind": "http", "service": "tweaks-core"},
        }
        self.assertEqual(valid(tweaks_descriptor([control])), [])
        bad = copy.deepcopy(control)
        bad["default"] = True
        self.assert_error(valid(tweaks_descriptor([bad])), "unknown field")


class ApplyMappingTests(Base):
    def test_descriptor_cannot_supply_a_url_or_control_path(self) -> None:
        bad = tweaks_descriptor()
        bad["controls"][0]["apply"]["url"] = "http://127.0.0.1:8091/control/x"
        self.assert_error(valid(bad), "unknown apply field")
        bad = tweaks_descriptor()
        bad["controls"][0]["apply"]["control"] = "other"
        self.assert_error(valid(bad), "unknown apply field")

    def test_service_must_be_granted_installed_and_port_declared(self) -> None:
        bad = tweaks_descriptor()
        bad["controls"][0]["apply"]["service"] = "missing-service"
        self.assert_error(valid(bad), "not granted")
        self.assert_error(valid(tweaks_descriptor(), service_grants={}), "not granted")
        self.assert_error(valid(tweaks_descriptor(), package_ports={}), "no valid HTTP port")

    def test_platform_resolves_loopback_transport(self) -> None:
        apply = tweaks_descriptor()["controls"][0]["apply"]
        self.assertEqual(
            contract.resolve_apply_url("night-mode.cluster", apply, PORTS),
            "http://127.0.0.1:8091/control/night-mode.cluster",
        )
        for bad in ("../escape", "a?x=1", "a#frag", "a/b", ""):
            with self.assertRaises(ValueError):
                contract.resolve_apply_url(bad, apply, PORTS)
        for bad in ("../escape", "a?x=1", "a#frag", "a/b", ""):
            with self.assertRaisesRegex(ValueError, "invalid control id"):
                contract.resolve_apply_url(bad, apply, PORTS)


class ApplyTests(Base):
    def apply(self, **overrides):
        doc = overrides.pop("doc", tweaks_descriptor())
        control_id = overrides.pop("control_id", "night-mode.cluster")
        params = dict(
            host="tweaks",
            state_revision="rev-1",
            current_state_revision="rev-1",
            vehicle_state="parked",
            value=False,
            package_ports=PORTS,
            package_files=FILES,
            service_grants=GRANTS,
            installed_packages=PACKAGES,
            available_hosts={"tweaks"},
            timezone_catalog=ZONES,
        )
        params.update(overrides)
        return contract.validate_apply(doc, control_id, **params)

    def test_valid_toggle_apply(self) -> None:
        self.assertEqual(self.apply(), [])

    def test_value_and_run_are_mutually_exclusive(self) -> None:
        self.assert_error(self.apply(value=False, run=True), "mutually exclusive")

    def test_host_and_install_evidence_are_required(self) -> None:
        self.assert_error(self.apply(host="network"), "does not match")
        self.assert_error(self.apply(installed_packages=None), "installed_packages is required")
        self.assert_error(self.apply(available_hosts=None), "available_hosts is required")
        self.assert_error(self.apply(service_grants=None), "service_grants is required")
        self.assert_error(self.apply(package_ports=None), "package_ports is required")
        self.assert_error(self.apply(installed_packages={"tweaks-core"}), "not installed")

    def test_stale_revision_and_parked_gate(self) -> None:
        self.assert_error(self.apply(state_revision="rev-0"), "stale")
        self.assert_error(self.apply(vehicle_state="driving"), "not parked")
        self.assert_error(self.apply(vehicle_state="unknown"), "unknown")
        self.assert_error(self.apply(vehicle_state=1), "unknown")

    def test_allow_driving_still_fails_closed_on_unknown(self) -> None:
        doc = tweaks_descriptor([toggle(allow_driving=True)])
        self.assertEqual(self.apply(doc=doc, vehicle_state="driving"), [])
        self.assert_error(self.apply(doc=doc, vehicle_state="unknown"), "unknown")

    def test_value_types_are_strict(self) -> None:
        self.assert_error(self.apply(value="yes"), "toggle value")
        self.assert_error(self.apply(value=1), "toggle value")

    def test_slider_apply_is_integer_and_aligned(self) -> None:
        doc = tweaks_descriptor([slider()])
        self.assertEqual(self.apply(doc=doc, control_id="disclaimer.timeout", value=2000), [])
        self.assert_error(self.apply(doc=doc, control_id="disclaimer.timeout", value=2001), "align")
        self.assert_error(self.apply(doc=doc, control_id="disclaimer.timeout", value=2000.0), "integer")

    def test_apply_request_body(self) -> None:
        self.assertEqual(
            contract.validate_apply_request(
                {"host": "tweaks", "state_revision": "rev-1", "value": True},
                host="tweaks", control_id="night-mode.cluster",
            ),
            [],
        )
        self.assert_error(
            contract.validate_apply_request(
                {"host": "network", "state_revision": "rev-1", "value": True},
                host="tweaks",
            ),
            "host is missing or does not match",
        )
        self.assert_error(
            contract.validate_apply_request(
                {"host": "tweaks", "state_revision": "rev-1", "value": True, "run": True},
                host="tweaks",
            ),
            "exactly one",
        )



class ResponseTests(Base):
    def response(self, **overrides):
        value = {
            "host": "tweaks",
            "id": "night-mode.cluster",
            "state_revision": "rev-2",
            "status": "applied",
            "value": True,
        }
        value.update(overrides)
        return contract.validate_apply_response(
            value, host="tweaks", control=toggle()
        )

    def test_confirmed_value_is_required_and_typed(self) -> None:
        self.assertEqual(self.response(), [])
        self.assert_error(self.response(value="yes"), "toggle value")
        missing = {
            "host": "tweaks",
            "id": "night-mode.cluster",
            "state_revision": "rev-2",
            "status": "applied",
        }
        self.assert_error(
            contract.validate_apply_response(
                missing, host="tweaks", control=toggle()
            ),
            "value is required",
        )
        self.assert_error(self.response(redirect="http://example.com"), "unknown field")

    def test_action_response_has_no_value_and_error_requires_text(self) -> None:
        action = {
            "id": "night-mode.identify-front",
            "kind": "action",
            "title": "Identify",
            "order": 1,
            "confirm": "Continue?",
            "apply": {"kind": "http", "service": "tweaks-core"},
        }
        ok = {
            "host": "tweaks",
            "id": "night-mode.identify-front",
            "state_revision": "rev-2",
            "status": "applied",
        }
        self.assertEqual(
            contract.validate_apply_response(ok, host="tweaks", control=action), []
        )
        self.assert_error(
            contract.validate_apply_response(
                {**ok, "value": True}, host="tweaks", control=action
            ),
            "must not carry a value",
        )
        self.assert_error(
            contract.validate_apply_response(
                {"host": "tweaks", "id": "night-mode.cluster",
                 "state_revision": "rev-2", "status": "error", "error": ""},
                host="tweaks", control=toggle(),
            ),
            "non-empty error message",
        )


class PageTests(Base):
    def test_page_and_import_hashes_match_the_receipt(self) -> None:
        bad = page_descriptor()
        bad["contributions"][0]["sha256"] = "a" * 64
        self.assert_error(valid(bad), "Page.qml sha256 does not match")

        bad = page_descriptor()
        bad["contributions"][0]["imports"][0]["sha256"] = "a" * 64
        self.assert_error(valid(bad), "import sha256 does not match")

    def test_page_and_import_require_receipt_entries(self) -> None:
        doc = page_descriptor()
        package = doc["package"]
        self.assert_error(
            valid(doc, package_files=None),
            "package_files is required to verify the page receipt",
        )
        self.assert_error(valid(doc, package_files={}), "has no file receipt")
        self.assert_error(
            valid(doc, package_files={package: {}}),
            "Page.qml is not in the package receipt",
        )
        page = doc["contributions"][0]["path"]
        self.assert_error(
            valid(doc, package_files={package: {page: HASH}}),
            "import is not in the package receipt",
        )

    def test_page_path_hash_generation_and_imports(self) -> None:
        bad = page_descriptor()
        bad["contributions"][0]["path"] = "/tmp/Page.qml"
        self.assert_error(valid(bad), "path must be exactly")

        bad = page_descriptor()
        bad["contributions"][0]["sha256"] = "abc"
        self.assert_error(valid(bad), "sha256")

        bad = page_descriptor()
        bad["contributions"][0]["imports"][0]["path"] = "scourge-packages/other/X.qml"
        self.assert_error(valid(bad), "package-owned")

    def test_one_page_per_package_across_descriptors(self) -> None:
        first = page_descriptor("scourge-wifi-client", "wifi")
        second = page_descriptor("scourge-wifi-client", "wifi2")
        errors = contract.validate_registry(
            [first, second], host="network", state_revision="rev-1",
            package_files=FILES, installed_packages=PACKAGES,
            available_hosts={"network"},
        )
        self.assert_error(errors, "more than one page")

    def test_one_page_and_no_duplicate_or_self_imports(self) -> None:
        two = page_descriptor()
        two["contributions"].append(copy.deepcopy(two["contributions"][0]))
        two["contributions"][1]["id"] = "wifi2"
        self.assert_error(valid(two), "exceeds 1 entries")

        bad = page_descriptor()
        bad["contributions"][0]["imports"] = [
            {
                "path": "scourge-packages/scourge-wifi-client/Page.qml",
                "sha256": HASH,
            }
        ]
        self.assert_error(valid(bad), "must not import itself")

        bad = page_descriptor()
        bad["contributions"][0]["imports"] = [
            {"path": "scourge-packages/scourge-wifi-client/X.qml", "sha256": HASH},
            {"path": "scourge-packages/scourge-wifi-client/X.qml", "sha256": "b" * 64},
        ]
        self.assert_error(valid(bad), "duplicate import path")


class SchemaTests(Base):
    def test_schema_matches_runtime_constants_and_shape(self) -> None:
        schema = json.loads(
            Path(__file__).with_name("ui-contributions.schema.json").read_text(
                encoding="utf-8"
            )
        )
        self.assertEqual(contract.DESCRIPTOR_SOURCE, "ui/contributions.json")
        self.assertEqual(tuple(schema["$defs"]["controlKind"]["enum"]), contract.CONTROL_KINDS)
        self.assertEqual(tuple(schema["$defs"]["host"]["enum"]), tuple(contract.HOSTS))
        self.assertEqual(schema["$defs"]["apply"]["required"], ["kind", "service"])
        network = next(
            b for b in schema["oneOf"]
            if b["properties"]["host"].get("const") == "network"
        )
        self.assertEqual(network["properties"]["contributions"]["maxItems"], 1)
        self.assertNotIn("maxItems", schema["$defs"]["page"])
        self.assertIn("applyRequest", schema["$defs"])
        self.assertIn("registryDocument", schema["$defs"])
        self.assertIn("base", schema["$defs"]["control"]["properties"])
        self.assertIn("imports", schema["$defs"]["page"]["properties"])
        for clause in schema["$defs"]["control"]["allOf"]:
            self.assertIn("not", clause["then"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
