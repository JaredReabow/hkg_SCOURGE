#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host tests for scourge-shot-put with a fake ssh and fake screenshooter."""

from __future__ import annotations

import importlib.machinery
import importlib.util
import json
import os
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import time
import unittest
import zlib
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
PUT = PACKAGE / "host" / "scourge-shot-put"
PAYLOAD = PACKAGE / "payload" / "bin" / "scourge-shot"


def make_png(path: Path, width: int = 2, height: int = 1) -> None:
    def chunk(kind: bytes, payload: bytes) -> bytes:
        return (struct.pack(">I", len(payload)) + kind + payload +
                struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF))

    row = b"\x00" + (b"\xff\x00\x00" * width)
    raw = row * height
    path.write_bytes(
        b"\x89PNG\r\n\x1a\n" +
        chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) +
        chunk(b"IDAT", zlib.compress(raw)) +
        chunk(b"IEND", b"")
    )


class ShotPutTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="scourge-shot-put-")
        self.root = Path(self._tmp.name)
        self.bin = self.root / "bin"
        self.runtime = self.root / "run"
        self.out = self.root / "out"
        self.car_save = self.root / "car-save"
        self.marker = self.root / "ssh-called"
        for directory in (self.bin, self.runtime, self.out, self.car_save):
            directory.mkdir()
        wayland = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        wayland.bind(str(self.runtime / "wayland-0"))
        wayland.close()

        self.good = self.root / "good.png"
        make_png(self.good)

        self.shooter = self.root / "screenshooter"
        self.shooter.write_text(
            "#!/bin/sh\n"
            "set -u\n"
            'case "${FAKE_SHOT_MODE:-ok}" in\n'
            '    ok) cp "${FAKE_PNG:?}" "$1" ;;\n'
            '    fail) echo "fake screenshooter failure" >&2; exit 7 ;;\n'
            '    bad) printf "not a png" > "$1" ;;\n'
            '    *) echo "unknown mode" >&2; exit 9 ;;\n'
            "esac\n"
        )
        self.shooter.chmod(0o755)

        (self.bin / "pidof").write_text("#!/bin/sh\necho 12345\n")
        (self.bin / "pidof").chmod(0o755)
        (self.bin / "ssh").write_text(
            "#!/bin/sh\n"
            "set -u\n"
            "last=\n"
            'for arg in "$@"; do last=$arg; done\n'
            'if [ -n "${FAKE_SSH_MARKER:-}" ]; then printf "ssh\\n" >> "$FAKE_SSH_MARKER"; fi\n'
            'if [ "${FAKE_SSH_FAIL:-0}" = 1 ]; then echo "fake ssh failure" >&2; exit 255; fi\n'
            'if [ "${FAKE_SSH_EMIT_THEN_FAIL:-0}" = 1 ]; then\n'
            '    sh -c "$last"\n'
            '    echo "fake post-frame failure" >&2\n'
            '    exit 255\n'
            'fi\n'
            'exec sh -c "$last"\n'
        )
        (self.bin / "ssh").chmod(0o755)

        self.env = os.environ.copy()
        self.env.update({
            "PATH": f"{self.bin}{os.pathsep}{self.env.get('PATH', '')}",
            "FAKE_PNG": str(self.good),
            "FAKE_SHOT_MODE": "ok",
            "FAKE_SSH_MARKER": str(self.marker),
        })

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def load_module(self):
        loader = importlib.machinery.SourceFileLoader(
            "scourge_shot_put", str(PUT))
        spec = importlib.util.spec_from_loader(loader.name, loader)
        module = importlib.util.module_from_spec(spec)
        loader.exec_module(module)
        return module

    def base_command(self) -> list[str]:
        return [
            sys.executable, str(PUT),
            "--no-profile", "--host", "test@car",
            "--remote-bin", str(PAYLOAD),
            "--remote-runtime-dir", str(self.runtime),
            "--remote-screenshooter", str(self.shooter),
            "--remote-save-dir", str(self.car_save),
            "--remote-max-bytes", "104857600",
        ]

    def run_put(self, *args: str, env: dict[str, str] | None = None,
                confirm: bool = True,
                cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
        environment = dict(self.env)
        if confirm:
            environment["SCOURGE_CAR_CONFIRM"] = "1"
        else:
            environment.pop("SCOURGE_CAR_CONFIRM", None)
        if env:
            environment.update(env)
        return subprocess.run(
            self.base_command() + list(args),
            capture_output=True, text=True, env=environment, timeout=20, cwd=cwd,
        )

    def run_raw(self, *args: str, env: dict[str, str] | None = None,
                confirm: bool = True) -> subprocess.CompletedProcess[str]:
        environment = dict(self.env)
        if confirm:
            environment["SCOURGE_CAR_CONFIRM"] = "1"
        else:
            environment.pop("SCOURGE_CAR_CONFIRM", None)
        if env:
            environment.update(env)
        return subprocess.run(
            [sys.executable, str(PUT), *args],
            capture_output=True, text=True, env=environment, timeout=20,
        )

    def test_dry_run_does_not_connect(self) -> None:
        completed = self.run_put("--dry-run", "--json", confirm=False)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertTrue(payload["dry_run"])
        self.assertIn("--frames", payload["remote"])
        self.assertFalse(self.marker.exists())

    def test_confirmation_required(self) -> None:
        output = self.out / "home.png"
        completed = self.run_put("--output", str(output), confirm=False)
        self.assertEqual(completed.returncode, 2, completed.stderr)
        self.assertIn("SCOURGE_CAR_CONFIRM", completed.stderr)
        self.assertFalse(output.exists())
        self.assertFalse(self.marker.exists())

    def test_single_capture(self) -> None:
        output = self.out / "home.png"
        completed = self.run_put("--output", str(output), "--json")
        self.assertEqual(completed.returncode, 0, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertTrue(payload["ok"], payload)
        self.assertEqual(len(payload["frames"]), 1)
        frame = payload["frames"][0]
        self.assertEqual(Path(frame["path"]), output)
        self.assertEqual((frame["width"], frame["height"]), (2, 1))
        self.assertEqual(output.stat().st_mode & 0o777, 0o600)
        self.assertEqual(output.read_bytes(), self.good.read_bytes())
        self.assertEqual(
            len(list(self.car_save.glob("scourge-shot-*.png"))), 1)
        self.assertTrue(self.marker.exists())

    def test_no_save_car(self) -> None:
        output = self.out / "nosave.png"
        completed = self.run_put(
            "--output", str(output), "--no-save-car")
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertTrue(output.is_file())
        self.assertEqual(list(self.car_save.glob("scourge-shot-*.png")), [])

    def test_rotation_on_car(self) -> None:
        now = time.time()
        for index, name in enumerate((
                "scourge-shot-old-1.png",
                "scourge-shot-old-2.png",
                "scourge-shot-old-3.png")):
            path = self.car_save / name
            path.write_bytes(b"x" * 1000)
            stamp = now - 100 + index
            os.utime(path, (stamp, stamp))
        output = self.out / "rotated.png"
        completed = self.run_put(
            "--output", str(output),
            "--remote-max-bytes", "2500")
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertFalse((self.car_save / "scourge-shot-old-1.png").exists())
        self.assertTrue((self.car_save / "scourge-shot-old-2.png").exists())
        self.assertTrue((self.car_save / "scourge-shot-old-3.png").exists())
        self.assertEqual(
            len(list(self.car_save.glob("scourge-shot-*.png"))), 3)

    def test_burst_names_and_counts(self) -> None:
        base = self.out / "burst.png"
        completed = self.run_put(
            "--shots", "3", "--interval", "0", "--output", str(base), "--json")
        self.assertEqual(completed.returncode, 0, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertTrue(payload["ok"], payload)
        self.assertEqual(len(payload["frames"]), 3)
        for index in range(1, 4):
            path = self.out / f"burst-{index:03d}.png"
            self.assertTrue(path.is_file(), path)
        self.assertEqual(
            len(list(self.car_save.glob("scourge-shot-*.png"))), 3)

    def test_capture_failure(self) -> None:
        output = self.out / "fail.png"
        completed = self.run_put(
            "--output", str(output), env={"FAKE_SHOT_MODE": "fail"})
        self.assertEqual(completed.returncode, 3, completed.stderr)
        self.assertIn("SCOURGE_SHOT_FAIL", completed.stderr)
        self.assertFalse(output.exists())

    def test_invalid_png(self) -> None:
        output = self.out / "bad.png"
        completed = self.run_put(
            "--output", str(output), env={"FAKE_SHOT_MODE": "bad"})
        self.assertEqual(completed.returncode, 3, completed.stderr)
        self.assertFalse(output.exists())

    def test_overwrite_and_force(self) -> None:
        output = self.out / "home.png"
        first = self.run_put("--output", str(output))
        self.assertEqual(first.returncode, 0, first.stderr)
        second = self.run_put("--output", str(output))
        self.assertEqual(second.returncode, 4, second.stderr)
        third = self.run_put("--output", str(output), "--force")
        self.assertEqual(third.returncode, 0, third.stderr)
        self.assertEqual(output.read_bytes(), self.good.read_bytes())

    def test_symlink_refused(self) -> None:
        target = self.out / "target.png"
        link = self.out / "link.png"
        link.symlink_to(target)
        completed = self.run_put("--output", str(link), "--force")
        self.assertEqual(completed.returncode, 4, completed.stderr)
        self.assertFalse(target.exists())

    def test_tracked_output_refused(self) -> None:
        probe = PACKAGE / "tests" / "tracked-guard-probe.png"
        probe.unlink(missing_ok=True)
        try:
            completed = self.run_put("--output", str(probe))
            self.assertEqual(completed.returncode, 4, completed.stderr)
            self.assertIn("refusing", completed.stderr)
            self.assertFalse(probe.exists())
        finally:
            probe.unlink(missing_ok=True)

    def test_relative_output_from_package_cwd(self) -> None:
        captures = PACKAGE / "captures"
        captures.mkdir(exist_ok=True)
        probe = captures / "relative-probe.png"
        probe.unlink(missing_ok=True)
        try:
            completed = self.run_put(
                "--output", "captures/relative-probe.png", cwd=PACKAGE)
            self.assertEqual(completed.returncode, 4, completed.stderr)
            self.assertIn("refusing", completed.stderr)
            self.assertFalse(probe.exists())
        finally:
            probe.unlink(missing_ok=True)
            try:
                captures.rmdir()
            except OSError:
                pass

    def test_tracked_but_ignored_is_refused(self) -> None:
        repo = self.root / "repo"
        repo.mkdir()
        subprocess.run(["git", "-C", str(repo), "init", "-q"], check=True)
        (repo / ".gitignore").write_text("ignored/\n")
        (repo / "ignored").mkdir()
        tracked = repo / "ignored" / "tracked.png"
        tracked.write_bytes(b"tracked")
        subprocess.run(["git", "-C", str(repo), "add", ".gitignore"], check=True)
        subprocess.run(
            ["git", "-C", str(repo), "add", "-f", "ignored/tracked.png"],
            check=True,
        )
        module = self.load_module()
        original = module.REPO_ROOT
        module.REPO_ROOT = repo
        try:
            with self.assertRaises(module.OutputError):
                module.ensure_ignored(tracked, False)
            module.ensure_ignored(repo / "ignored" / "new.png", False)
            with self.assertRaises(module.OutputError):
                module.ensure_ignored(repo / "plain.png", False)
            module.ensure_ignored(tracked, True)
        finally:
            module.REPO_ROOT = original

    def test_allow_tracked_output(self) -> None:
        probe = PACKAGE / "tests" / "allowed-probe.png"
        probe.unlink(missing_ok=True)
        try:
            completed = self.run_put("--output", str(probe), "--allow-tracked")
            self.assertEqual(completed.returncode, 0, completed.stderr)
            self.assertTrue(probe.is_file())
        finally:
            probe.unlink(missing_ok=True)

    def test_frame_parser_rejects_duplicates_and_extra(self) -> None:
        module = self.load_module()
        png = self.good.read_bytes()
        frame = f"SCOURGE_SHOT 1 {len(png)}\n".encode() + png
        with self.assertRaises(module.CaptureError):
            module.parse_frames(frame + frame, 2)
        with self.assertRaises(module.CaptureError):
            module.parse_frames(frame + frame, 1)

    def test_frames_then_ssh_failure(self) -> None:
        output = self.out / "partial.png"
        completed = self.run_put(
            "--output", str(output), "--json",
            env={"FAKE_SSH_EMIT_THEN_FAIL": "1"})
        self.assertEqual(completed.returncode, 3, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertFalse(payload["ok"], payload)
        self.assertEqual(payload["ssh_returncode"], 255)
        self.assertTrue(output.is_file())

    def test_rejects_non_finite_timeout(self) -> None:
        for value in ("nan", "inf"):
            completed = self.run_put("--timeout", value)
            self.assertEqual(completed.returncode, 2, completed.stderr)
            self.assertFalse(self.marker.exists())

    def test_check_rejects_shots(self) -> None:
        completed = self.run_put("--check", "--shots", "2")
        self.assertEqual(completed.returncode, 2, completed.stderr)
        self.assertFalse(self.marker.exists())

    def test_fifo_force_refused(self) -> None:
        fifo = self.out / "fifo.png"
        os.mkfifo(fifo)
        try:
            completed = self.run_put("--output", str(fifo), "--force")
            self.assertEqual(completed.returncode, 4, completed.stderr)
            self.assertIn("not a regular file", completed.stderr)
            self.assertTrue(stat.S_ISFIFO(fifo.stat().st_mode))
        finally:
            fifo.unlink(missing_ok=True)

    def test_missing_ssh(self) -> None:
        empty = self.root / "empty-bin"
        empty.mkdir()
        output = self.out / "nossh.png"
        completed = self.run_put(
            "--output", str(output), env={"PATH": str(empty)})
        self.assertEqual(completed.returncode, 3, completed.stderr)
        self.assertIn("cannot run ssh", completed.stderr)
        self.assertFalse(output.exists())

    def test_interval_format(self) -> None:
        completed = self.run_put(
            "--interval", "0.00001", "--dry-run", "--json", confirm=False)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        remote = json.loads(completed.stdout)["remote"]
        self.assertIn("0.00001", remote)
        self.assertNotIn("1e-05", remote)

    def test_missing_output_directory(self) -> None:
        output = self.out / "missing" / "home.png"
        completed = self.run_put("--output", str(output))
        self.assertEqual(completed.returncode, 4, completed.stderr)
        self.assertFalse(output.exists())

    def test_profile_and_cli_override(self) -> None:
        profile = self.root / "car_ssh.local"
        profile.write_text(
            'CAR_SSH_HOST="profile@car"\n'
            "CAR_SSH_PORT='2244'\n"
            "CAR_SSH_JUMP=pi@example:2222\n"
            "# CAR_SSH_IDENTITY=/not/used\n"
        )
        completed = self.run_raw(
            "--profile", str(profile), "--dry-run", "--json", confirm=False)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertEqual(payload["host"], "profile@car")
        self.assertEqual(payload["jump"], "pi@example:2222")
        self.assertIn("2244", payload["ssh"])

        completed = self.run_raw(
            "--profile", str(profile), "--host", "cli@car",
            "--dry-run", "--json", confirm=False)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertEqual(json.loads(completed.stdout)["host"], "cli@car")

    def test_check(self) -> None:
        completed = self.run_put("--check", "--json")
        self.assertEqual(completed.returncode, 0, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertTrue(payload["ok"], payload)
        self.assertEqual(payload["ssh_returncode"], 0)
        self.assertEqual(payload["socket"], "present")
        self.assertEqual(payload["version"], "0.2.1")
        self.assertEqual(payload["save_dir"], str(self.car_save))
        self.assertEqual(payload["max_bytes"], 104857600)
        self.assertEqual(payload["save_bytes"], 0)

    def test_check_ssh_failure(self) -> None:
        completed = self.run_put(
            "--check", "--json",
            env={"FAKE_SSH_EMIT_THEN_FAIL": "1"})
        self.assertEqual(completed.returncode, 3, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertFalse(payload["ok"], payload)
        self.assertEqual(payload["ssh_returncode"], 255)
        self.assertIn("fake post-frame failure", payload["remote_stderr"])

    def test_ssh_failure(self) -> None:
        completed = self.run_put(
            "--output", str(self.out / "home.png"),
            env={"FAKE_SSH_FAIL": "1"})
        self.assertEqual(completed.returncode, 3, completed.stderr)
        self.assertIn("SSH capture failed", completed.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
