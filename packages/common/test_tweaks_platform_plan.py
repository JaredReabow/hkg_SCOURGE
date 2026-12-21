#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Plan/apply the Tweaks split with the real manager in a disposable root.

This is the TS6-lite provider test: install ``tweaks-core`` and the ``tweaks``
host into a throwaway ``SCOURGE_ROOT``/``SCOURGE_FS_ROOT``, then prove each
module manifest plans with its embedded ``ui.contributions@1`` descriptor.
No car-validation claim: this is an offline manager test only.
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANAGER = ROOT / "packages/manager/out/bin/scourge-pkg"
MODULES = [
    "tweaks-night-mode",
    "tweaks-deep-red",
    "tweaks-disclaimer",
    "tweaks-auto-dst",
    "tweaks-ota-block",
    "tweaks-dlt",
    "tweaks-debloat-preload",
    "tweaks-debloat-dlt-throttle",
    "tweaks-debloat-home-qml",
    "tweaks-debloat-plugin-trim",
    "tweaks-debloat-smack-cache",
    "tweaks-debloat-ui-gate",
    "tweaks-debloat-systemd-tune",
]
PACKAGES = ["tweaks-core", "tweaks"] + MODULES + ["reboot"]
DIRS = {"tweaks": "tweaks-host"}
QML = "packages/tweaks-host/artifacts/qml/AppHomeScreen/qml_eco3.0"


def package_dir(package: str) -> Path:
    return ROOT / "packages" / DIRS.get(package, package)


def source_for(package: str, payload: str) -> Path:
    if package == "tweaks-core":
        return package_dir(package) / "out/usb/payload" / payload
    if package == "reboot":
        return package_dir(package) / "out/usb/payload" / payload
    if package == "tweaks":
        rest = payload.removeprefix("qml/")
        if rest.startswith("component/assets/"):
            return package_dir(package) / "artifacts/assets/tweaks" / Path(rest).name
        if rest.startswith("component/"):
            return ROOT / QML / "component/scourge-packages/tweaks" / rest.removeprefix("component/")
        if rest.startswith("HomeScreen/"):
            return ROOT / QML / "HomeScreen/scourge-packages/tweaks" / rest.removeprefix("HomeScreen/")
    return package_dir(package) / payload


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def refresh_manifest(package: str) -> None:
    path = package_dir(package) / "manifest.json"
    manifest = json.loads(path.read_text())
    for entry in manifest["files"]:
        source = source_for(package, entry["payload"])
        entry["sha256"] = digest(source)
        entry["size"] = source.stat().st_size
    for entry in manifest["payload"]:
        source = package_dir(package) / "out/usb/payload" / entry["path"] \
            if package == "tweaks-core" else source_for(package, entry["path"])
        entry["sha256"] = digest(source)
        entry["size"] = source.stat().st_size
    if package in MODULES:
        descriptor = json.loads(
            (package_dir(package) / "ui/contributions.json").read_text())
        manifest["ui"]["contributions"] = [descriptor]
    path.write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"refreshed {path}")


def build_bundle(package: str, target: Path) -> Path:
    manifest = json.loads((package_dir(package) / "manifest.json").read_text())
    assert manifest["schema"] == 2
    bundle = target / package
    (bundle / "payload").mkdir(parents=True)
    for entry in manifest["files"]:
        source = source_for(package, entry["payload"])
        if not source.is_file():
            raise AssertionError(f"{package}: missing source {source}")
        if digest(source) != entry["sha256"] or source.stat().st_size != entry["size"]:
            raise AssertionError(
                f"{package}: manifest pin mismatch for {entry['payload']}; "
                "rebuild and regenerate the manifest")
        dest = bundle / "payload" / entry["payload"]
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, dest)
        dest.chmod(entry["mode"])
    (bundle / "manifest.json").write_text(json.dumps(manifest) + "\n")
    return bundle


def run(args: list[str], env: dict[str, str]) -> str:
    proc = subprocess.run(args, text=True, capture_output=True, env=env)
    if proc.returncode != 0:
        print(proc.stdout, proc.stderr, file=sys.stderr)
        raise SystemExit(f"failed: {' '.join(args)}")
    return proc.stdout


def plan(bundle: Path, env: dict[str, str]) -> dict:
    return json.loads(run(
        [str(MANAGER), "plan", str(bundle), "--allow-unsigned", "--json"], env))


def apply(bundle: Path, env: dict[str, str]) -> None:
    doc = plan(bundle, env)
    args = [str(MANAGER), "apply", str(bundle), "--approve", "--allow-unsigned",
            "--confirm-h1"]
    for warning in doc.get("warnings", []):
        if warning.get("accept_required"):
            # A warning with a stable code is accepted by that code; the
            # generated ID stays the acceptance for code-less warnings.
            args += ["--accept-warning", warning.get("code") or warning["id"]]
    run(args, env)


def main() -> int:
    if "--write-manifests" in sys.argv:
        for package in PACKAGES:
            refresh_manifest(package)
        return 0
    if not MANAGER.is_file():
        raise SystemExit(f"build the manager first: {MANAGER}")
    tmp = Path(tempfile.mkdtemp(prefix="tweaks-plan."))
    try:
        fs = tmp / "fs"
        root = tmp / "root"
        state = root / "state"
        bundles = tmp / "bundles"
        fs.mkdir()
        state.mkdir(parents=True)
        (root / "vehicle.json").write_text(
            '{"gear":"P","known":true,"age_ms":0}\n')
        (root / "ui").mkdir()
        (root / "ui/oem_layout.json").write_text(json.dumps({
            "pages": 3,
            "cells_per_page": 12,
            "occupied": [],
            "all_apps": True,
        }) + "\n")
        # Removal now probes/stops declared units. Use a fake systemctl that
        # reports every unit inactive instead of disabling systemd, so the
        # removal checks stay active.
        systemctl = tmp / "systemctl"
        systemctl.write_text("""#!/bin/sh
cmd=$1
shift
quiet=0
unit=""
for arg in "$@"; do
  unit=$arg
  [ "$arg" = "--quiet" ] && quiet=1
done
case "$cmd" in
  is-active)
    if [ "$quiet" = 1 ]; then exit 1; fi
    echo inactive
    exit 3
    ;;
  is-enabled) exit 1 ;;
  *) exit 0 ;;
esac
""")
        systemctl.chmod(0o755)
        env = dict(os.environ)
        env.update({
            "SCOURGE_ROOT": str(root),
            "SCOURGE_FS_ROOT": str(fs),
            "SCOURGE_SYSTEMCTL": str(systemctl),
            "SCOURGE_NO_REMOUNT": "1",
        })
        env.pop("SCOURGE_NO_SYSTEMD", None)

        for builder in (
            ["sh", str(ROOT / "packages/tweaks-core/scripts/build_payload.sh")],
            ["sh", str(ROOT / "packages/tweaks-host/scripts/build_payload.sh")],
            ["sh", str(ROOT / "packages/reboot/scripts/build_payload.sh")],
        ):
            env_build = dict(env)
            env_build["SKIP_PERSIST"] = "1"
            subprocess.run(builder, check=True, env=env_build,
                           stdout=subprocess.DEVNULL)
        built = {p: build_bundle(p, bundles) for p in PACKAGES}

        # Providers install first; their capabilities satisfy module requires.
        core_plan = plan(built["tweaks-core"], env)
        apply(built["tweaks-core"], env)
        host_plan = plan(built["tweaks"], env)
        apply(built["tweaks"], env)

        for rel in [
            "app/share/scourge/packages/tweaks-core/bin/tweaks-core",
            "etc/systemd/system/tweaks-core.service",
            "app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/tweaks/Tile.qml",
            "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/tweaks/Page.qml",
        ]:
            if not (fs / rel).is_file():
                raise AssertionError(f"apply did not install {rel}")

        print(f"PASS: core plan {core_plan['plan_id']} applied")
        print(f"PASS: host plan {host_plan['plan_id']} applied")

        reboot_plan = plan(built["reboot"], env)
        assert reboot_plan["tiles"][0]["allow_driving"] is True, reboot_plan
        apply(built["reboot"], env)
        reboot_receipt = state / "installed/reboot.json"
        assert reboot_receipt.is_file(), reboot_receipt
        reboot_tile = json.loads(reboot_receipt.read_text())["ui_tiles"][0]
        assert reboot_tile["tile_id"] == "reboot"
        assert reboot_tile["allow_driving"] is True
        assert (fs / "app/share/scourge/packages/reboot/bin/reboot_daemon").is_file()
        assert (fs / "etc/systemd/system/reboot-daemon.service").is_file()
        layout_after_reboot = json.loads((root / "ui/layout.json").read_text())
        reboot_layout = next(
            tile for tile in layout_after_reboot["tiles"]
            if tile["package"] == "reboot")
        assert reboot_layout["allow_driving"] is True, reboot_layout
        host_layout = next(
            tile for tile in layout_after_reboot["tiles"]
            if tile["package"] == "tweaks")
        assert host_layout["allow_driving"] is True, host_layout
        adapter = json.loads((root / "ui/registry.json").read_text())
        assert adapter["schema"] == 1 and adapter["revision"] >= 1
        reboot_manifest = next(
            item for item in adapter["manifests"] if item["id"] == "reboot")
        assert reboot_manifest["tile_qml"].startswith(
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/reboot/")
        assert reboot_manifest["page_qml"].startswith(
            "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/reboot/")
        assert reboot_manifest["qml_generation"] == 1
        assert reboot_manifest["allow_driving"] is True
        assert reboot_manifest["icon"].startswith(
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/reboot/")
        # Every published entry must point at installed QML that declares the
        # adapter handshake; a missing property renders the tile disabled.
        for item in adapter["manifests"]:
            for key in ("tile_qml", "page_qml"):
                rel = item[key].removeprefix("/")
                target = fs / rel
                assert target.is_file(), (item["id"], key, target)
                text = target.read_text()
                assert (
                    f"property int qmlGeneration: {item['qml_generation']}"
                    in text
                ), (item["id"], key, item["qml_generation"])
        print(f"PASS: reboot plan {reboot_plan['plan_id']} applied")

        for package in MODULES:
            doc = plan(built[package], env)
            assert doc["contributions"], f"{package}: no contributions in plan"
            desc = doc["contributions"][0]
            assert desc["package"] == package, desc
            assert desc["host"] == "tweaks", desc
            destinations = {f["destination"] for f in doc["files"]}
            expected = f"/rw_data/scourge/packages/{package}/ui/contributions.json"
            assert expected in destinations, (package, destinations)
            print(f"PASS: {package} plan {doc['plan_id']}")

        # One module actually applies; its descriptor lands in package data.
        apply(built["tweaks-night-mode"], env)
        installed = state / "installed/tweaks-night-mode.json"
        receipt = json.loads(installed.read_text())
        assert receipt["ui_contributions"][0]["package"] == "tweaks-night-mode"
        data = fs / "rw_data/scourge/packages/tweaks-night-mode/ui/contributions.json"
        assert data.is_file(), data
        registry = root / "ui/registry/tweaks.json"
        document = json.loads(registry.read_text())
        assert document["contract"] == "ui.contributions@1"
        assert document["host"] == "tweaks"
        assert isinstance(document["state_revision"], str) and document["state_revision"]
        controls = [
            control
            for descriptor in document["descriptors"]
            for control in descriptor.get("controls", [])
        ]
        night_controls = [
            control for control in controls
            if control["id"].startswith("night-mode.")
        ]
        assert night_controls, controls
        assert all(control["allow_driving"] is True
                   for control in night_controls), night_controls
        layout = json.loads((root / "ui/layout.json").read_text())
        assert layout["revision"] >= 1
        print("PASS: module apply stored descriptor, receipt, registry and layout")

        # Apply every debloat plugin package through the real manager, verify
        # its installed helper/descriptor and registry control, then remove it
        # cleanly before the core/host removal check.
        debloat_modules = [package for package in MODULES
                           if package.startswith("tweaks-debloat-")]
        for package in debloat_modules:
            apply(built[package], env)
            receipt = json.loads(
                (state / f"installed/{package}.json").read_text())
            assert receipt["id"] == package, receipt
            assert receipt["ui_contributions"][0]["controls"][0]["group"] == "Debloat"
            descriptor = (fs / "rw_data/scourge/packages" / package /
                          "ui/contributions.json")
            assert descriptor.is_file(), descriptor
            helper = (fs / "app/share/scourge/packages" / package /
                      "bin/debloat-apply.sh")
            assert helper.is_file(), helper
        registry = json.loads(
            (root / "ui/registry/tweaks.json").read_text())
        debloat_controls = [
            control
            for descriptor in registry["descriptors"]
            for control in descriptor.get("controls", [])
            if control["id"].startswith("debloat.")
        ]
        assert len(debloat_controls) == len(debloat_modules), debloat_controls
        for control in debloat_controls:
            self_default = control["id"] != "debloat.systemd-tune.enabled"
            assert control["allow_driving"] is True and control["group"] == "Debloat", control
            assert control["default"] is self_default, control
        for package in reversed(debloat_modules):
            run([str(MANAGER), "remove", package, "--approve"], env)
            assert not (state / f"installed/{package}.json").exists(), package
            assert not (fs / "app/share/scourge/packages" / package /
                        "bin/debloat-apply.sh").exists(), package
        print("PASS: debloat plugins applied and removed through manager")

        # Reboot is independent: removing the Tweaks core/host/module must
        # leave its receipt and installed daemon in place.
        for package in ("tweaks-night-mode", "tweaks", "tweaks-core"):
            run([str(MANAGER), "remove", package, "--approve"], env)
        assert (state / "installed/reboot.json").is_file()
        assert (fs / "app/share/scourge/packages/reboot/bin/reboot_daemon").is_file()
        run([str(MANAGER), "remove", "reboot", "--approve"], env)
        assert not (state / "installed/reboot.json").exists()
        print("PASS: Reboot remains installed after Tweaks removal")
        return 0
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    raise SystemExit(main())
