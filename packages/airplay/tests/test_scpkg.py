#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline checks for the draft schema-2 AirPlay .scpkg bundles.

Uses fake first-party binaries and --allow-unsigned, so it needs neither the
Rust toolchain, the vendor rootfs nor a signing key. It checks the docs/25
schema-2 manifest shape, package paths, fresh-install prior, service semantics,
both variants, the absence of the legacy installer, and an Ed25519 round trip.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/build_scpkg.py"

PATHS = {
    "airplay": {
        "component": "app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay",
        "page": "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay",
        "bin": "app/share/scourge/packages/airplay/bin",
        "config": "app/share/scourge/packages/airplay/airplay.json.example",
        "licenses": "app/share/scourge/packages/airplay/licenses",
        "service": "etc/systemd/system/airplay-receiver.service",
        "data": "/rw_data/airplay",
        "unit": "airplay-receiver.service",
    },
    "airplay-owner-override": {
        "component": "app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay-owner-override",
        "page": "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay-owner-override",
        "bin": "app/share/scourge/packages/airplay-owner-override/bin",
        "config": "app/share/scourge/packages/airplay-owner-override/airplay.json.example",
        "licenses": "app/share/scourge/packages/airplay-owner-override/licenses",
        "service": "etc/systemd/system/airplay-owner-override.service",
        "data": "/rw_data/airplay-owner-override",
        "unit": "airplay-owner-override.service",
    },
}

QML_COMPONENT = ("app/share/AppHomeScreen/qml_eco3.0/component/"
                 "scourge-packages/airplay")
QML_PAGE = ("app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
            "scourge-packages/airplay")
BIN_DIR = "app/share/scourge/packages/airplay/bin"
CONFIG = "app/share/scourge/packages/airplay/airplay.json.example"
SERVICE = "etc/systemd/system/airplay-receiver.service"


FORBIDDEN_NAMES = (
    "patch_advanced.sh",
    "run_stuff.sh",
    "run_stuff_restore.sh",
    "run_stuff_diag.sh",
    "manifest.md5",
    "AirPlayPage.qml",
    "AirPlayTile.qml",
    "airplay-receiver.legacy.service",
)

FORBIDDEN_TEXT = (
    "patch_advanced",
    "run_stuff",
    "manifest.md5",
    "/rw_data/airplay/bin",
    "AIRPLAY_PAYLOAD_260128",
    "Wants=carplay_mdnsd.service",
    "Restart=always",
)


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def qml_code(text: str) -> str:
    """Strip QML comments so static gates only see executable code.

    String-aware: `//` inside a URL literal is code, not a comment. The page
    has no regex literals, so quotes and backslash escapes are enough here.
    """
    out: list[str] = []
    quote = ""
    i = 0
    while i < len(text):
        char = text[i]
        nxt = text[i + 1] if i + 1 < len(text) else ""
        if quote:
            out.append(char)
            if char == "\\" and nxt:
                out.append(nxt)
                i += 2
                continue
            if char == quote:
                quote = ""
            i += 1
        elif char in "\"'":
            quote = char
            out.append(char)
            i += 1
        elif char == "/" and nxt == "/":
            i += 2
            while i < len(text) and text[i] != "\n":
                i += 1
        elif char == "/" and nxt == "*":
            i += 2
            while i + 1 < len(text) and not (text[i] == "*" and text[i + 1] == "/"):
                i += 1
            i += 2
        else:
            out.append(char)
            i += 1
    return "".join(out)


def repo_version() -> str:
    text = (ROOT / "app/Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        raise AssertionError("version not found in app/Cargo.toml")
    return match.group(1)


def read_bundle(path: Path):
    with tarfile.open(path, "r:gz") as archive:
        members = {}
        infos = {}
        for member in archive.getmembers():
            infos[member.name] = member
            if member.isfile():
                handle = archive.extractfile(member)
                assert handle is not None
                members[member.name] = handle.read()
    return json.loads(members["manifest.json"]), members, infos


def build_env(bin_dir: Path) -> dict[str, str]:
    env = os.environ.copy()
    env.pop("SCOURGE_SIGNING_KEY", None)
    env["AIRPLAY_RECEIVER_BIN"] = str(bin_dir / "airplay-receiver")
    env["AIRPLAY_OWNER_RECEIVER_BIN"] = str(bin_dir / "airplay-receiver")
    env["AIRPLAY_SUPERVISOR_BIN"] = str(bin_dir / "airplay-supervisor")
    env["AIRPLAY_HELPER_BIN"] = str(bin_dir / "airplay-helper")
    env["AIRPLAY_AUDIO_BIN"] = str(bin_dir / "airplay-audio")
    return env


class ScpkgTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = tempfile.TemporaryDirectory(prefix="airplay-scpkg-test.")
        cls.work = Path(cls.tmp.name)
        cls.bin_dir = cls.work / "fake-bin"
        cls.bin_dir.mkdir()
        for name in ("airplay-receiver", "airplay-supervisor",
                     "airplay-helper", "airplay-audio"):
            path = cls.bin_dir / name
            path.write_text(f"#!/bin/sh\n# fake {name}\nexit 0\n", encoding="utf-8")
            path.chmod(0o755)

        cls.out = cls.work / "out"
        cls.env = build_env(cls.bin_dir)
        cls.version = repo_version()
        subprocess.run(
            [sys.executable, str(SCRIPT), "--allow-unsigned", "--no-build",
             "--out", str(cls.out)],
            cwd=ROOT, env=cls.env, check=True, capture_output=True, text=True,
        )
        cls.normal_bundle = cls.out / f"airplay-{cls.version}.scpkg"
        cls.override_bundle = cls.out / f"airplay-owner-override-{cls.version}.scpkg"
        cls.normal, cls.normal_members, cls.normal_infos = read_bundle(
            cls.normal_bundle)
        cls.override, cls.override_members, cls.override_infos = read_bundle(
            cls.override_bundle)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp.cleanup()

    def files_by_destination(self, manifest: dict) -> dict[str, dict]:
        return {entry["destination"]: entry for entry in manifest["files"]}

    def paths(self, manifest: dict) -> dict[str, str]:
        return PATHS[manifest["id"]]

    def required_targets(self, manifest: dict) -> set[str]:
        p = self.paths(manifest)
        targets = {
            f"/{p['component']}/Tile.qml",
            f"/{p['component']}/assets/airplay_icon_n.png",
            f"/{p['component']}/assets/airplay_icon_d.png",
            f"/{p['page']}/Page.qml",
            f"/{p['bin']}/airplay-receiver",
            f"/{p['bin']}/airplay-helper",
            f"/{p['config']}",
            f"/{p['licenses']}/THIRD_PARTY_NOTICES.md",
            f"/{p['service']}",
        }
        if manifest["id"] == "airplay":
            targets.add(f"/{p['bin']}/airplay-supervisor")
            targets.add(f"/{p['bin']}/airplay-firewall.sh")
        return targets

    def test_bundles_and_sidecars_exist(self) -> None:
        for bundle in (self.normal_bundle, self.override_bundle):
            self.assertTrue(bundle.is_file(), bundle)
            sidecar = bundle.with_name(bundle.name + ".sha256")
            self.assertTrue(sidecar.is_file(), sidecar)
            digest, name = sidecar.read_text(encoding="utf-8").split()
            self.assertEqual(name, bundle.name)
            self.assertEqual(digest, sha256(bundle.read_bytes()))

    def test_archive_layout_and_no_absolute_paths(self) -> None:
        for members in (self.normal_members, self.override_members):
            self.assertIn("manifest.json", members)
            self.assertTrue(any(name.startswith("payload/") for name in members))
            for name in members:
                self.assertFalse(name.startswith("/"), name)
                self.assertNotIn("..", Path(name).parts, name)

    def test_schema_identity(self) -> None:
        expected = {
            "airplay": "AirPlay",
            "airplay-owner-override": "AirPlay (owner override, UNSAFE)",
        }
        for manifest, package_id in (
                (self.normal, "airplay"),
                (self.override, "airplay-owner-override")):
            self.assertEqual(manifest["schema"], 2)
            self.assertEqual(manifest["id"], package_id)
            self.assertEqual(manifest["display_name"], expected[package_id])
            self.assertEqual(manifest["lineage"],
                             "scourge.airplay" if package_id == "airplay"
                             else "scourge.airplay.owner-override")
            self.assertEqual(manifest["class"], "app")
            self.assertEqual(manifest["scope"], "package")
            self.assertEqual(manifest["manager_min"], "0.9.0")
            self.assertIs(manifest["protected"], False)
            self.assertIs(manifest["removable"], True)
            self.assertIs(manifest["requires_reboot"], False)
            self.assertEqual(manifest["data"],
                             [{"path": self.paths(manifest)["data"],
                               "purge_on_remove": False}])
            self.assertNotIn("adopt", manifest)
            # The normal package is WIP after the 2026-12-16 car bench
            # session; the owner-override variant remains its own
            # offline-validated status with an unvalidated car facet.
            expected_level = "wip" if package_id == "airplay" \
                else "offline-validated"
            self.assertEqual(manifest["validation"]["level"], expected_level)
            for facet in manifest["validation"]["facets"]:
                self.assertEqual(set(facet), {"name", "level", "note"})
            self.assertNotIn("schema_status", manifest)
            self.assertNotIn("_schema_note", manifest)
            self.assertNotIn("prior", manifest)
            self.assertNotIn("signature", manifest)

    def test_no_schema1_bridge(self) -> None:
        for manifest in (self.normal, self.override):
            self.assertNotIn("install", manifest)
            self.assertNotIn("installer", manifest)
            self.assertNotIn("manifest_md5", manifest)
            self.assertTrue(manifest["payload"])
            self.assertTrue(manifest["files"])
            for entry in manifest["files"]:
                self.assertEqual(entry["prior"], {"kind": "absent"})

    def test_ui_adapter_contract_and_paths(self) -> None:
        # The main package is a page provider for the Networking tab: no
        # standalone HomeScreen tile is registered. The owner-override keeps
        # its standalone tile for the old receiver.
        self.assertEqual(self.normal["ui"]["tiles"], [])
        self.assertNotIn("contributions", self.normal["ui"])
        self.assertNotIn("tabs", self.normal["ui"])
        page_qml = self.normal_members[
            f"payload/{QML_PAGE}/Page.qml"].decode()
        self.assertIn("package-platform", page_qml)
        self.assertIn("property int qmlGeneration: 1", page_qml)
        self.assertIn("property bool embedded: false", page_qml)
        self.assertIn("property var pageHost: null", page_qml)
        self.assertIn("property var entry: null", page_qml)
        self.assertIn("signal closeRequested()", page_qml)
        self.assertIn("configFile", page_qml)
        self.assertIn('"file:///rw_data/" + packageId', page_qml)
        self.assertNotIn("127.0.0.1:8096", page_qml)
        self.assertNotIn("8096", page_qml)
        self.assertNotIn("patch_advanced", page_qml)
        self.assertNotIn("airplay-run.sh",
                         "\n".join(self.normal_members))
        owner_tiles = self.override["ui"]["tiles"]
        self.assertEqual(len(owner_tiles), 1)
        tile = owner_tiles[0]
        self.assertEqual(tile["tile_id"], "airplay-owner-override")
        root = "airplay-owner-override"
        self.assertTrue(tile["tile_qml"].endswith(f"/scourge-packages/{root}/Tile.qml"))
        self.assertTrue(tile["page_qml"].endswith(f"/scourge-packages/{root}/Page.qml"))
        self.assertTrue(tile["icon"].endswith(f"/scourge-packages/{root}/assets/airplay_icon_n.png"))
        self.assertNotIn("contributions", self.override["ui"])
        self.assertNotIn("tabs", self.override["ui"])
        self.assertIn("qml_generation", tile)
        self.assertEqual(tile["qml_generation"], 1)
        tile_qml = self.override_members[
            f"payload/{self.paths(self.override)['component']}/Tile.qml"].decode()
        self.assertIn("signal activated()", tile_qml)
        self.assertIn("signal clicked()", tile_qml)
        self.assertIn("property int qmlGeneration: 1", tile_qml)
        self.assertNotIn("width: 306", tile_qml)
        self.assertNotIn("height: 249", tile_qml)
        self.assertNotIn("AirPlayPage", tile_qml)
        self.assertNotIn("patch_advanced", tile_qml)
        self.assertIn("property int qmlGeneration: 1",
                      self.override_members[
                          f"payload/{self.paths(self.override)['page']}/Page.qml"
                      ].decode())
        for members, manifest in ((self.normal_members, self.normal),
                                  (self.override_members, self.override)):
            config = json.loads(members[
                f"payload/{self.paths(manifest)['config']}"])
            self.assertTrue(config["http_bind"].endswith(":8096"),
                            config["http_bind"])
            if manifest["id"] == "airplay":
                continue
            declared = manifest["ui"]["tiles"][0]["qml_generation"]
            for kind, shipped in (("component", "Tile.qml"),
                                  ("page", "Page.qml")):
                member = f"payload/{self.paths(manifest)[kind]}/{shipped}"
                self.assertIn(f"property int qmlGeneration: {declared}",
                              members[member].decode(),
                              f"{manifest['id']}: {member} must declare the "
                              f"manifest generation {declared}")

    def test_required_targets_and_binary_paths(self) -> None:
        for manifest in (self.normal, self.override):
            targets = set(self.files_by_destination(manifest))
            self.assertTrue(self.required_targets(manifest).issubset(targets),
                            self.required_targets(manifest) - targets)
            for target in targets:
                self.assertTrue(target.startswith("/app/share/")
                                or target.startswith("/etc/systemd/system/"),
                                target)

    def test_payload_hashes_sizes_modes_and_files(self) -> None:
        for manifest, members, infos in (
                (self.normal, self.normal_members, self.normal_infos),
                (self.override, self.override_members, self.override_infos)):
            payload = {entry["path"]: entry for entry in manifest["payload"]}
            files = self.files_by_destination(manifest)
            self.assertEqual(len(payload), len(files))
            self.assertEqual(len(payload), len(set(files)))
            for entry in manifest["files"]:
                rel = entry["payload"]
                self.assertIn(rel, payload)
                self.assertEqual(entry["destination"], "/" + rel)
                data = members["payload/" + rel]
                self.assertEqual(entry["sha256"], sha256(data))
                self.assertEqual(entry["size"], len(data))
                self.assertEqual(entry["mode"],
                                 stat.S_IMODE(infos["payload/" + rel].mode))
                self.assertEqual(entry["uid"], 0)
                self.assertEqual(entry["gid"], 0)
                self.assertEqual(entry["prior"], {"kind": "absent"})

    def test_service_is_disabled_inactive_and_on_demand(self) -> None:
        for manifest in (self.normal, self.override):
            services = manifest["services"]
            self.assertEqual(len(services), 1)
            service = services[0]
            self.assertEqual(service["unit"], self.paths(manifest)["unit"])
            self.assertIs(service["enable"], False)
            self.assertNotIn("start", service)
            self.assertNotIn("require_active", service)
            self.assertIs(service["runtime_control"], True)
        unit = self.normal_members[
            "payload/etc/systemd/system/airplay-receiver.service"].decode()
        active = "\n".join(
            line for line in unit.splitlines()
            if not line.lstrip().startswith("#")
        )
        self.assertNotIn("Wants=", active)
        self.assertNotIn("Requires=", active)
        self.assertNotIn("Wants=carplay_mdnsd.service", active)
        self.assertNotIn("Requires=carplay_mdnsd.service", active)
        self.assertIn(
            "After=multi-user.target Dbuslaunch.service carplay_mdnsd.service",
            active)
        self.assertNotIn("Restart=always", active)
        self.assertNotIn("[Install]", active)
        self.assertIn("Restart=on-failure", active)
        self.assertIn(
            "ExecStart=/app/share/scourge/packages/airplay/bin/airplay-supervisor"
            " --config /rw_data/airplay/config.json", active)
        self.assertIn(
            "ConditionPathExists=/app/share/scourge/packages/airplay/"
            "bin/airplay-supervisor", unit)
        self.assertIn(
            "ExecStartPre=/app/share/scourge/packages/airplay/bin/"
            "airplay-firewall.sh start", unit)
        self.assertIn(
            "ExecStopPost=/app/share/scourge/packages/airplay/bin/"
            "airplay-firewall.sh stop", unit)
        self.assertNotIn("airplay-run.sh", unit)
        owner_paths = self.paths(self.override)
        owner_unit = self.override_members[
            f"payload/{owner_paths['service']}"].decode()
        self.assertIn(f"/{owner_paths['bin']}/airplay-receiver", owner_unit)
        self.assertIn("--config /rw_data/airplay-owner-override/config.json",
                      owner_unit)
        self.assertNotIn("/rw_data/airplay/config.json", owner_unit)

    def test_owner_data_is_preserved(self) -> None:
        for manifest in (self.normal, self.override):
            self.assertEqual(manifest["data"],
                             [{"path": self.paths(manifest)["data"],
                               "purge_on_remove": False}])
            self.assertFalse(any(target.startswith("/rw_data/")
                                 for target in self.files_by_destination(manifest)))

    def test_variants_conflict_with_each_other(self) -> None:
        normal_conflicts = self.normal["relations"]["conflicts"]
        override_conflicts = self.override["relations"]["conflicts"]
        self.assertIn({"name": "airplay.owner-override",
                       "version": 1, "severity": "hard"},
                      normal_conflicts)
        self.assertIn({"name": "airplay.park-only",
                       "version": 1, "severity": "hard"},
                      override_conflicts)
        self.assertEqual(self.normal["relations"]["replaces"], [])
        self.assertEqual(self.override["relations"]["replaces"], [])
        self.assertEqual(self.normal["lineage"], "scourge.airplay")
        self.assertEqual(self.override["lineage"], "scourge.airplay.owner-override")

        normal_targets = set(self.files_by_destination(self.normal))
        override_targets = set(self.files_by_destination(self.override))
        self.assertFalse(normal_targets & override_targets)
        self.assertTrue(self.required_targets(self.normal).issubset(normal_targets))
        self.assertTrue(self.required_targets(self.override).issubset(override_targets))

    def test_normal_config_has_no_park_gate(self) -> None:
        config = json.loads(self.normal_members[f"payload/{self.paths(self.normal)['config']}"])
        self.assertEqual(config["video_policy"], "always")
        self.assertIs(config["allow_policy_override"], True)
        self.assertEqual(config["data_dir"], "/rw_data/airplay")
        self.assertEqual(config["helper_path"],
                         "/app/share/scourge/packages/airplay/bin/airplay-helper")
        self.assertEqual(config["audio_helper_path"],
                         "/app/share/scourge/packages/airplay/bin/airplay-audio")
        self.assertNotIn("/rw_data/airplay/bin", json.dumps(config))

    def test_override_config_is_always_and_labelled_unsafe(self) -> None:
        config = json.loads(self.override_members[f"payload/{self.paths(self.override)['config']}"])
        self.assertEqual(config["video_policy"], "always")
        self.assertIs(config["allow_policy_override"], True)
        self.assertIn("UNSAFE", self.override["display_name"])
        self.assertIn("driving", self.override["description"])
        notice_target = ("/app/share/scourge/packages/airplay-owner-override/"
                         "UNSAFE-OWNER-OVERRIDE.txt")
        self.assertNotIn(notice_target, self.files_by_destination(self.normal))
        self.assertIn(notice_target, self.files_by_destination(self.override))
        notice = self.override_members[
            "payload/app/share/scourge/packages/airplay-owner-override/"
            "UNSAFE-OWNER-OVERRIDE.txt"].decode()
        self.assertIn("UNSAFE", notice)
        self.assertIn("video_policy", notice)
        self.assertIn("/rw_data/airplay-owner-override/config.json", notice)
        self.assertNotIn("/rw_data/airplay/config.json", notice)

    def test_owner_override_page_targets_its_own_package_id(self) -> None:
        page = self.override_members[
            f"payload/{self.paths(self.override)['page']}/Page.qml"].decode()
        self.assertIn('property string packageId: "airplay-owner-override"', page)
        self.assertIn('property string statusFile: "file:///rw_data/" + packageId + "/status.json"', page)
        normal = self.normal_members[
            f"payload/{self.paths(self.normal)['page']}/Page.qml"].decode()
        self.assertIn('property string packageId: "airplay"', normal)
        self.assertIn('property string statusFile: "file:///rw_data/" + packageId + "/status.json"', normal)
        self.assertNotIn('property string packageId: "airplay-owner-override"',
                         normal)
        self.assertNotIn('file:///rw_data/airplay-owner-override/status.json',
                         normal)

    def test_page_service_control_is_configurable_and_honest(self) -> None:
        # Comment-blind: a token in the header must not satisfy the gate.
        page = qml_code(self.normal_members[
            f"payload/{QML_PAGE}/Page.qml"].decode())
        # The stub tests point these at a loopback server; the unit keeps the
        # manager default and derives status from the package config.
        self.assertIn('property string statusUrl: ""', page)
        self.assertIn(
            'property string serviceUrl: "http://127.0.0.1:8094/service"',
            page)
        self.assertIn('xhr.open("POST", root.serviceUrl)', page)
        # The manager's /service route refuses a body without approval, so
        # the consent field must be in the send() argument itself.
        post = page.split("function postService", 1)[1]
        post = post.split("function refresh", 1)[0]
        send = post.split("xhr.send(", 1)[1]
        send = send.split(")", 1)[0]
        self.assertIn('"approve":true', send)
        # No shell-out path at all, whatever the verb.
        self.assertNotIn("systemctl", page)
        # Park gating is removed from the packaged page: no Park/policy
        # controls or legacy setter remain, and the detail line does not show
        # a fabricated audio-frame denominator.
        self.assertNotIn("setPolicy", page)
        self.assertNotIn("Park only", page)
        self.assertNotIn("Video policy", page)
        detail = page.split("function detailText()", 1)[1]
        detail = detail.split("function metaText()", 1)[0]
        self.assertNotIn("audioFrames", detail)
        self.assertNotIn("audioFrames", page)
        # An unrecognised state is never mapped to On.
        remote = page.split("function remotePhase()", 1)[1]
        remote = remote.split("function applyStatus", 1)[0]
        self.assertIn('remoteState === "idle"', remote)
        self.assertRegex(remote, r'return "unknown"\s*\n\s*\}')
        # A missing or unknown state is rejected before status goes online.
        apply = page.split("function applyStatus", 1)[1]
        apply = apply.split("function statusUnavailable", 1)[0]
        self.assertIn('data.state === "unknown"', apply)
        self.assertLess(apply.index('data.state === "unknown"'),
                        apply.index("statusOnline = true"))

    def test_variant_configs_have_distinct_paths_and_policy(self) -> None:
        normal = json.loads(self.normal_members[
            f"payload/{self.paths(self.normal)['config']}"])
        override = json.loads(self.override_members[
            f"payload/{self.paths(self.override)['config']}"])
        self.assertEqual(normal["video_policy"], "always")
        self.assertEqual(override["video_policy"], "always")
        self.assertIs(normal["allow_policy_override"], True)
        self.assertIs(override["allow_policy_override"], True)
        self.assertEqual(normal["data_dir"], "/rw_data/airplay")
        self.assertEqual(override["data_dir"], "/rw_data/airplay-owner-override")
        self.assertIn("airplay-owner-override/bin", override["helper_path"])
        self.assertNotEqual(normal["helper_path"], override["helper_path"])
        self.assertNotEqual(normal["audio_helper_path"],
                            override["audio_helper_path"])

    def test_no_legacy_installer_files_or_references(self) -> None:
        for members in (self.normal_members, self.override_members):
            for member in members:
                self.assertFalse(Path(member).name in FORBIDDEN_NAMES, member)
            for member, data in members.items():
                if member.endswith(".png"):
                    continue
                try:
                    text = data.decode("utf-8")
                except UnicodeDecodeError:
                    continue
                for token in FORBIDDEN_TEXT:
                    self.assertNotIn(token, text, f"{member}: {token}")
            manifest_text = members["manifest.json"].decode()
            for token in FORBIDDEN_TEXT:
                self.assertNotIn(token, manifest_text, token)

    def test_no_vendor_oem_payload_paths(self) -> None:
        for manifest in (self.normal, self.override):
            for target in self.files_by_destination(manifest):
                lowered = target.lower()
                self.assertNotIn("/vendor/", lowered)
                self.assertNotIn("/oem/", lowered)
                self.assertNotIn("/firmware/", lowered)
                self.assertFalse(lowered.endswith((".so", ".ko", ".img")), target)

    def test_unsigned_marker_and_no_signature(self) -> None:
        for manifest, members in (
                (self.normal, self.normal_members),
                (self.override, self.override_members)):
            self.assertNotIn("manifest.sig", members)
            self.assertNotIn("signature", manifest)

    def test_no_committed_key_material(self) -> None:
        for path in (ROOT / "package").rglob("*"):
            if path.is_file():
                self.assertFalse(path.suffix in (".key", ".pem"), path)
                try:
                    text = path.read_text(encoding="utf-8")
                except UnicodeDecodeError:
                    continue
                self.assertNotIn("-----BEGIN " + "PRIVATE KEY-----", text, path)
        self.assertNotIn("-----BEGIN " + "PRIVATE KEY-----", SCRIPT.read_text(encoding="utf-8"))

    def test_legacy_usb_lane_keeps_its_own_unit(self) -> None:
        legacy = (ROOT / "artifacts/systemd/"
                  "airplay-receiver.legacy.service").read_text(encoding="utf-8")
        self.assertIn("/rw_data/airplay/bin/airplay-receiver", legacy)
        self.assertIn("[Install]", legacy)
        active = "\n".join(line for line in legacy.splitlines()
                           if not line.lstrip().startswith("#"))
        self.assertNotIn("Wants=", active)
        self.assertNotIn("Restart=always", active)
        build = (ROOT / "scripts/build_payload.sh").read_text(encoding="utf-8")
        self.assertIn("airplay-receiver.legacy.service", build)

    def test_key_is_required_unless_allow_unsigned(self) -> None:
        env = build_env(self.bin_dir)
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--no-build",
             "--out", str(self.work / "missing-key")],
            cwd=ROOT, env=env, capture_output=True, text=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("signing key", result.stderr.lower())

    @unittest.skipUnless(shutil.which("openssl"), "openssl is not available")
    def test_ed25519_signature_round_trip(self) -> None:
        signed_out = self.work / "signed"
        key = self.work / "owner-ed25519.pem"
        subprocess.run(
            ["openssl", "genpkey", "-algorithm", "ED25519", "-out", str(key)],
            check=True, capture_output=True,
        )
        subprocess.run(
            [sys.executable, str(SCRIPT), "--key", str(key), "--no-build",
             "--variant", "airplay", "--out", str(signed_out)],
            cwd=ROOT, env=self.env, check=True, capture_output=True, text=True,
        )
        bundle = signed_out / f"airplay-{self.version}.scpkg"
        manifest, members, _ = read_bundle(bundle)
        self.assertNotIn("signature", manifest)
        self.assertIn("manifest.sig", members)
        self.assertNotIn(b"-----BEGIN " + b"PRIVATE KEY-----", b"".join(members.values()))

        envelope = json.loads(members["manifest.sig"])
        self.assertEqual(envelope["alg"], "ed25519")
        self.assertEqual(envelope["key_id"], "airplay-local")
        self.assertRegex(envelope["signature"], r"^[0-9a-f]{128}$")

        verify_dir = self.work / "verify"
        verify_dir.mkdir()
        (verify_dir / "manifest.json").write_bytes(members["manifest.json"])
        raw_signature = verify_dir / "manifest.raw.sig"
        raw_signature.write_bytes(bytes.fromhex(envelope["signature"]))
        public = verify_dir / "public.pem"
        subprocess.run(
            ["openssl", "pkey", "-in", str(key), "-pubout", "-out", str(public)],
            check=True, capture_output=True,
        )
        result = subprocess.run(
            ["openssl", "pkeyutl", "-verify", "-rawin", "-pubin",
             "-inkey", str(public), "-in", str(verify_dir / "manifest.json"),
             "-sigfile", str(raw_signature)],
            check=False, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Verified", result.stdout)

    def test_build_is_deterministic(self) -> None:
        second = self.work / "second"
        subprocess.run(
            [sys.executable, str(SCRIPT), "--allow-unsigned", "--no-build",
             "--out", str(second)],
            cwd=ROOT, env=self.env, check=True, capture_output=True, text=True,
        )
        for name in (f"airplay-{self.version}.scpkg",
                     f"airplay-owner-override-{self.version}.scpkg"):
            self.assertEqual(sha256((self.out / name).read_bytes()),
                             sha256((second / name).read_bytes()), name)


if __name__ == "__main__":
    unittest.main(verbosity=2)
