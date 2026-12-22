#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline checks for the Orange Pi gadget/recovery tooling."""
from __future__ import annotations

import importlib.util
import os
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

VM = Path(__file__).resolve().parent.parent
TOOLS = VM.parent
PI_GADGET = TOOLS / "pi-gadget"


def load_recovery():
    spec = importlib.util.spec_from_file_location(
        "opi_recovery", PI_GADGET / "opi_recovery.py"
    )
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


class RecoveryTests(unittest.TestCase):
    def setUp(self) -> None:
        self.td = tempfile.TemporaryDirectory(prefix="pi-gadget-test-")
        self.root = Path(self.td.name)
        self.recovery = self.root / "recovery"
        self.gadget = self.root / "gadget"
        lun = self.gadget / "functions/mass_storage.usb0/lun.0"
        lun.mkdir(parents=True)
        (self.gadget / "UDC").write_text("")
        for name in ("file", "ro", "removable", "nofua"):
            (lun / name).write_text("")
        self.old_env = {
            "OPI_RECOVERY_DIR": os.environ.get("OPI_RECOVERY_DIR"),
            "OPI_GADGET_DIR": os.environ.get("OPI_GADGET_DIR"),
            "PATH": os.environ.get("PATH", ""),
        }
        os.environ["OPI_RECOVERY_DIR"] = str(self.recovery)
        os.environ["OPI_GADGET_DIR"] = str(self.gadget)
        self.mod = load_recovery()

    def tearDown(self) -> None:
        for key, value in self.old_env.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value
        self.td.cleanup()

    def make_payload(self) -> Path:
        payload = self.root / "payload"
        payload.mkdir()
        (payload / "run_stuff.sh").write_text("#!/bin/sh\necho hi\n")
        (payload / "README.txt").write_text("readme\n")
        (payload / "payload").mkdir()
        (payload / "payload/data.bin").write_bytes(b"\0" * 32)
        return payload

    def test_validate_payload_requires_root_script_and_rejects_symlinks(self):
        payload = self.make_payload()
        files = self.mod.validate_payload(payload)
        self.assertEqual(files[0], Path("README.txt"))
        self.assertIn(Path("run_stuff.sh"), files)
        self.assertIn(Path("payload/data.bin"), files)

        missing = self.root / "missing"
        missing.mkdir()
        with self.assertRaises(self.mod.RecoveryError):
            self.mod.validate_payload(missing)

        bad = self.root / "symlink"
        bad.mkdir()
        (bad / "run_stuff.sh").write_text("ok")
        (bad / "link").symlink_to(payload / "README.txt")
        with self.assertRaises(self.mod.RecoveryError):
            self.mod.validate_payload(bad)

    def test_image_geometry_constants(self):
        self.assertEqual(self.mod.IMAGE_SIZE, 64 * 1024 * 1024)
        self.assertEqual(self.mod.PART_START_SECTOR, 2048)
        self.assertEqual(
            self.mod.PART_START_SECTOR + self.mod.PART_SECTORS,
            64 * 1024 * 1024 // 512,
        )
        self.assertEqual(self.mod.PART_TYPE, "07")
        self.assertLessEqual(len(self.mod.VOLUME_LABEL), 11)

    def test_build_image_uses_mbr_exfat_and_payload(self):
        self.mod.require_root = lambda: None
        payload = self.make_payload()
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        log = self.root / "commands.log"
        fake = """#!/bin/sh
printf '%s\\n' "$0 $*" >> "{log}"
if [ "${{0##*/}}" = "sfdisk" ]; then
    cat > "{log}.sfdisk"
fi
if [ "${{0##*/}}" = "losetup" ] && [ "$1" = "--find" ]; then
    echo /dev/loop-test
fi
""".format(log=log)
        for tool in ("sfdisk", "losetup", "mkfs.exfat", "modprobe", "mount", "umount"):
            path = bin_dir / tool
            path.write_text(fake)
            path.chmod(0o755)
        os.environ["PATH"] = f"{bin_dir}:{os.environ['PATH']}"
        target = self.recovery / "payload.img"
        self.mod.build_image(target, payload)

        self.assertTrue(target.is_file())
        self.assertEqual(target.stat().st_size, self.mod.IMAGE_SIZE)
        calls = log.read_text()
        self.assertIn("mkfs.exfat -L SCOURGE_REC /dev/loop-test", calls)
        self.assertIn("--offset 1048576 --sizelimit", calls)
        self.assertIn("mount -t exfat -o rw,uid=0,gid=0,umask=022 /dev/loop-test", calls)
        self.assertIn("umount ", calls)
        table = Path(f"{log}.sfdisk").read_text()
        self.assertIn("label: dos", table)
        self.assertIn("type=07", table)
        self.assertIn("start=2048, size=129024", table)
        self.assertFalse(target.with_name(target.name + ".tmp").exists())

    def test_status_and_lun_switching(self):
        empty = self.mod.empty_image_path()
        payload = self.mod.payload_image_path()
        self.recovery.mkdir(parents=True, exist_ok=True)
        empty.write_bytes(b"e")
        payload.write_bytes(b"p")
        lun = self.mod.lun_dir()
        (lun / "ro").write_text("0\n")
        (lun / "removable").write_text("1\n")
        (self.gadget / "UDC").write_text("musb-hdrc.4.auto\n")
        self.mod.set_lun_file(empty)
        status = "\n".join(self.mod.status_lines())
        self.assertIn("lun_state=empty", status)
        self.assertIn("UDC=musb-hdrc.4.auto", status)

        self.mod.set_lun_file(payload)
        self.assertIn("lun_state=payload", "\n".join(self.mod.status_lines()))

        self.mod.set_lun_file(empty, rebind=True)
        self.assertEqual((lun / "file").read_text().strip(), str(empty))
        self.assertEqual((self.gadget / "UDC").read_text().strip(), "musb-hdrc.4.auto")

    def test_set_lun_file_requires_storage_function(self):
        shutil.rmtree(self.gadget / "functions/mass_storage.usb0")
        target = self.root / "image.img"
        target.write_bytes(b"x")
        with self.assertRaises(self.mod.RecoveryError):
            self.mod.set_lun_file(target)


class CarNetTests(unittest.TestCase):
    def setUp(self) -> None:
        self.td = tempfile.TemporaryDirectory(prefix="car-net-test-")
        self.root = Path(self.td.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.routes = self.root / "routes"
        self.routes.write_text(
            "default via 192.0.2.1 dev rmnet_usb0\n"
            "10.55.0.0/24 dev usb0 scope link src 10.55.0.2\n"
            "150.171.109.100 dev rmnet_usb1 scope link\n"
        )
        self.ping_ok = self.root / "ping-ok"
        self.ping_ok.write_text("1\n")
        self.resolv = self.root / "resolv.conf"
        self.resolv_orig = "# Generated by Connection Manager\nnameserver 203.0.113.53\n"
        self.resolv.write_text(self.resolv_orig)
        self.backup = self.root / "resolv.orig"
        self.write_fake_tools()
        keys = ("PATH", "OPI_CAR_RESOLV", "OPI_CAR_RESOLV_BACKUP",
                "OPI_CAR_NET_ASSUME_ROOT")
        self.old_env = {key: os.environ.get(key) for key in keys}
        os.environ["PATH"] = f"{self.bin}:{self.old_env['PATH']}"
        os.environ["OPI_CAR_RESOLV"] = str(self.resolv)
        os.environ["OPI_CAR_RESOLV_BACKUP"] = str(self.backup)
        os.environ["OPI_CAR_NET_ASSUME_ROOT"] = "1"

    def tearDown(self) -> None:
        for key, value in self.old_env.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value
        self.td.cleanup()

    def write_fake_tools(self) -> None:
        fake_ip = self.bin / "ip"
        fake_ip.write_text(
            "#!/usr/bin/env python3\n"
            "import sys\n"
            "from pathlib import Path\n"
            f"routes = Path({str(self.routes)!r})\n"
            "args = sys.argv[1:]\n"
            "lines = routes.read_text().splitlines()\n"
            "def parse(line):\n"
            "    parts = line.split()\n"
            "    gw = dev = None; metric = 0\n"
            "    for i, p in enumerate(parts):\n"
            "        if p == 'via': gw = parts[i+1]\n"
            "        if p == 'dev': dev = parts[i+1]\n"
            "        if p == 'metric': metric = int(parts[i+1])\n"
            "    return parts[0], gw, dev, metric\n"
            "def route_line(gw, dev, metric):\n"
            "    s = f'default via {gw} dev {dev}'\n"
            "    if metric: s += f'  metric {metric}'\n"
            "    return s\n"
            "if args[:2] == ['route', '']:\n"
            "    pass\n"
            "cmd = args[1] if len(args) > 1 else 'show'\n"
            "if cmd in ('show', 'list'):\n"
            "    print('\\n'.join(lines))\n"
            "elif cmd in ('add', 'replace', 'del'):\n"
            "    gw = args[args.index('via')+1] if 'via' in args else None\n"
            "    dev = args[args.index('dev')+1] if 'dev' in args else None\n"
            "    metric = int(args[args.index('metric')+1]) if 'metric' in args else 0\n"
            "    def matches(line, check_metric=False):\n"
            "        kind, lgw, ldev, lmetric = parse(line)\n"
            "        if kind != 'default': return False\n"
            "        if gw is not None and lgw != gw: return False\n"
            "        if dev is not None and ldev != dev: return False\n"
            "        if check_metric and lmetric != metric: return False\n"
            "        return True\n"
            "    if cmd == 'del':\n"
            "        lines = [l for l in lines if not matches(l)]\n"
            "    elif cmd == 'replace':\n"
            "        lines = [l for l in lines if parse(l)[0] != 'default' or parse(l)[3] != metric]\n"
            "        lines.append(route_line(gw, dev, metric))\n"
            "    else:\n"
            "        if any(matches(l, check_metric=True) for l in lines):\n"
            "            sys.stderr.write('RTNETLINK answers: File exists\\n')\n"
            "            sys.exit(2)\n"
            "        lines.append(route_line(gw, dev, metric))\n"
            "    routes.write_text('\\n'.join(lines) + '\\n')\n"
            "else:\n"
            "    print('\\n'.join(lines))\n"
        )
        fake_ip.chmod(0o755)
        fake_ping = self.bin / "ping"
        fake_ping.write_text(
            "#!/bin/sh\n"
            f"test -e {self.ping_ok}\n"
        )
        fake_ping.chmod(0o755)

    def run_net(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["sh", str(PI_GADGET / "opi-car-net"), *args],
            capture_output=True, text=True,
        )

    def test_apply_and_restore_route_and_dns(self):
        proc = self.run_net("apply")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        routes = self.routes.read_text()
        self.assertIn("default via 10.55.0.1 dev usb0", routes)
        self.assertIn("default via 192.0.2.1 dev rmnet_usb0  metric 400", routes)
        self.assertIn("150.171.109.100 dev rmnet_usb1 scope link", routes)
        self.assertEqual(
            self.resolv.read_text(),
            "# Managed by opi-car-net (Pi first, public DNS fallbacks)\n"
            "nameserver 10.55.0.1\n"
            "nameserver 1.1.1.1\n"
            "nameserver 8.8.8.8\n",
        )
        self.assertEqual(self.backup.read_text(), self.resolv_orig)

        proc = self.run_net("restore")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        routes = self.routes.read_text()
        self.assertNotIn("via 10.55.0.1", routes)
        self.assertNotIn("metric 400", routes)
        self.assertIn("default via 192.0.2.1 dev rmnet_usb0\n", routes)
        self.assertIn("150.171.109.100 dev rmnet_usb1 scope link", routes)
        self.assertEqual(self.resolv.read_text(), self.resolv_orig)

    def test_apply_clears_a_stale_cellular_fallback(self):
        self.routes.write_text(
            "default via 192.0.2.1 dev rmnet_usb0\n"
            "default via 192.0.2.99 dev rmnet_usb1  metric 400\n"
            "10.55.0.0/24 dev usb0 scope link src 10.55.0.2\n"
        )
        proc = self.run_net("apply")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        routes = self.routes.read_text()
        self.assertNotIn("192.0.2.99", routes)
        self.assertIn("default via 192.0.2.1 dev rmnet_usb0  metric 400", routes)
        self.assertIn("default via 10.55.0.1 dev usb0", routes)

    def test_apply_requires_pi_link(self):
        self.ping_ok.unlink()
        proc = self.run_net("apply")
        self.assertNotEqual(proc.returncode, 0)
        self.assertNotIn("10.55.0.1", self.routes.read_text())
        self.assertEqual(self.resolv.read_text(), self.resolv_orig)

    def test_resolv_symlink_is_preserved(self):
        target = self.root / "tmp-resolv.conf"
        target.write_text(self.resolv_orig)
        self.resolv.unlink()
        self.resolv.symlink_to(target)
        proc = self.run_net("apply")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(self.resolv.is_symlink())
        self.assertIn("nameserver 10.55.0.1", target.read_text())
        proc = self.run_net("restore")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(self.resolv.is_symlink())
        self.assertEqual(target.read_text(), self.resolv_orig)

    def test_dangling_symlink_apply_restore(self):
        """Apply through a dangling resolv.conf symlink creates the target and
        records that no original existed; restore removes only the file it
        created and keeps the symlink."""
        target = self.root / "tmp" / "resolv.conf"
        target.parent.mkdir()
        self.resolv.unlink()
        self.resolv.symlink_to(target)
        state = Path(str(self.backup) + ".state")
        managed = (
            "# Managed by opi-car-net (Pi first, public DNS fallbacks)\n"
            "nameserver 10.55.0.1\n"
            "nameserver 1.1.1.1\n"
            "nameserver 8.8.8.8\n"
        )

        proc = self.run_net("apply")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(self.resolv.is_symlink())
        self.assertEqual(target.read_text(), managed)
        self.assertFalse(self.backup.exists(), "no original existed to back up")
        self.assertEqual(state.read_text().strip(), "absent")

        proc = self.run_net("restore")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(self.resolv.is_symlink(), "restore must keep the symlink")
        self.assertFalse(target.exists(), "restore must remove the file it created")
        self.assertFalse(state.exists())

        # Content that is no longer ours must not be removed by restore.
        proc = self.run_net("apply")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertEqual(target.read_text(), managed)
        foreign = "# Generated by Connection Manager\nnameserver 203.0.113.53\n"
        target.write_text(foreign)
        proc = self.run_net("restore")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(self.resolv.is_symlink())
        self.assertEqual(target.read_text(), foreign,
                         "restore must not remove a file that is not ours")
        self.assertFalse(state.exists())

    def test_absent_state_write_failure_does_not_create_target(self):
        target = self.root / "tmp" / "resolv.conf"
        target.parent.mkdir()
        self.resolv.unlink()
        self.resolv.symlink_to(target)
        old_backup = os.environ["OPI_CAR_RESOLV_BACKUP"]
        os.environ["OPI_CAR_RESOLV_BACKUP"] = str(
            self.root / "missing-state-dir" / "resolv.orig")
        try:
            proc = self.run_net("apply")
            self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertFalse(target.exists(),
                             "apply must not write without state recording")
        finally:
            os.environ["OPI_CAR_RESOLV_BACKUP"] = old_backup

    def test_existing_unreadable_target_is_not_treated_as_absent(self):
        target = self.root / "existing-target"
        target.mkdir()
        self.resolv.unlink()
        self.resolv.symlink_to(target)
        proc = self.run_net("apply")
        self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertTrue(target.is_dir())
        self.assertFalse(Path(str(self.backup) + ".state").exists())

    def test_restore_removal_failure_keeps_state_for_retry(self):
        if os.geteuid() == 0:
            self.skipTest("root can remove through read-only directories")
        target_dir = self.root / "target-sub"
        target_dir.mkdir()
        target = target_dir / "resolv.conf"
        self.resolv.unlink()
        self.resolv.symlink_to(target)
        state = Path(str(self.backup) + ".state")
        proc = self.run_net("apply")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        target_dir.chmod(0o555)
        try:
            proc = self.run_net("restore")
            self.assertNotEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue(target.exists())
            self.assertTrue(state.exists(),
                            "state must be kept when target removal fails")
        finally:
            target_dir.chmod(0o755)


class InstallerTests(unittest.TestCase):
    def test_shell_scripts_parse(self):
        for name in ("opi-usb-gadget", "opi-usb-net", "opi-usb-mode",
                     "opi-status", "opi-car-net", "install.sh",
                     "install-car.sh"):
            proc = subprocess.run(["sh", "-n", str(PI_GADGET / name)],
                                  capture_output=True, text=True)
            self.assertEqual(proc.returncode, 0, f"{name}: {proc.stderr}")

    def test_install_into_staging_root(self):
        with tempfile.TemporaryDirectory(prefix="pi-gadget-install-") as td:
            root = Path(td) / "root"
            proc = subprocess.run(
                ["sh", str(PI_GADGET / "install.sh"), "--root", str(root),
                 "--force-config"],
                capture_output=True, text=True,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertTrue((root / "usr/local/sbin/opi-usb-gadget").is_file())
            mode = (root / "usr/local/sbin/opi-usb-gadget").stat().st_mode
            self.assertTrue(mode & stat.S_IXUSR)
            self.assertIn(
                'MODE="net+storage"',
                (root / "etc/opi-usb-gadget.conf").read_text(),
            )
            self.assertTrue((root / "etc/systemd/system/opi-usb-gadget.service").is_file())
            self.assertTrue((root / "etc/opi-usb-net/bridge/10-opi-br0.netdev").is_file())
            self.assertTrue((root / "etc/dnsmasq.d/opi-usb.conf").is_file())
            self.assertTrue((root / "etc/sysctl.d/90-opi.conf").is_file())

    def test_install_car_dry_run(self):
        proc = subprocess.run(
            ["sh", str(PI_GADGET / "install-car.sh"), "--dry-run"],
            capture_output=True, text=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        self.assertIn("would install /rw_data/pi-gadget/opi-car-net", proc.stdout)
        self.assertIn("would install /etc/systemd/system/opi-car-net.service",
                      proc.stdout)

    def test_installer_preserves_unforced_config_as_dist(self):
        with tempfile.TemporaryDirectory(prefix="pi-gadget-install-") as td:
            root = Path(td) / "root"
            dest = root / "etc/opi-usb-gadget.conf"
            dest.parent.mkdir(parents=True)
            dest.write_text("MODE=\"net+serial\"\n")
            proc = subprocess.run(
                ["sh", str(PI_GADGET / "install.sh"), "--root", str(root)],
                capture_output=True, text=True,
            )
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
            self.assertIn('MODE="net+serial"', dest.read_text())
            self.assertIn(
                'MODE="net+storage"',
                (root / "etc/opi-usb-gadget.conf.dist").read_text(),
            )


if __name__ == "__main__":
    unittest.main()
