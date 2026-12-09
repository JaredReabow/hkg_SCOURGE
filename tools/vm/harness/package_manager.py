# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Disposable host fixtures for the SCOURGE package manager.

These fixtures deliberately contain no OEM material: every bundle is a
synthetic manifest plus synthetic payload bytes, and every target is a
throw-away tree under the test temporary directory. The manager binaries are
built separately by ``packages/manager/scripts/build.sh`` (or a host-target
cargo build); when they are absent the tests using this module skip with the
build instruction instead of pretending to pass.

The helpers here only drive the real manager CLI/API. They do not duplicate
planner, transaction or service-policy logic, so a test failure points at the
manager rather than at a second implementation.
"""
from __future__ import annotations

import hashlib
import json
import os
import shlex
import socket
import subprocess
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Mapping

VM = Path(__file__).resolve().parent.parent
REPO = VM.parent.parent

FIRMWARE = "SCOURGE-VM-FIXTURE"
TEST_SEED = "11" * 32
KEY_ID = "fixture"
MANAGER_BINARIES = ("scourge-pkg", "scourged")

# A build output is preferred over a PATH lookup on purpose: a random system
# binary must never make a package-manager test pass. Set
# SCOURGE_MANAGER_BIN_DIR to test a specific build without touching the repo.
BINARY_DIR_CANDIDATES = (
    REPO / "packages/manager/out/bin",
    REPO / "third_party/rust/build/manager-host/release",
    REPO / "third_party/rust/build/scourge-manager/target"
    "/x86_64-unknown-linux-musl/release",
)


class ManagerUnavailable(RuntimeError):
    """The manager binaries needed by a fixture were not built."""


def manager_binary_dir() -> Path | None:
    configured = os.environ.get("SCOURGE_MANAGER_BIN_DIR")
    if configured:
        path = Path(configured)
        return path if all((path / name).is_file() for name in MANAGER_BINARIES) else None
    for path in BINARY_DIR_CANDIDATES:
        if all((path / name).is_file() for name in MANAGER_BINARIES):
            return path
    return None


def require_manager_binary(name: str = "scourge-pkg") -> Path:
    directory = manager_binary_dir()
    if directory is None:
        raise ManagerUnavailable(
            "manager binaries are not built; run "
            "sh packages/manager/scripts/build.sh or set SCOURGE_MANAGER_BIN_DIR"
        )
    binary = directory / name
    if not binary.is_file():
        raise ManagerUnavailable(f"missing manager binary {binary}")
    return binary


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def make_gates(path: Path, firmware: str = FIRMWARE) -> Path:
    """Write a minimal valid gate table; no OEM hashes are involved."""
    stock = b"0123456789ABCDEF"
    patched = b"0123\x31\xc0\xc3CDEF"
    table = {
        "schema": 1,
        "firmware": firmware,
        "generated_by": "tools/vm package-manager fixture",
        "binary_order": ["fixture"],
        "binaries": [
            {
                "kind": "fixture",
                "label": "VM fixture",
                "path": "/app/bin/AppLauncher",
                "size": len(stock),
                "stock_sha256": sha256(stock),
                "patched_sha256": sha256(patched),
                "stub_hex": "31c0c3",
                "patches": [
                    {"name": "fixture", "offset": 4, "expect_hex": "343536"}
                ],
            }
        ],
        "smack_permissive": {
            "script": "/etc/smack_setup.sh",
            "flag": "/etc/smack_permissive",
            "flag_text": "flag\n",
            "stock_sha256": None,
            "provisioned": False,
            "replacements": [{"label": "fixture", "old": "old", "new": "new"}],
        },
        "limits": {
            "max_payload_file_bytes": 1024 * 1024,
            "max_total_backup_bytes": 8 * 1024 * 1024,
            "free_space_margin_bytes": 0,
        },
    }
    path.write_text(json.dumps(table, indent=2) + "\n")
    return path


class BundleBuilder:
    """Build a synthetic schema-2 bundle without touching OEM material."""

    def __init__(
        self,
        root: Path,
        package_id: str,
        *,
        version: str = "1.0.0",
        class_: str = "app",
        scope: str = "package",
        removable: bool = True,
        display_name: str | None = None,
    ) -> None:
        self.root = Path(root)
        self.package_id = package_id
        self.version = version
        self.class_ = class_
        self.scope = scope
        self.removable = removable
        self.display_name = display_name or package_id
        self.payload: list[dict] = []
        self.files: list[dict] = []
        self.services: list[dict] = []
        self.tiles: list[dict] = []
        self.contributions: list[dict] = []
        self.data: list[dict] = []
        self.relations: dict = {}

    def add_relations(self, **relations) -> dict:
        self.relations.update(relations)
        return self.relations

    def add_contribution(self, descriptor: Mapping) -> dict:
        self.contributions.append(dict(descriptor))
        return self.contributions[-1]

    def add_file(
        self,
        name: str,
        destination: str,
        data: bytes,
        *,
        mode: int = 0o644,
        prior: Mapping | None = None,
        uid: int = 0,
        gid: int = 0,
        preserve_xattrs: bool = False,
    ) -> dict:
        digest = sha256(data)
        (self.root / "payload").mkdir(parents=True, exist_ok=True)
        (self.root / "payload" / name).write_bytes(data)
        self.payload.append({"path": name, "sha256": digest, "size": len(data)})
        entry = {
            "payload": name,
            "destination": destination,
            "sha256": digest,
            "size": len(data),
            "mode": mode,
            "uid": uid,
            "gid": gid,
            "preserve_xattrs": preserve_xattrs,
            "prior": dict(prior or {"kind": "absent"}),
        }
        self.files.append(entry)
        return entry

    def add_service(self, unit: str, *, enable: bool = True,
                    start: str | None = None,
                    listen: list[Mapping] | None = None) -> dict:
        spec = {"unit": unit, "enable": enable}
        if start is not None:
            spec["start"] = start
        if listen:
            spec["listen"] = [dict(entry) for entry in listen]
        self.services.append(spec)
        return spec

    def add_tile(self, tile_id: str, *, order: int, display_name: str,
                 tile_qml: str, page_qml: str, icon: str,
                 allow_driving: bool = False) -> dict:
        spec = {
            "tile_id": tile_id,
            "order": order,
            "display_name": display_name,
            "tile_qml": tile_qml,
            "page_qml": page_qml,
            "icon": icon,
            "allow_driving": allow_driving,
        }
        self.tiles.append(spec)
        return spec

    def add_contribution(self, descriptor: dict) -> dict:
        self.contributions.append(descriptor)
        return descriptor

    def add_data(self, path: str, *, purge_on_remove: bool = False) -> dict:
        spec = {"path": path, "purge_on_remove": purge_on_remove}
        self.data.append(spec)
        return spec

    def add_relation(self, kind: str, name: str, version: int = 1) -> dict:
        if kind not in self.relations:
            raise ValueError(f"unknown relation kind: {kind}")
        spec = {"name": name, "version": version}
        self.relations[kind].append(spec)
        return spec

    def add_replace(self, package_id: str) -> str:
        self.relations["replaces"].append(package_id)
        return package_id

    def build(self) -> Path:
        manifest = {
            "schema": 2,
            "id": self.package_id,
            "version": self.version,
            "class": self.class_,
            "scope": self.scope,
            "lineage": f"scourge.{self.package_id}",
            "display_name": self.display_name,
            "firmware": [FIRMWARE],
            "arch": ["x86_64"],
            "manager_min": "0.7.0",
            "removable": self.removable,
            "payload": self.payload,
            "files": self.files,
            "relations": self.relations,
            "data": self.data,
        }
        if self.services:
            manifest["services"] = self.services
        ui: dict = {}
        if self.tiles:
            ui["tiles"] = self.tiles
        if self.contributions:
            ui["contributions"] = self.contributions
        if ui:
            manifest["ui"] = ui
        if self.relations:
            manifest["relations"] = self.relations
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "manifest.json").write_text(
            json.dumps(manifest, indent=2) + "\n")
        return self.root


class FakeSystemctl:
    """Stateful systemctl replacement for service try/require tests."""

    def __init__(self, root: Path) -> None:
        self.root = Path(root)
        self.root.mkdir(parents=True, exist_ok=True)
        self.script = self.root / "systemctl"
        self.log = self.root / "systemctl.log"
        self.active = self.root / "active"
        self.enabled = self.root / "enabled"
        self.fail_restart = self.root / "fail-restart"
        self.script.write_text(f"""#!/bin/sh
echo "$@" >> {shlex.quote(str(self.log))}
case "$1" in
  is-enabled) test -f {shlex.quote(str(self.enabled))} ;;
  is-active)
    if [ "$2" = "--quiet" ]; then
      test -f {shlex.quote(str(self.active))}
      exit $?
    fi
    if test -f {shlex.quote(str(self.active))}; then
      echo active
      exit 0
    else
      echo inactive
      exit 3
    fi
    ;;
  enable) touch {shlex.quote(str(self.enabled))} ;;
  disable) rm -f {shlex.quote(str(self.enabled))} ;;
  start) touch {shlex.quote(str(self.active))} ;;
  stop) rm -f {shlex.quote(str(self.active))} ;;
  --no-block)
    case "$2" in
      start) touch {shlex.quote(str(self.active))} ;;
      stop) rm -f {shlex.quote(str(self.active))} ;;
    esac
    ;;
  restart)
    if test -f {shlex.quote(str(self.fail_restart))}; then
      rm -f {shlex.quote(str(self.active))}
      exit 1
    fi
    touch {shlex.quote(str(self.active))}
    ;;
  daemon-reload) ;;
  *) exit 2 ;;
esac
""")
        self.script.chmod(0o755)

    def set_state(self, *, enabled: bool = False, active: bool = False,
                  fail_restart: bool = False) -> None:
        for path, present in ((self.enabled, enabled), (self.active, active),
                              (self.fail_restart, fail_restart)):
            if present:
                path.write_text("")
            else:
                path.unlink(missing_ok=True)

    def calls(self) -> list[str]:
        if not self.log.exists():
            return []
        return self.log.read_text().splitlines()


class Fixture:
    """One isolated state root, filesystem root and synthetic gate table."""

    def __init__(self, root: Path, *, systemctl: FakeSystemctl | None = None) -> None:
        self.root = Path(root)
        self.fs = self.root / "fs"
        self.state = self.root / "state"
        self.fs.mkdir(parents=True)
        self.state.mkdir(parents=True)
        self.gates = make_gates(self.root / "gates.json")
        self.systemctl = systemctl
        self.package_bin = require_manager_binary("scourge-pkg")
        self.daemon_bin = require_manager_binary("scourged")

    def env(self, **overrides: str) -> dict[str, str]:
        env = os.environ.copy()
        env.update({
            "SCOURGE_ROOT": str(self.state),
            "SCOURGE_FS_ROOT": str(self.fs),
            "SCOURGE_GATES": str(self.gates),
            "SCOURGE_NO_REMOUNT": "1",
            "SCOURGE_NO_SYSTEMD": "1",
        })
        env.pop("SCOURGE_SYSTEMCTL", None)
        if self.systemctl is not None:
            env.pop("SCOURGE_NO_SYSTEMD", None)
            env["SCOURGE_SYSTEMCTL"] = str(self.systemctl.script)
        env.update(overrides)
        return env

    def run(self, *args: str, env: Mapping[str, str] | None = None,
            timeout: float = 30.0, check: bool = False) -> subprocess.CompletedProcess:
        return subprocess.run(
            [str(self.package_bin), *args],
            env=dict(env or self.env()),
            text=True,
            capture_output=True,
            timeout=timeout,
            check=check,
        )

    def destination(self, absolute: str) -> Path:
        return self.fs / absolute.lstrip("/")

    def write_vehicle(self, value: Mapping | str | None) -> None:
        path = self.state / "vehicle.json"
        if value is None:
            path.unlink(missing_ok=True)
        elif isinstance(value, str):
            path.write_text(value)
        else:
            path.write_text(json.dumps(value) + "\n")

    def parked(self) -> None:
        self.write_vehicle({"gear": "P", "known": True, "age_ms": 0})

    def add_trust_key(self, public_key: str, key_id: str = KEY_ID) -> None:
        trust = self.state / "trust"
        trust.mkdir(parents=True, exist_ok=True)
        (trust / f"{key_id}.pub").write_text(public_key.strip() + "\n")

    def sign(self, bundle: Path, key_id: str = KEY_ID,
             seed: str = TEST_SEED) -> str:
        result = self.run(
            "sign", str(bundle), "--key-id", key_id, "--seed-hex", seed)
        if result.returncode != 0:
            raise AssertionError(f"sign failed: {result.stderr}")
        marker = "public_key="
        if marker not in result.stdout:
            raise AssertionError(f"sign returned no public key: {result.stdout}")
        public = result.stdout.split(marker, 1)[1].strip().splitlines()[0]
        self.add_trust_key(public, key_id)
        return public

    def plan(self, bundle: Path, *, allow_unsigned: bool = False) -> dict:
        args = ["plan", str(bundle), "--json", "--gates", str(self.gates)]
        if allow_unsigned:
            args.append("--allow-unsigned")
        result = self.run(*args)
        if result.returncode != 0:
            raise AssertionError(f"plan failed: {result.stderr}")
        return json.loads(result.stdout)

    @staticmethod
    def hard_warnings(plan: Mapping) -> list[dict]:
        return [w for w in plan.get("warnings", [])
                if w.get("severity") == "hard"]

    def apply(self, bundle: Path, *, allow_unsigned: bool = False,
              accept_hard: bool = True, plan: Mapping | None = None,
              consent_fp: str | None = None, expect_ok: bool = True,
              extra: tuple[str, ...] = ()) -> subprocess.CompletedProcess:
        if plan is None:
            plan = self.plan(bundle, allow_unsigned=allow_unsigned)
        args = ["apply", str(bundle), "--approve", "--gates", str(self.gates)]
        if allow_unsigned:
            args.append("--allow-unsigned")
        if consent_fp is not None:
            args.extend(["--consent-fp", consent_fp])
        if accept_hard:
            hard = self.hard_warnings(plan)
            for warning in hard:
                # A warning with a stable code is accepted by that code; the
                # generated ID remains the identity for uncoded warnings.
                args.extend(["--accept-warning",
                             warning.get("code") or warning["id"]])
            if any(warning.get("h1") for warning in hard):
                args.append("--confirm-h1")
        args.extend(extra)
        result = self.run(*args)
        if expect_ok and result.returncode != 0:
            raise AssertionError(f"apply failed: {result.stderr}")
        if not expect_ok and result.returncode == 0:
            raise AssertionError("apply unexpectedly succeeded")
        return result

    def apply_detached(self, bundle: Path, *, allow_unsigned: bool = False,
                       plan: Mapping | None = None,
                       expect_ok: bool = True) -> subprocess.CompletedProcess:
        if plan is None:
            plan = self.plan(bundle, allow_unsigned=allow_unsigned)
        args = ["apply-detached", str(bundle), "--approve",
                "--gates", str(self.gates)]
        if allow_unsigned:
            args.append("--allow-unsigned")
        hard = self.hard_warnings(plan)
        for warning in hard:
            args.extend(["--accept-warning",
                         warning.get("code") or warning["id"]])
        if any(warning.get("h1") for warning in hard):
            args.append("--confirm-h1")
        result = self.run(*args)
        if expect_ok and result.returncode != 0:
            raise AssertionError(f"apply-detached failed: {result.stderr}")
        if not expect_ok and result.returncode == 0:
            raise AssertionError("apply-detached unexpectedly succeeded")
        return result

    def remove(self, package_id: str, *,
               expect_ok: bool = True) -> subprocess.CompletedProcess:
        result = self.run("remove", package_id, "--approve")
        if expect_ok and result.returncode != 0:
            raise AssertionError(f"remove failed: {result.stderr}")
        if not expect_ok and result.returncode == 0:
            raise AssertionError("remove unexpectedly succeeded")
        return result

    def list(self) -> list[dict]:
        result = self.run("list", "--json")
        if result.returncode != 0:
            raise AssertionError(f"list failed: {result.stderr}")
        return json.loads(result.stdout)

    def status(self, package_id: str) -> dict:
        result = self.run("status", package_id, "--json", "--gates",
                          str(self.gates))
        if result.returncode != 0:
            raise AssertionError(f"status failed: {result.stderr}")
        return json.loads(result.stdout)

    def installed(self, package_id: str) -> dict | None:
        path = self.state / "state" / "installed" / f"{package_id}.json"
        if not path.exists():
            return None
        return json.loads(path.read_text())

    def last_receipt(self) -> dict | None:
        path = self.state / "state" / "receipts" / "last.json"
        if not path.exists():
            return None
        return json.loads(path.read_text())

    def write_oem_layout(self, occupied: list[tuple[int, int]], *,
                         pages: int = 3, cells_per_page: int = 12,
                         all_apps: bool = True) -> None:
        path = self.state / "ui" / "oem_layout.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps({
            "pages": pages,
            "cells_per_page": cells_per_page,
            "occupied": [{"page": page, "cell": cell} for page, cell in occupied],
            "all_apps": all_apps,
        }) + "\n")

    def write_legacy_catalog(self, packages: list[Mapping]) -> None:
        """Write a schema-2 catalog; schema 1 hash lists are rejected, not upgraded."""
        (self.state / "legacy_catalog.json").write_text(
            json.dumps({"schema": 2, "packages": packages}, indent=2) + "\n")

    def layout(self, *, rebuild: bool = False) -> dict:
        args = ["layout", "--json"]
        if rebuild:
            args.append("--rebuild")
        result = self.run(*args)
        if result.returncode != 0:
            raise AssertionError(f"layout failed: {result.stderr}")
        return json.loads(result.stdout)

    def transactions(self) -> list[Path]:
        path = self.state / "state" / "transactions"
        return sorted(path.iterdir()) if path.is_dir() else []

    def jobs(self) -> list[Path]:
        path = self.state / "jobs"
        return sorted(path.glob("*.json"))


class ManagerServer:
    """Context manager for a disposable ``scourged serve`` instance."""

    def __init__(self, fixture: Fixture, *, timeout: float = 5.0) -> None:
        self.fixture = fixture
        self.timeout = timeout
        self.process: subprocess.Popen | None = None
        self.port = 0

    def __enter__(self) -> "ManagerServer":
        with socket.socket() as probe:
            probe.bind(("127.0.0.1", 0))
            self.port = probe.getsockname()[1]
        self.process = subprocess.Popen(
            [str(self.fixture.daemon_bin), "serve", "--bind",
             f"127.0.0.1:{self.port}"],
            env=self.fixture.env(),
            text=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
        )
        deadline = time.monotonic() + self.timeout
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                error = (self.process.stderr.read()
                         if self.process.stderr is not None else "")
                self.__exit__(None, None, None)
                raise AssertionError(f"scourged exited early: {error}")
            try:
                with urllib.request.urlopen(
                        f"http://127.0.0.1:{self.port}/health", timeout=0.5):
                    return self
            except (OSError, urllib.error.URLError):
                time.sleep(0.05)
        self.__exit__(None, None, None)
        raise AssertionError("scourged did not become healthy")

    def __exit__(self, exc_type, exc, tb) -> None:
        if self.process is None:
            return
        self.process.terminate()
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=5)
        if self.process.stderr is not None:
            self.process.stderr.close()

    def request(self, method: str, path: str,
                body: Mapping | None = None) -> tuple[int, dict]:
        status, payload, _ = self.request_full(method, path, body)
        return status, payload

    def request_full(self, method: str, path: str,
                     body: Mapping | None = None) -> tuple[int, dict, dict]:
        data = json.dumps(body).encode() if body is not None else None
        request = urllib.request.Request(
            f"http://127.0.0.1:{self.port}{path}",
            data=data,
            headers={"Content-Type": "application/json"} if data else {},
            method=method,
        )
        try:
            with urllib.request.urlopen(request, timeout=5) as response:
                headers = {name.lower(): value
                           for name, value in response.headers.items()}
                return (response.status,
                        json.loads(response.read().decode()), headers)
        except urllib.error.HTTPError as error:
            headers: dict = {}
            try:
                payload = error.read().decode()
                headers = {name.lower(): value
                           for name, value in error.headers.items()}
            finally:
                error.close()
            try:
                return error.code, json.loads(payload), headers
            except json.JSONDecodeError:
                return error.code, {"raw": payload}, headers
