#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Release-lane tests: two-build identity and extractor refusals.

Two builds of the same package lane with different `--out` directories must
produce the same bytes: the manifest, the payload digests, the catalog and the
archive. That is what lets a release hash identify the input instead of the
machine, the clock or the umask.

The extractor is then attacked on purpose. A traversal entry, a duplicate
name, a symlink, a hardlink, a FIFO, an absolute name, a tampered payload and
a wrong sidecar must each stop verification, and nothing may be written
outside the throwaway directory.

`scourge-pkg` is required for the two-build lane because `build_release.py`
runs the manager's plan as its last step. Without it those tests skip with a
clear message; the transport tests still run.

Usage:
  python3 tools/battery/tests/test_release.py -v
  SCOURGE_PKG_BIN=/path/to/scourge-pkg python3 tools/battery/tests/test_release.py -v
"""

from __future__ import annotations

import hashlib
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
TOOLS = REPO / "tools/battery"
BUILD = TOOLS / "build_release.py"
VERIFY = TOOLS / "verify_release.py"
PACKAGE = REPO / "packages/battery"
CATALOG = PACKAGE / "package/legacy_catalog.json"
MANAGER = Path(os.environ.get("SCOURGE_PKG_BIN",
                              REPO / "packages/manager/out/bin/scourge-pkg"))
TMP_ROOT = Path(os.environ.get("SCOURGE_RELEASE_TMP", "/tmp/opencode"))
MANAGER_OK = MANAGER.is_file() and os.access(MANAGER, os.X_OK)
SKIP_MANAGER = (f"needs a built scourge-pkg at {MANAGER} "
                "(sh packages/manager/scripts/build.sh)")

sys.path.insert(0, str(TOOLS))
import pack_bundle  # noqa: E402
# The module, under a different name: `verify_release()` below is the CLI
# helper for the same tool.
import verify_release as verifier  # noqa: E402


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def read(path: Path) -> bytes:
    return path.read_bytes()


def run(args: list[str]) -> subprocess.CompletedProcess[str]:
    return subprocess.run(args, stdin=subprocess.DEVNULL,
                          capture_output=True, text=True)


def build_release(out: Path, *extra: str) -> subprocess.CompletedProcess[str]:
    return run([sys.executable, str(BUILD), "--source", str(PACKAGE),
                "--out", str(out), "--version", "1.0.1",
                "--manager", str(MANAGER), *extra])


def verify_release(archive: Path, sidecar: Path,
                   *extra: str) -> subprocess.CompletedProcess[str]:
    return run([sys.executable, str(VERIFY), str(archive),
                "--sha256-file", str(sidecar), "--manager", str(MANAGER),
                *extra])


def write_sidecar(archive: Path, digest: str | None = None) -> Path:
    sidecar = archive.with_name(archive.name + ".sha256")
    sidecar.write_text(pack_bundle.sidecar_line(
        archive.name, digest or pack_bundle.sha256_file(archive)))
    return sidecar


def make_bundle(root: Path) -> Path:
    """A minimal, valid bundle directory with one payload member."""
    payload = root / "payload"
    payload.mkdir(parents=True)
    data = b"alpha\n"
    (payload / "a.txt").write_bytes(data)
    manifest = {
        "schema": 2,
        "id": "battery",
        "version": "1.0.1",
        "payload": [{"path": "a.txt", "sha256": sha256(data),
                     "size": len(data)}],
    }
    (root / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    return root


def rewrite_archive(source: Path, dest: Path,
                    extras: list[tuple[tarfile.TarInfo, bytes | None]]) -> Path:
    """Insert raw tar entries into an existing archive and re-compress it."""
    tar_in = dest.parent / "rewrite-in.tar"
    pack_bundle.decompress(source, tar_in)
    tar_out = dest.parent / "rewrite-out.tar"
    with tarfile.open(tar_in, "r:") as old, \
            tarfile.open(tar_out, "w", format=tarfile.USTAR_FORMAT) as new:
        for member in old:
            handle = old.extractfile(member) if member.isreg() else None
            new.addfile(member, handle)
        for info, data in extras:
            new.addfile(info, io.BytesIO(data) if data is not None else None)
    pack_bundle.compress(tar_out, dest, pack_bundle.find_zstd())
    return dest


def craft_archive(dest: Path,
                  entries: list[tuple[tarfile.TarInfo, bytes | None]]) -> Path:
    """Write a tar.zst from scratch, for archives no packer would produce."""
    tar_out = dest.with_suffix(".tar")
    with tarfile.open(tar_out, "w", format=tarfile.USTAR_FORMAT) as handle:
        for info, data in entries:
            handle.addfile(info, io.BytesIO(data) if data is not None else None)
    pack_bundle.compress(tar_out, dest, pack_bundle.find_zstd())
    return dest


def regular(name: str, data: bytes) -> tuple[tarfile.TarInfo, bytes]:
    info = tarfile.TarInfo(name)
    info.type = tarfile.REGTYPE
    info.size = len(data)
    info.mode = 0o644
    info.mtime = 0
    return info, data


class TwoBuildIdentity(unittest.TestCase):
    """The same input packs to the same bytes, twice, into different paths."""

    @classmethod
    def setUpClass(cls) -> None:
        if not MANAGER_OK:
            raise unittest.SkipTest(SKIP_MANAGER)
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        cls.tmp = tempfile.TemporaryDirectory(prefix="battery-release-", dir=TMP_ROOT)
        cls.root = Path(cls.tmp.name)
        cls.stub = cls.root / "battery_daemon"
        cls.stub.write_text("#!/bin/sh\necho battery-stub\n")
        cls.stub.chmod(0o755)
        cls.out_a = cls.root / "release-a"
        cls.out_b = cls.root / "nested/release-b"
        cls.build_a = build_release(cls.out_a, "--binary", str(cls.stub),
                                    "--json")
        cls.build_b = build_release(cls.out_b, "--binary", str(cls.stub),
                                    "--json")
        cls.release_a = json.loads(read(cls.out_a / "release.json"))
        cls.release_b = json.loads(read(cls.out_b / "release.json"))
        cls.archive_a = cls.out_a / "battery-1.0.1.scpkg"
        cls.archive_b = cls.out_b / "battery-1.0.1.scpkg"

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp.cleanup()

    def test_both_builds_pass(self) -> None:
        self.assertEqual(self.build_a.returncode, 0,
                         self.build_a.stdout + self.build_b.stderr)
        self.assertEqual(self.build_b.returncode, 0,
                         self.build_b.stdout + self.build_b.stderr)

    def test_manifest_bytes_identical(self) -> None:
        self.assertEqual(read(self.out_a / "bundle/manifest.json"),
                         read(self.out_b / "bundle/manifest.json"))
        self.assertEqual(self.release_a["manifest_sha256"],
                         self.release_b["manifest_sha256"])
        self.assertEqual(self.release_a["manifest_sha256"],
                         sha256(read(self.out_a / "bundle/manifest.json")))

    def test_payload_hash_lists_identical(self) -> None:
        self.assertEqual(self.release_a["payload"], self.release_b["payload"])
        self.assertEqual(len(self.release_a["payload"]), 8)
        manifest = json.loads(read(self.out_a / "bundle/manifest.json"))
        listed = {item["path"]: (item["sha256"], item["size"])
                  for item in self.release_a["payload"]}
        declared = {item["path"]: (item["sha256"], item["size"])
                    for item in manifest["payload"]}
        self.assertEqual(listed, declared)

    def test_catalog_bytes_identical(self) -> None:
        self.assertEqual(read(self.out_a / "legacy_catalog.json"),
                         read(self.out_b / "legacy_catalog.json"))
        self.assertEqual(read(self.out_a / "legacy_catalog.json"), read(CATALOG))
        self.assertEqual(self.release_a["catalog_sha256"],
                         self.release_b["catalog_sha256"])
        self.assertEqual(self.release_a["catalog_sha256"],
                         sha256(read(self.out_a / "legacy_catalog.json")))
        self.assertEqual(read(self.out_a / "legacy_catalog.json.sha256"),
                         read(self.out_b / "legacy_catalog.json.sha256"))

    def test_archive_bytes_identical(self) -> None:
        self.assertEqual(read(self.archive_a), read(self.archive_b))
        self.assertEqual(self.release_a["archive"]["sha256"],
                         self.release_b["archive"]["sha256"])
        self.assertEqual(self.release_a["archive"]["sha256"],
                         sha256(read(self.archive_a)))
        self.assertEqual(read(self.archive_a.with_name(
            self.archive_a.name + ".sha256")),
            read(self.archive_b.with_name(self.archive_b.name + ".sha256")))

    def test_release_document_identical(self) -> None:
        self.assertEqual(read(self.out_a / "release.json"),
                         read(self.out_b / "release.json"))

    def test_release_document_trust_and_catalog(self) -> None:
        release = self.release_a
        self.assertEqual(release["trust"], "unsigned")
        self.assertEqual(release["package"], "battery")
        self.assertEqual(release["version"], "1.0.1")
        self.assertEqual(release["claim"], "offline-only")
        self.assertRegex(release["catalog_sha256"], r"^[0-9a-f]{64}$")
        self.assertEqual(release["catalog_sha256"], release["catalog"]["sha256"])
        self.assertEqual(release["catalog"]["schema"], 2)
        self.assertEqual(release["archive"]["name"], "battery-1.0.1.scpkg")
        self.assertEqual(release["verification"]["transport"], "verified")
        self.assertIn(release["verification"]["plan"], {"asserted", "deferred"})
        self.assertFalse((self.out_a / "bundle/manifest.sig").exists())

    def test_archive_layout(self) -> None:
        tar_path = self.root / "layout.tar"
        pack_bundle.decompress(self.archive_a, tar_path)
        with tarfile.open(tar_path, "r:") as archive:
            members = list(archive)
            names = [member.name for member in members]
            self.assertIn("manifest.json", names)
            directories = [member.name for member in members if member.isdir()]
            self.assertIn("payload", directories)
            self.assertIn("payload/bin", directories)
            self.assertIn("payload/bin/battery_daemon", names)
            self.assertNotIn("manifest.sig", names)
            self.assertFalse(any(name.startswith("/") or ".." in name.split("/")
                                 for name in names))
            for member in members:
                self.assertEqual(member.mtime, 0)
                self.assertEqual((member.uid, member.gid), (0, 0))
                self.assertIn(member.mode & 0o777, {0o644, 0o755})

    def test_verify_accepts_the_release(self) -> None:
        sidecar = self.archive_a.with_name(self.archive_a.name + ".sha256")
        result = verify_release(self.archive_a, sidecar, "--json",
                                "--allow-plan-deferred")
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        self.assertEqual(report["trust"], "unsigned")
        self.assertEqual(report["release"]["trust"], "unsigned")
        self.assertEqual(report["release"]["catalog_sha256"],
                         self.release_a["catalog_sha256"])
        self.assertEqual(report["manager_plan"]["status"], "deferred")

    def test_a_tampered_plan_claim_is_refused(self) -> None:
        # The final document must not claim a stronger plan result than the
        # run that just happened; a deferred run cannot be recorded as
        # asserted.
        release = json.loads(read(self.out_a / "release.json"))
        release["verification"]["plan"] = "asserted"
        tampered = self.out_a / "release-tampered.json"
        tampered.write_text(json.dumps(release, indent=2, sort_keys=True) + "\n")
        sidecar = self.archive_a.with_name(self.archive_a.name + ".sha256")
        result = verify_release(self.archive_a, sidecar,
                                "--release", str(tampered),
                                "--allow-plan-deferred")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("verification.plan", result.stderr)

    def test_a_pending_transport_cannot_claim_an_asserted_plan(self) -> None:
        release = json.loads(read(self.out_a / "release.json"))
        release["verification"]["transport"] = "pending"
        release["verification"]["plan"] = "asserted"
        tampered = self.out_a / "release-pending-tampered.json"
        tampered.write_text(json.dumps(release, indent=2, sort_keys=True) + "\n")
        sidecar = self.archive_a.with_name(self.archive_a.name + ".sha256")
        result = verify_release(self.archive_a, sidecar,
                                "--release", str(tampered),
                                "--allow-plan-deferred")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("verification.plan", result.stderr)

    def test_verify_is_strict_without_a_vendor_source(self) -> None:
        sidecar = self.archive_a.with_name(self.archive_a.name + ".sha256")
        result = verify_release(self.archive_a, sidecar)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("vendor source", result.stderr)


class PlanAssertion(unittest.TestCase):
    """With the pinned vendor bytes the manager's trust decision is asserted."""

    @classmethod
    def setUpClass(cls) -> None:
        if not MANAGER_OK:
            raise unittest.SkipTest(SKIP_MANAGER)
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        cls.tmp = tempfile.TemporaryDirectory(prefix="battery-release-plan-",
                                              dir=TMP_ROOT)
        cls.root = Path(cls.tmp.name)
        cls.stub = cls.root / "battery_daemon"
        cls.stub.write_text("#!/bin/sh\necho battery-stub\n")
        cls.stub.chmod(0o755)
        cls.vendor = cls.root / "dbus-send"
        cls.vendor.write_bytes(b"#!/bin/sh\nexit 0\n")
        cls.vendor.chmod(0o755)
        cls.pins = cls.root / "vendor-pins.json"
        cls.pins.write_text(json.dumps({
            "schema": 1,
            "firmware": "fixture",
            "files": {"/usr/bin/dbus-send": {
                "sha256": sha256(cls.vendor.read_bytes()),
                "size": cls.vendor.stat().st_size,
                "mode": 0o755,
            }},
        }, indent=2) + "\n")
        cls.out = cls.root / "release"
        cls.result = build_release(
            cls.out, "--binary", str(cls.stub), "--vendor-pins", str(cls.pins),
            "--vendor-source", str(cls.vendor), "--require-plan", "--json")
        cls.archive = cls.out / "battery-1.0.1.scpkg"
        cls.sidecar = cls.archive.with_name(cls.archive.name + ".sha256")

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp.cleanup()

    def test_build_asserts_the_plan(self) -> None:
        self.assertEqual(self.result.returncode, 0,
                         self.result.stdout + self.result.stderr)
        release = json.loads(read(self.out / "release.json"))
        self.assertEqual(release["verification"]["plan"], "asserted")
        self.assertEqual(release["trust"], "unsigned")

    def test_verify_asserts_unsigned_trust_and_h1(self) -> None:
        result = verify_release(self.archive, self.sidecar,
                                "--vendor-source", str(self.vendor), "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        report = json.loads(result.stdout)
        plan = report["manager_plan"]
        self.assertEqual(plan["status"], "asserted")
        self.assertEqual(plan["trust"], "unsigned")
        self.assertEqual(plan["code"], "bundle.unsigned")
        self.assertEqual(report["trust"], "unsigned")

    def test_a_mismatched_vendor_source_is_refused(self) -> None:
        other = self.root / "wrong-dbus-send"
        other.write_bytes(b"#!/bin/sh\nexit 1\n")
        result = verify_release(self.archive, self.sidecar,
                                "--vendor-source", str(other))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not match the manifest pin", result.stderr)


class ExtractorRefusals(unittest.TestCase):
    """Every archive shape a bundle must never have is a stop."""

    @classmethod
    def setUpClass(cls) -> None:
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        cls.tmp = tempfile.TemporaryDirectory(prefix="battery-release-bad-",
                                              dir=TMP_ROOT)
        cls.root = Path(cls.tmp.name)
        cls.bundle = make_bundle(cls.root / "good")
        cls.good = cls.root / "good.scpkg"
        pack_bundle.pack_directory(cls.bundle, cls.good)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp.cleanup()

    def reject(self, archive: Path, sidecar: Path, needle: str) -> None:
        result = verify_release(archive, sidecar)
        self.assertNotEqual(result.returncode, 0,
                            f"{archive.name} was accepted:\n{result.stdout}")
        self.assertIn(needle, result.stderr)
        self.assertFalse((self.root / "escape.txt").exists())
        self.assertFalse(Path("/tmp/escape.txt").exists())

    @unittest.skipUnless(MANAGER_OK, SKIP_MANAGER)
    def test_good_archive_extracts(self) -> None:
        # Control: extraction and the payload re-hash pass, and the manager is
        # the first stage that refuses this deliberately minimal manifest.
        sidecar = write_sidecar(self.good)
        result = verify_release(self.good, sidecar)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("manager refused the extracted bundle", result.stderr)

    def test_traversal_entry_is_refused(self) -> None:
        archive = self.root / "traversal.scpkg"
        info, data = regular("../escape.txt", b"nope\n")
        rewrite_archive(self.good, archive, [(info, data)])
        self.reject(archive, write_sidecar(archive), "parent component")

    def test_absolute_entry_is_refused(self) -> None:
        archive = self.root / "absolute.scpkg"
        info, data = regular("/tmp/escape.txt", b"nope\n")
        rewrite_archive(self.good, archive, [(info, data)])
        self.reject(archive, write_sidecar(archive), "absolute path")

    def test_duplicate_entry_is_refused(self) -> None:
        archive = self.root / "duplicate.scpkg"
        info, data = regular("payload/a.txt", b"alpha\n")
        rewrite_archive(self.good, archive, [(info, data)])
        self.reject(archive, write_sidecar(archive), "duplicate entries")

    def test_symlink_entry_is_refused(self) -> None:
        archive = self.root / "symlink.scpkg"
        info = tarfile.TarInfo("payload/link")
        info.type = tarfile.SYMTYPE
        info.linkname = "/etc/passwd"
        rewrite_archive(self.good, archive, [(info, None)])
        self.reject(archive, write_sidecar(archive), "symlink")

    def test_hardlink_entry_is_refused(self) -> None:
        archive = self.root / "hardlink.scpkg"
        info = tarfile.TarInfo("payload/link")
        info.type = tarfile.LNKTYPE
        info.linkname = "payload/a.txt"
        rewrite_archive(self.good, archive, [(info, None)])
        self.reject(archive, write_sidecar(archive), "hardlink")

    def test_special_file_is_refused(self) -> None:
        archive = self.root / "fifo.scpkg"
        info = tarfile.TarInfo("payload/fifo")
        info.type = tarfile.FIFOTYPE
        rewrite_archive(self.good, archive, [(info, None)])
        self.reject(archive, write_sidecar(archive), "special file")

    def test_wrong_sidecar_is_refused(self) -> None:
        archive = self.root / "wrong-sidecar.scpkg"
        pack_bundle.pack_directory(self.bundle, archive)
        sidecar = write_sidecar(archive, digest="0" * 64)
        self.reject(archive, sidecar, "sha256 mismatch")

    def test_undeclared_payload_member_is_refused(self) -> None:
        archive = self.root / "undeclared.scpkg"
        info, data = regular("payload/b.txt", b"beta\n")
        rewrite_archive(self.good, archive, [(info, data)])
        self.reject(archive, write_sidecar(archive), "undeclared files")

    def test_payload_hash_mismatch_is_refused(self) -> None:
        archive = self.root / "hash-mismatch.scpkg"
        manifest = {
            "schema": 2,
            "id": "battery",
            "version": "1.0.1",
            "payload": [{"path": "a.txt", "sha256": "ab" * 32, "size": 6}],
        }
        info, data = regular("manifest.json",
                             (json.dumps(manifest) + "\n").encode("utf-8"))
        payload_info, payload_data = regular("payload/a.txt", b"alpha\n")
        craft_archive(archive, [(info, data), (payload_info, payload_data)])
        self.reject(archive, write_sidecar(archive), "payload hash mismatch")

    def test_a_vendor_source_traversal_is_refused_before_any_write(self) -> None:
        bundle = make_bundle(self.root / "vendor-escape")
        manifest = json.loads(read(bundle / "manifest.json"))
        data = b"vendor\n"
        canary = self.root / "vendor-canary"
        # Enough `..` to leave any temp root; a vulnerable destination would
        # recreate this exact path outside the throwaway directory.
        source = "/" + "../" * 64 + str(canary).lstrip("/")
        manifest["system_changes"] = [{
            "kind": "vendor-copy", "source": source,
            "sha256": sha256(data), "mode": 0o755,
        }]
        (bundle / "manifest.json").write_text(
            json.dumps(manifest, indent=2) + "\n")
        archive = self.root / "vendor-escape.scpkg"
        pack_bundle.pack_directory(bundle, archive)
        vendor = self.root / "vendor-source"
        vendor.write_bytes(data)
        vendor.chmod(0o755)
        # The manifest is rejected before the planner runs; use any existing
        # executable so the test does not depend on a built scourge-pkg.
        result = verify_release(archive, write_sidecar(archive),
                                "--manager", sys.executable,
                                "--vendor-source", str(vendor))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("vendor-copy source", result.stderr)
        self.assertNotIn("Traceback", result.stderr)
        self.assertFalse(canary.exists(), "the verifier wrote outside its workdir")

    def test_a_vendor_source_with_a_lone_surrogate_is_refused(self) -> None:
        bundle = make_bundle(self.root / "vendor-surrogate")
        manifest = json.loads(read(bundle / "manifest.json"))
        data = b"vendor\n"
        manifest["system_changes"] = [{
            "kind": "vendor-copy", "source": "/a\ud800b",
            "sha256": sha256(data), "mode": 0o755,
        }]
        (bundle / "manifest.json").write_text(
            json.dumps(manifest, indent=2) + "\n")
        archive = self.root / "vendor-surrogate.scpkg"
        pack_bundle.pack_directory(bundle, archive)
        vendor = self.root / "vendor-source-surrogate"
        vendor.write_bytes(data)
        vendor.chmod(0o755)
        result = verify_release(archive, write_sidecar(archive),
                                "--manager", sys.executable,
                                "--vendor-source", str(vendor))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("vendor-copy source", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_a_vendor_source_with_an_overlong_component_is_refused(self) -> None:
        bundle = make_bundle(self.root / "vendor-long")
        manifest = json.loads(read(bundle / "manifest.json"))
        data = b"vendor\n"
        manifest["system_changes"] = [{
            "kind": "vendor-copy", "source": "/" + "a" * 300,
            "sha256": sha256(data), "mode": 0o755,
        }]
        (bundle / "manifest.json").write_text(
            json.dumps(manifest, indent=2) + "\n")
        archive = self.root / "vendor-long.scpkg"
        pack_bundle.pack_directory(bundle, archive)
        vendor = self.root / "vendor-source-long"
        vendor.write_bytes(data)
        vendor.chmod(0o755)
        result = verify_release(archive, write_sidecar(archive),
                                "--manager", sys.executable,
                                "--vendor-source", str(vendor))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("vendor-copy source", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_a_truncated_tar_member_is_a_clean_failure(self) -> None:
        tar_out = self.root / "truncated.tar"
        with tarfile.open(tar_out, "w") as handle:
            info, data = regular("payload/a.txt", b"x" * 4096)
            handle.addfile(info, io.BytesIO(data))
        raw = read(tar_out)
        tar_out.write_bytes(raw[:1024])  # header + half the declared data
        archive = self.root / "truncated.scpkg"
        pack_bundle.compress(tar_out, archive, pack_bundle.find_zstd())
        sidecar = write_sidecar(archive)
        result = verify_release(archive, sidecar)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("readable tar", result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_missing_manager_is_a_usage_error(self) -> None:
        sidecar = write_sidecar(self.good)
        result = run([sys.executable, str(VERIFY), str(self.good),
                      "--sha256-file", str(sidecar),
                      "--manager", str(self.root / "no-such-manager")])
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("manager binary is missing", result.stderr)


class PackRefusals(unittest.TestCase):
    """A bundle that cannot be packed deterministically is refused."""

    def test_a_hardlinked_source_file_is_refused(self) -> None:
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="battery-release-link-",
                                         dir=TMP_ROOT) as tmp:
            bundle = make_bundle(Path(tmp) / "bundle")
            os.link(bundle / "manifest.json", bundle / "manifest-link.json")
            with self.assertRaises(pack_bundle.PackError) as caught:
                pack_bundle.pack_directory(bundle, Path(tmp) / "out.scpkg")
            self.assertIn("hardlinked", str(caught.exception))


class BoundedDecompression(unittest.TestCase):
    """Decompression stops before a bomb can fill the disk."""

    def test_expansion_past_the_cap_is_refused(self) -> None:
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="battery-release-bomb-",
                                         dir=TMP_ROOT) as tmp:
            root = Path(tmp)
            tar_out = root / "bomb.tar"
            with tarfile.open(tar_out, "w") as handle:
                info, data = regular("payload/a.txt", b"x" * 4096)
                handle.addfile(info, io.BytesIO(data))
            archive = root / "bomb.scpkg"
            pack_bundle.compress(tar_out, archive, pack_bundle.find_zstd())
            out = root / "bomb-out.tar"
            with self.assertRaises(verifier.VerifyError) as caught:
                verifier.decompress_bounded(archive, out, None, 1024)
            self.assertIn("expands past", str(caught.exception))
            self.assertLessEqual(out.stat().st_size, 1024)

    def test_a_non_zstd_archive_is_a_verify_failure(self) -> None:
        TMP_ROOT.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix="battery-release-garbage-",
                                         dir=TMP_ROOT) as tmp:
            root = Path(tmp)
            archive = root / "garbage.scpkg"
            archive.write_bytes(b"not a zstd frame\n")
            with self.assertRaises(verifier.VerifyError) as caught:
                verifier.decompress_bounded(archive, root / "out.tar", None,
                                                  1024 * 1024)
            self.assertIn("cannot decompress", str(caught.exception))


if __name__ == "__main__":
    unittest.main()
