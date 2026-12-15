# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host tests for the net-tools live installer and its wrappers."""

from __future__ import annotations

import hashlib
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

PKG = Path(__file__).resolve().parents[1]
WRAPPERS = PKG / "wrappers"


def run(args, **kwargs):
    return subprocess.run(args, text=True, capture_output=True, **kwargs)


class WrapperTests(unittest.TestCase):
    def test_wrappers_are_small_exec_shims(self) -> None:
        for name in (
            "bin-scp.sh",
            "bin-dbclient.sh",
            "bin-sftp.sh",
            "bin-wget.sh",
            "libexec-sftp-server.sh",
        ):
            text = (WRAPPERS / name).read_text()
            self.assertTrue(text.startswith("#!/bin/sh\n"), name)
            self.assertIn("SPDX-License-Identifier: AGPL-3.0-only", text)
            self.assertIn("exec ", text)
            self.assertLess(len(text), 700, name)
            self.assertIn('"$@"', text)

    def test_wrapper_targets(self) -> None:
        scp = (WRAPPERS / "bin-scp.sh").read_text()
        self.assertIn("/rw_data/wifi/bin/dropbearmulti scp", scp)
        dbclient = (WRAPPERS / "bin-dbclient.sh").read_text()
        self.assertIn("/rw_data/wifi/bin/dropbearmulti dbclient", dbclient)
        sftp = (WRAPPERS / "bin-sftp.sh").read_text()
        self.assertIn("bin/sftp \\", sftp)
        self.assertIn("-S /app/share/scourge/packages/net-tools/bin/ssh", sftp)
        wget = (WRAPPERS / "bin-wget.sh").read_text()
        self.assertIn("WGETRC", wget)
        server = (WRAPPERS / "libexec-sftp-server.sh").read_text()
        self.assertIn("bin/sftp-server", server)

    def test_no_dropbear_copy_and_no_service_control(self) -> None:
        install = (PKG / "scripts/install_live.sh").read_text()
        uninstall = (PKG / "scripts/uninstall_live.sh").read_text()
        for text in (install, uninstall):
            self.assertNotIn("systemctl", text)
            self.assertNotIn("\nservice ", text)
        self.assertFalse((PKG / "manifest.json").exists())
        for path in list(WRAPPERS.iterdir()) + list((PKG / "bin").glob("*")):
            self.assertNotIn("dropbear", path.name.lower())

    def test_scripts_parse(self) -> None:
        for name in ("install_live.sh", "uninstall_live.sh", "build_payload.sh",
                     "build_tools.sh"):
            result = run(["sh", "-n", str(PKG / "scripts" / name)])
            self.assertEqual(result.returncode, 0, result.stderr)

    def test_binary_pin_is_mandatory(self) -> None:
        pin = PKG / "bin.sha256"
        self.assertTrue(pin.is_file())
        lines = [line for line in pin.read_text().splitlines() if line.strip()]
        self.assertEqual(
            sorted(line.split()[1] for line in lines),
            ["sftp", "sftp-server", "ssh", "wget"],
        )
        for line in lines:
            self.assertRegex(line.split()[0], r"^[0-9a-f]{64}$")

    def test_root_default_is_never_empty(self) -> None:
        for name in ("install_live.sh", "uninstall_live.sh"):
            text = (PKG / "scripts" / name).read_text()
            self.assertIn('ROOT=${DESTDIR:-/}', text)
        result = run(["sh", "-c", 'ROOT=""; cd "${ROOT:-/}"; pwd'])
        self.assertEqual(result.stdout.strip(), "/")

    def test_remount_restore_does_not_hold_a_rootfs_log_open(self) -> None:
        for name in ("install_live.sh", "uninstall_live.sh"):
            text = (PKG / "scripts" / name).read_text()
            self.assertIn("mount -o remount,ro / >/dev/null 2>&1", text)
            self.assertNotIn("remount,ro / >>", text)


class InstallerSimulationTests(unittest.TestCase):
    def setUp(self) -> None:
        if not (PKG / "bin/sftp").is_file():
            self.skipTest("static binaries not built; run scripts/build_tools.sh")
        self.tmp = Path(tempfile.mkdtemp(prefix="net-tools-test."))
        self.out = self.tmp / "out"
        result = run(["sh", str(PKG / "scripts/build_payload.sh"), str(self.out)])
        self.assertEqual(result.returncode, 0, result.stderr)

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def env(self) -> dict[str, str]:
        env = os.environ.copy()
        env["DESTDIR"] = str(self.tmp / "root")
        env.pop("TMPDIR", None)
        return env

    def test_install_rerun_and_uninstall(self) -> None:
        root = self.tmp / "root"
        (root / "usr/bin").mkdir(parents=True)
        (root / "usr/libexec").mkdir(parents=True)
        env = self.env()

        result = run(["sh", str(self.out / "install.sh")], env=env)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)

        for rel, mode in (
            ("usr/bin/scp", 0o755),
            ("usr/bin/dbclient", 0o755),
            ("usr/bin/sftp", 0o755),
            ("usr/bin/wget", 0o755),
            ("usr/libexec/sftp-server", 0o755),
            ("app/share/scourge/packages/net-tools/bin/wget", 0o755),
            ("app/share/scourge/packages/net-tools/etc/wgetrc", 0o644),
        ):
            path = root / rel
            self.assertTrue(path.is_file(), rel)
            self.assertEqual(path.stat().st_mode & 0o777, mode, rel)

        record = root / "app/share/scourge/packages/net-tools/installed.sha256"
        self.assertTrue(record.is_file())
        for line in record.read_text().splitlines():
            digest, rel = line.split()
            data = (root / rel).read_bytes()
            self.assertEqual(hashlib.sha256(data).hexdigest(), digest, rel)

        result = run(["sh", str(self.out / "install.sh")], env=env)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)

        backup = root / "app/share/scourge/packages/net-tools/backup"
        self.assertFalse(backup.exists() and any(backup.iterdir()),
                         "an unchanged re-run must not create backups")

        wget = root / "usr/bin/wget"
        original = wget.read_bytes()
        wget.write_bytes(original + b"\n# tampered\n")
        result = run(["sh", str(self.out / "uninstall.sh")], env=env)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("changed since install", result.stdout + result.stderr)
        wget.write_bytes(original)

        result = run(["sh", str(self.out / "uninstall.sh")], env=env)
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        for rel in (
            "usr/bin/scp",
            "usr/bin/dbclient",
            "usr/bin/sftp",
            "usr/bin/wget",
            "usr/libexec/sftp-server",
            "app/share/scourge/packages/net-tools/bin/sftp",
            "app/share/scourge/packages/net-tools/bin/ssh",
            "app/share/scourge/packages/net-tools/NOTICE",
        ):
            self.assertFalse((root / rel).exists(), rel)
        self.assertFalse(
            (root / "app/share/scourge/packages/net-tools").exists()
        )

    def test_unexpected_destination_is_refused_before_writes(self) -> None:
        root = self.tmp / "root"
        (root / "usr/bin").mkdir(parents=True)
        (root / "usr/libexec").mkdir(parents=True)
        (root / "usr/bin/scp").write_text("vendor junk\n")
        result = run(["sh", str(self.out / "install.sh")], env=self.env())
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refusing to replace", result.stdout + result.stderr)
        self.assertFalse(
            (root / "app/share/scourge/packages/net-tools/bin/sftp").exists()
        )

    def test_dangling_symlink_is_refused_before_writes(self) -> None:
        root = self.tmp / "root"
        (root / "usr/bin").mkdir(parents=True)
        (root / "usr/libexec").mkdir(parents=True)
        os.symlink("/nonexistent/net-tools", root / "usr/bin/scp")
        result = run(["sh", str(self.out / "install.sh")], env=self.env())
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("refusing symlink destination",
                      result.stdout + result.stderr)
        self.assertFalse(
            (root / "app/share/scourge/packages/net-tools/bin/sftp").exists()
        )

    def test_payload_is_self_contained(self) -> None:
        for name in ("install.sh", "uninstall.sh", "sha256sums", "NOTICE",
                     "VERSION", "wgetrc"):
            self.assertTrue((self.out / name).is_file(), name)
        self.assertTrue((PKG / "bin.sha256").is_file())
        self.assertIn("uninstall.sh", (self.out / "sha256sums").read_text())
        for name in ("sftp", "sftp-server", "ssh", "wget"):
            self.assertTrue((self.out / "bin" / name).is_file(), name)
            self.assertIn(
                "statically linked",
                run(["file", str(self.out / "bin" / name)]).stdout,
            )


if __name__ == "__main__":
    unittest.main()
