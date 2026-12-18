#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host tests for tweaks-debloat-smack-cache wrapper, drop-in and manifest.

Uses synthetic roots, fake vendor/attr/chsmack tools and temp files only.
No car/OEM material is touched. The real vendor script's behavior is
represented by explicit fake vendor cases; the drop-in contract and wrapper
logic are tested here, while Mode V exercises the real systemd 225 parse.
"""
from __future__ import annotations

import hashlib
import json
import os
import shlex
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WRAPPER = ROOT / "bin" / "smack-cache.sh"
DROPIN = ROOT / "systemd" / "smack-setup-dropin.conf"
MANIFEST = ROOT / "manifest.json"
BUILD_MANIFEST = ROOT / "scripts" / "build_manifest.py"
TMP_ROOT = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None

SENTINELS = {
    "/log_data/dltlog": "Log::dlt_vcrm",
    "/log_data/AppUpgrade": "Log::upgrade",
    "/rw_data/navi_data": "Data::navi",
    "/rw_data/app_data/AppMediaPlayer": "Data::mediaplayer",
}
DEVICES = {
    "/dev/i2c-1": "System::i2c-1",
    "/dev/ttyIAP20": "System::iap20",
    "/dev/i2c-0": "System::rvmsvmcamera",
    "/dev/i2c-5": "System::rvmsvmcamera",
    "/dev/i2c-6": "System::indoorcamera",
    "/dev/ttyS1": "System::micominterface",
    "/dev/ttyS0": "System::bluetooth",
    "/dev/ttyGPS": "System::GPS",
    "/dev/spidevDMB": "System::euradio",
    "/dev/mfd-iap2": "System::iap20",
}


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class SmackCacheTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="smack-cache-test-", dir=TMP_ROOT)
        self.tmp = Path(self._tmp.name)
        self.root = self.tmp / "root"
        self.tools = self.tmp / "tools"
        self.tools.mkdir(parents=True)
        for rel in list(SENTINELS) + [
            "/etc", "/sys/module/micom/parameters", "/sys/fs/smackfs",
            "/log_data", "/rw_data", "/dev", "/tmp", "/media/usb",
        ]:
            (self.root / rel.lstrip("/")).mkdir(parents=True, exist_ok=True)
        self.marker = self.root / "etc/update_start_5w.sh.ori"
        self.marker.write_text("#!/bin/sh\n")
        (Path(str(self.marker) + ".SMACK64EXEC")).write_text("Privileged\n")
        for rel, label in SENTINELS.items():
            path = self.root / rel.lstrip("/")
            if not path.is_dir():
                path.mkdir(parents=True, exist_ok=True)
            (Path(str(path) + ".SMACK64")).write_text(label + "\n")
        self.log = self.root / "log_data/debloat-smack-cache.log"
        self.vendor_log = self.tmp / "vendor.log"
        self.vendor_rc = self.tmp / "vendor.rc"
        self.chsmack_log = self.tmp / "chsmack.log"
        self.fake_vendor = self.tools / "smack_setup.sh"
        self.fake_vendor.write_text(f"""#!/bin/sh
echo "vendor" >> {shlex.quote(str(self.vendor_log))}
if [ -f {shlex.quote(str(self.vendor_rc))} ]; then
    exit "$(cat {shlex.quote(str(self.vendor_rc))})"
fi
exit 0
""")
        self.fake_vendor.chmod(0o755)
        self.fake_attr = self.tools / "attr"
        self.fake_attr.write_text("""#!/bin/sh
if [ "$1" != "-Sq" ] || [ "$2" != "-g" ] || [ "$#" -ne 4 ]; then
    exit 2
fi
sidecar="$4.$3"
if [ -f "$sidecar" ]; then
    cat "$sidecar"
    exit 0
fi
exit 1
""")
        self.fake_attr.chmod(0o755)
        self.fake_chsmack = self.tools / "chsmack"
        self.fake_chsmack.write_text(f"""#!/bin/sh
printf '%s\\n' "$*" >> {shlex.quote(str(self.chsmack_log))}
exit 0
""")
        self.fake_chsmack.chmod(0o755)
        (self.root / "sys/module/micom/parameters/optUNECE").write_text("1\n")
        (self.root / "sys/fs/smackfs/bringup-switch").write_text("0\n")
        (self.root / "sys/fs/smackfs/onlycap").write_text("initial\n")
        for rel in DEVICES:
            (self.root / rel.lstrip("/")).write_text("")
        (self.root / "tmp/resolv.conf").write_text("nameserver 127.0.0.1\n")

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def run_wrapper(self, **extra: str) -> subprocess.CompletedProcess:
        env = os.environ.copy()
        env.update({
            "SMACK_CACHE_ROOT": str(self.root),
            "SMACK_CACHE_VENDOR_SCRIPT": str(self.fake_vendor),
            "SMACK_CACHE_ATTR": str(self.fake_attr),
            "SMACK_CACHE_CHSMACK": str(self.fake_chsmack),
            "SMACK_CACHE_LOG": str(self.log),
        })
        env.update(extra)
        return subprocess.run(
            ["sh", str(WRAPPER)], env=env, text=True,
            capture_output=True, timeout=20)

    def test_manifest_and_dropin_contract(self) -> None:
        manifest = json.loads(MANIFEST.read_text())
        self.assertEqual(manifest["schema"], 2)
        self.assertEqual(manifest["id"], "tweaks-debloat-smack-cache")
        self.assertEqual(manifest["class"], "mod")
        self.assertEqual(manifest["scope"], "system")
        self.assertEqual(manifest["lineage"],
                         "scourge.tweaks-debloat-smack-cache")
        self.assertTrue(manifest["removable"])
        self.assertTrue(manifest["requires_reboot"])
        self.assertEqual(manifest["services"], [])
        self.assertEqual(manifest["system_changes"], [])
        self.assertEqual(manifest["operations"], [])
        self.assertEqual(manifest["validation"]["level"], "wip")
        controls = manifest["ui"]["contributions"][0]["controls"]
        self.assertEqual(len(controls), 1)
        self.assertEqual(controls[0]["id"], "debloat.smack-cache.enabled")
        self.assertEqual(controls[0]["title"],
                         "Tweak: Debloat - smack-cache")
        self.assertEqual(controls[0]["group"], "Debloat")
        self.assertIs(controls[0]["default"], True)
        self.assertIs(controls[0]["allow_driving"], True)
        wrapper_entry = next(
            f for f in manifest["files"]
            if f["destination"].endswith("/bin/smack-cache.sh"))
        self.assertEqual(wrapper_entry["destination"],
                         "/app/share/scourge/packages/tweaks-debloat-smack-cache/bin/smack-cache.sh")
        self.assertEqual(wrapper_entry["mode"], 0o755)
        self.assertEqual(wrapper_entry["sha256"],
                         sha256(WRAPPER.read_bytes()))
        dropin_entry = next(
            f for f in manifest["files"]
            if f["destination"].endswith("/smack-setup-dropin.conf"))
        self.assertEqual(dropin_entry["mode"], 0o644)
        self.assertTrue(any(
            f["destination"].endswith("/bin/debloat-apply.sh")
            for f in manifest["files"]))
        self.assertFalse(any(
            f["destination"].startswith(("/etc/", "/lib/"))
            for f in manifest["files"]))
        text = DROPIN.read_text()
        self.assertIn("ExecStart=\nExecStart=/bin/sh ", text)
        self.assertIn("/app/share/scourge/packages/tweaks-debloat-smack-cache/bin/smack-cache.sh",
                      text)
        self.assertNotIn("ExecStart=/etc/smack_setup.sh", text)
        self.assertNotIn("STAMP=", WRAPPER.read_text())
        self.assertNotIn(".fastboot_smack", WRAPPER.read_text())

    def test_state_off_delegates_to_vendor_unchanged(self) -> None:
        state = self.root / "rw_data/tweaks/debloat/smack-cache/state"
        state.parent.mkdir(parents=True, exist_ok=True)
        state.write_text("off\n")
        self.vendor_rc.write_text("7\n")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 7, result.stdout + result.stderr)
        self.assertTrue(self.vendor_log.exists())
        self.assertFalse(self.chsmack_log.exists())
        self.assertIn("cache disabled by Tweaks toggle", self.log.read_text())
        self.assertFalse((self.root / "rw_data/tweaks/debloat/smack-cache/applied").exists())

    def test_build_manifest_is_reproducible(self) -> None:
        result = subprocess.run(
            ["python3", str(BUILD_MANIFEST)], cwd=ROOT,
            text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("reproducible", result.stdout)

    def test_cache_hit_refreshes_transient_labels_only(self) -> None:
        rw_before = sorted(
            p.relative_to(self.root).as_posix()
            for p in (self.root / "rw_data").rglob("*"))
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse(self.vendor_log.exists())
        calls = self.chsmack_log.read_text().splitlines()
        for rel, label in DEVICES.items():
            self.assertTrue(any(
                f"-L -ra {label} {self.root}{rel}" == call for call in calls),
                (rel, label, calls))
            self.assertTrue(any(
                f"-L -rt {self.root}{rel}" == call for call in calls),
                (rel, calls))
        self.assertIn(f"-t -a App::usbautomount {self.root}/media/usb", calls)
        self.assertIn(f"-L -a App::connman {self.root}/tmp/resolv.conf", calls)
        self.assertIn(f"-e App::upgrade {self.root}/update/usb/bin/AppUpgrade",
                      calls)
        self.assertIn(f"-e App::upgrade {self.root}/update/usb/bin/AppScomoUpgrade",
                      calls)
        # EU optUNECE=1 must not enable permissive bringup.
        self.assertEqual(
            (self.root / "sys/fs/smackfs/bringup-switch").read_text().strip(), "0")
        onlycap = (self.root / "sys/fs/smackfs/onlycap").read_text().splitlines()
        self.assertEqual(onlycap[0], "initial")
        self.assertIn("Privileged", onlycap[1:])
        # No package state was written to /rw_data, and the log is in /log_data.
        rw_after = sorted(
            p.relative_to(self.root).as_posix()
            for p in (self.root / "rw_data").rglob("*"))
        self.assertEqual(rw_before, rw_after)
        self.assertTrue(self.log.is_file())
        text = self.log.read_text()
        self.assertIn("cache hit", text)
        self.assertIn("fast path complete", text)

    def test_non_unece_bringup_switch_only_when_zero(self) -> None:
        (self.root / "sys/module/micom/parameters/optUNECE").write_text("0\n")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(
            (self.root / "sys/fs/smackfs/bringup-switch").read_text().strip(), "1")
        # A missing optUNECE parameter is treated as not non-UNECE: no switch.
        (self.root / "sys/module/micom/parameters/optUNECE").unlink()
        (self.root / "sys/fs/smackfs/bringup-switch").write_text("0\n")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(
            (self.root / "sys/fs/smackfs/bringup-switch").read_text().strip(), "0")

    def test_permissive_flag_matches_stage1_patch_on_hit(self) -> None:
        (self.root / "etc/smack_permissive").write_text("Stage-4 SMACK flag.\n")
        (self.root / "sys/module/micom/parameters/optUNECE").write_text("1\n")
        (self.root / "sys/fs/smackfs/bringup-switch").write_text("0\n")
        (self.root / "sys/fs/smackfs/onlycap").write_text("initial\n")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse(self.vendor_log.exists())
        self.assertEqual(
            (self.root / "sys/fs/smackfs/bringup-switch").read_text().strip(),
            "1")
        self.assertEqual(
            (self.root / "sys/fs/smackfs/onlycap").read_bytes(), b"-")
        self.assertTrue(any(
            "-t -a App::usbautomount" in line for line in
            self.chsmack_log.read_text().splitlines()))

    def test_cache_miss_runs_vendor_and_propagates_status(self) -> None:
        (Path(str(self.root / "log_data/dltlog") + ".SMACK64")).write_text("Wrong\n")
        self.vendor_rc.write_text("7\n")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 7, result.stdout + result.stderr)
        self.assertTrue(self.vendor_log.exists())
        self.assertFalse(self.chsmack_log.exists())
        text = self.log.read_text()
        self.assertIn("cache miss", text)
        self.assertIn("sentinel mismatch /log_data/dltlog", text)
        self.assertIn("vendor setup finished rc=7", text)

    def test_smackhi_always_delegates_even_with_valid_sentinels(self) -> None:
        (self.root / "etc/smackhi").write_text("")
        self.vendor_rc.write_text("5\n")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 5, result.stdout + result.stderr)
        self.assertTrue(self.vendor_log.exists())
        self.assertFalse(self.chsmack_log.exists())
        self.assertIn("smackhi present", self.log.read_text())

    def test_unprivileged_marker_and_missing_sentinel_fall_back(self) -> None:
        (Path(str(self.marker) + ".SMACK64EXEC")).write_text("User\n")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(self.vendor_log.exists())
        self.assertIn("marker not Privileged", self.log.read_text())
        # Restore marker and remove one sentinel directory.
        (Path(str(self.marker) + ".SMACK64EXEC")).write_text("Privileged\n")
        import shutil
        shutil.rmtree(self.root / "log_data/AppUpgrade")
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("sentinel missing /log_data/AppUpgrade",
                      self.log.read_text())

    def test_unreadable_vendor_fails_closed(self) -> None:
        self.fake_vendor.unlink()
        result = self.run_wrapper()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("vendor script unreadable", self.log.read_text())

    def test_log_is_capped(self) -> None:
        self.log.write_bytes(b"old log line\n" * 4000)
        result = self.run_wrapper()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertLessEqual(self.log.stat().st_size, 32768)
        self.assertGreater(self.log.stat().st_size, 100)
        self.assertIn("fast path complete", self.log.read_text())

    def test_wrapper_syntax(self) -> None:
        result = subprocess.run(["sh", "-n", str(WRAPPER)],
                                text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
