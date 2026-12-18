#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Verify one unsigned package release: archive, extract, plan, re-hash.

This is the release lane's second half. It answers one question with evidence:
*are these exact bytes the unsigned battery release the manifest and
`release.json` describe?* It never trusts the archive, and it never writes
outside its own throwaway directory.

Order of checks (each one is a stop, not a warning):

1. The archive sha256 equals the `<archive>.sha256` sidecar, and the sidecar
   names this archive (never a different file).
2. The archive extracts into a throwaway directory after rejecting absolute
   names, `.`/`..` components, traversal, backslashes, duplicate entries,
   symlinks, hardlinks, device/FIFO entries and over-size members.
3. The manager's own planner accepts the extracted bundle:
   `plan <dir> --allow-unsigned --json` must report `trust == "unsigned"` and
   the `bundle.unsigned` H1 warning code. The plan runs against a throwaway
   `SCOURGE_ROOT`/`SCOURGE_FS_ROOT` with stub `systemctl`/`dbus-send`
   binaries, so no real service manager, sudo or target path is reachable.
4. `manifest.json` re-hashes to the payload entries it declares, every
   payload member re-hashes to its declared sha256/size, and `payload/`
   carries no undeclared file.
5. `release.json` says `trust == "unsigned"`, carries a 64-hex
   `catalog_sha256` that matches the catalog file next to it, and agrees with
   the archive on the manifest digest, the archive digest, the version and
   the payload list.

The manager plan needs the target's own vendor dbus-send: the bundle declares
a hash-pinned `vendor-copy` system change, and SCOURGE never ships those bytes.
Pass `--vendor-source PATH` (or `--target-root DIR`) to assert the trust
decision with the owner's own file. Without it the plan cannot run, and that
is reported as `plan: deferred` only when `--allow-plan-deferred` is given —
the default is a failure, so a release is never recorded as manager-verified
when it was not.

Usage:
  python3 tools/battery/verify_release.py battery-1.0.1.scpkg \\
      --sha256-file battery-1.0.1.scpkg.sha256 \\
      --manager packages/manager/out/bin/scourge-pkg --json
  python3 tools/battery/verify_release.py ARCHIVE --sha256-file SIDECAR \\
      --manager PKG --vendor-source /path/to/usr/bin/dbus-send

Exit codes: 0 = verified, 1 = verification failure, 2 = usage/environment.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import pack_bundle  # noqa: E402  (shared zstd plumbing and sidecar format)

MANIFEST_NAME = "manifest.json"
PAYLOAD_DIR = "payload"
RELEASE_NAME = "release.json"
CATALOG_DEFAULT = "legacy_catalog.json"
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")
UNSIGNED_CODE = "bundle.unsigned"
MAX_VENDOR_COMPONENT_BYTES = 255
MAX_VENDOR_PATH_BYTES = 4096
MAX_MEMBER_BYTES = 256 * 1024 * 1024
MAX_TOTAL_BYTES = 512 * 1024 * 1024
MAX_ARCHIVE_BYTES = 64 * 1024 * 1024
MAX_TAR_BYTES = 512 * 1024 * 1024
PLAN_TIMEOUT = 300


class VerifyError(RuntimeError):
    """The release does not verify."""


class UsageError(RuntimeError):
    """The tool was not called in a way that can verify anything."""


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_sidecar(sidecar: Path) -> tuple[str, str]:
    """Parse one `sha256  name` line; the name must be the archive's name."""
    try:
        text = sidecar.read_text(encoding="utf-8")
    except OSError as exc:
        raise UsageError(f"cannot read the sidecar {sidecar}: {exc}") from exc
    lines = [line for line in text.splitlines() if line.strip()]
    if len(lines) != 1:
        raise VerifyError(
            f"the sidecar {sidecar.name} must carry exactly one digest line, "
            f"found {len(lines)}"
        )
    parts = lines[0].split("  ", 1)
    if len(parts) != 2:
        raise VerifyError(f"malformed sidecar line: {lines[0]!r}")
    digest, name = parts[0].strip(), parts[1].strip().lstrip("*")
    if not HEX64_RE.fullmatch(digest):
        raise VerifyError(f"sidecar digest is not 64-hex: {digest!r}")
    if not name or "/" in name or name in (".", ".."):
        raise VerifyError(f"sidecar names something other than an archive: {name!r}")
    return digest, name


def check_sidecar(archive: Path, sidecar: Path) -> str:
    digest, name = read_sidecar(sidecar)
    if name != archive.name:
        raise VerifyError(
            f"the sidecar names {name!r} but the archive is {archive.name!r}"
        )
    actual = sha256_file(archive)
    if actual != digest:
        raise VerifyError(
            f"archive sha256 mismatch: sidecar {digest}, archive {actual}"
        )
    return actual


def _member_name(member: tarfile.TarInfo) -> str:
    name = member.name
    while name.startswith("./"):
        name = name[2:]
    if member.isdir() and name.endswith("/"):
        name = name[:-1]
    return name


def _check_member(member: tarfile.TarInfo) -> str:
    name = _member_name(member)
    if not name:
        raise VerifyError("archive has an empty entry name")
    if "\x00" in name:
        raise VerifyError(f"archive entry name contains NUL: {name!r}")
    if name.startswith("/") or name.startswith("\\"):
        raise VerifyError(f"archive entry is an absolute path: {name!r}")
    if re.match(r"^[A-Za-z]:", name):
        raise VerifyError(f"archive entry is a drive path: {name!r}")
    if "\\" in name:
        raise VerifyError(f"archive entry contains a backslash: {name!r}")
    parts = name.split("/")
    for part in parts:
        if part in ("", ".", ".."):
            raise VerifyError(
                f"archive entry has an empty, dot or parent component: {name!r}"
            )
    if member.issym():
        raise VerifyError(f"archive entry is a symlink: {name!r}")
    if member.islnk():
        raise VerifyError(f"archive entry is a hardlink: {name!r}")
    if not (member.isreg() or member.isdir()):
        raise VerifyError(f"archive entry is a special file: {name!r}")
    if member.isreg() and member.size > MAX_MEMBER_BYTES:
        raise VerifyError(
            f"archive member {name!r} is {member.size} bytes, above the "
            f"{MAX_MEMBER_BYTES}-byte limit"
        )
    return name


def decompress_bounded(archive: Path, out_path: Path,
                       zstd: str | None, max_bytes: int) -> None:
    """Decompress with a hard cap, so a compressed bomb cannot fill the disk.

    The packer's own `decompress` is fine for trusted scratch use; this one
    streams the output and stops past `max_bytes`, before the tar is parsed.
    """
    if archive.stat().st_size > MAX_ARCHIVE_BYTES:
        raise VerifyError(
            f"{archive.name} is {archive.stat().st_size} bytes, above the "
            f"{MAX_ARCHIVE_BYTES}-byte archive limit"
        )
    try:
        binary = zstd or pack_bundle.find_zstd()
    except pack_bundle.PackError as exc:
        raise UsageError(str(exc)) from exc
    error_path = out_path.parent / "zstd.err"
    with error_path.open("wb") as errors:
        process = subprocess.Popen(
            [binary, "-d", "-q", "-c", str(archive)],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=errors,
        )
        total = 0
        try:
            with out_path.open("wb") as handle:
                while True:
                    chunk = process.stdout.read1(1024 * 1024) \
                        if hasattr(process.stdout, "read1") \
                        else process.stdout.read(1024 * 1024)
                    if not chunk:
                        break
                    total += len(chunk)
                    if total > max_bytes:
                        process.kill()
                        raise VerifyError(
                            f"{archive.name} expands past the {max_bytes}-byte "
                            "limit; refusing to extract it"
                        )
                    handle.write(chunk)
        finally:
            if process.stdout is not None:
                process.stdout.close()
            if process.poll() is None:
                process.wait()
    if process.returncode != 0:
        text = error_path.read_text(encoding="utf-8", errors="replace").strip()
        raise VerifyError(f"cannot decompress {archive.name}: {text}")
    error_path.unlink()


def extract(archive: Path, dest: Path, zstd: str | None = None) -> dict[str, Any]:
    """Extract into `dest`, rejecting every shape a bundle must never have."""
    dest = dest.resolve()
    dest.mkdir(parents=True, exist_ok=True)
    tar_path = dest.parent / "archive.tar"
    decompress_bounded(archive, tar_path, zstd, MAX_TAR_BYTES)
    seen: dict[str, str] = {}
    files = 0
    total = 0
    try:
        stream = tarfile.open(tar_path, mode="r:")
    except tarfile.TarError as exc:
        raise VerifyError(f"archive is not a readable tar: {exc}") from exc
    with stream:
        try:
            for member in stream:
                name = _check_member(member)
                if name in seen:
                    raise VerifyError(
                        f"archive has duplicate entries for {name!r} "
                        f"({seen[name]} and the current entry)"
                    )
                seen[name] = "file" if member.isreg() else "dir"
                target = dest / name
                if not target.resolve().is_relative_to(dest):
                    raise VerifyError(f"archive entry escapes the bundle: {name!r}")
                if member.isdir():
                    try:
                        target.mkdir(parents=True, exist_ok=True)
                    except OSError as exc:
                        raise VerifyError(
                            f"cannot create the directory entry {name!r}: {exc}"
                        ) from exc
                    continue
                total += member.size
                if total > MAX_TOTAL_BYTES:
                    raise VerifyError(
                        f"archive expands past the {MAX_TOTAL_BYTES}-byte limit"
                    )
                try:
                    target.parent.mkdir(parents=True, exist_ok=True)
                except OSError as exc:
                    raise VerifyError(
                        f"archive entry has an unusable parent: {name!r} ({exc})"
                    ) from exc
                if not target.parent.resolve().is_relative_to(dest):
                    raise VerifyError(f"archive entry has a symlinked parent: {name!r}")
                mode = 0o755 if member.mode & 0o111 else 0o644
                flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL
                flags |= getattr(os, "O_NOFOLLOW", 0)
                try:
                    fd = os.open(target, flags, 0o600)
                except OSError as exc:
                    raise VerifyError(f"cannot extract {name!r}: {exc}") from exc
                with os.fdopen(fd, "wb") as handle:
                    source = stream.extractfile(member)
                    if source is None:
                        raise VerifyError(f"archive member is unreadable: {name!r}")
                    remaining = member.size
                    while remaining:
                        chunk = source.read(min(1024 * 1024, remaining))
                        if not chunk:
                            raise VerifyError(f"archive member is truncated: {name!r}")
                        handle.write(chunk)
                        remaining -= len(chunk)
                os.chmod(target, mode)
                files += 1
        except tarfile.TarError as exc:
            raise VerifyError(f"archive is not a readable tar: {exc}") from exc
    tar_path.unlink()
    return {"root": dest, "files": files, "entries": len(seen)}


def load_json(path: Path, label: str) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise VerifyError(f"missing {label}: {path}") from exc
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise VerifyError(f"invalid {label} {path}: {exc}") from exc


def check_manifest(bundle: Path) -> tuple[dict[str, Any], str, list[dict[str, Any]]]:
    """Re-hash `manifest.json` and every payload member against the manifest."""
    manifest_path = bundle / MANIFEST_NAME
    raw = manifest_path.read_bytes() if manifest_path.is_file() else None
    if raw is None:
        raise VerifyError(f"the archive carries no {MANIFEST_NAME} at its root")
    try:
        manifest = json.loads(raw)
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise VerifyError(f"invalid {MANIFEST_NAME}: {exc}") from exc
    if not isinstance(manifest, dict):
        raise VerifyError(f"{MANIFEST_NAME} is not an object")
    if manifest.get("schema") != 2:
        raise VerifyError(f"{MANIFEST_NAME} is not schema 2")
    declared = manifest.get("payload")
    if not isinstance(declared, list) or not declared:
        raise VerifyError(f"{MANIFEST_NAME} declares no payload")
    members: dict[str, dict[str, Any]] = {}
    ordered: list[dict[str, Any]] = []
    for item in declared:
        if not isinstance(item, dict):
            raise VerifyError("payload entry is not an object")
        member = item.get("path")
        if not isinstance(member, str) or not member or "\\" in member:
            raise VerifyError(f"payload entry has an invalid path: {member!r}")
        if member.startswith("/") or ".." in member.split("/") or "" in member.split("/"):
            raise VerifyError(f"payload path escapes the bundle: {member!r}")
        if member in members:
            raise VerifyError(f"duplicate payload entry: {member!r}")
        digest = item.get("sha256")
        if not isinstance(digest, str) or not HEX64_RE.fullmatch(digest):
            raise VerifyError(f"payload {member} has no 64-hex sha256")
        size = item.get("size")
        if not isinstance(size, int) or size < 0:
            raise VerifyError(f"payload {member} has an invalid size")
        members[member] = item
        ordered.append(item)
    payload_root = bundle / PAYLOAD_DIR
    if not payload_root.is_dir():
        raise VerifyError(f"the archive carries no {PAYLOAD_DIR}/ directory")
    staged: set[str] = set()
    for path in payload_root.rglob("*"):
        if path.is_symlink():
            raise VerifyError(f"payload member is a symlink: {path.name}")
        if path.is_file():
            staged.add(path.relative_to(payload_root).as_posix())
    missing = sorted(set(members) - staged)
    if missing:
        raise VerifyError(f"payload members missing from the archive: {missing}")
    extra = sorted(staged - set(members))
    if extra:
        raise VerifyError(f"undeclared files under {PAYLOAD_DIR}/: {extra}")
    for member in sorted(members):
        item = members[member]
        path = payload_root / member
        if path.stat().st_size != item["size"]:
            raise VerifyError(f"payload size mismatch: {member}")
        if sha256_file(path) != item["sha256"]:
            raise VerifyError(f"payload hash mismatch: {member}")
    return manifest, sha256_bytes(raw), ordered


def _stub_binary(directory: Path, name: str) -> Path:
    path = directory / name
    path.write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
    path.chmod(0o755)
    return path


def plan_environment(work: Path, gates: Path | None) -> dict[str, str]:
    """A closed environment: no real systemctl, dbus-send, home or target."""
    stubs = work / "bin"
    stubs.mkdir(parents=True, exist_ok=True)
    _stub_binary(stubs, "systemctl")
    _stub_binary(stubs, "dbus-send")
    (work / "tmp").mkdir(exist_ok=True)
    (work / "state").mkdir(exist_ok=True)
    (work / "target").mkdir(exist_ok=True)
    env = {
        "PATH": f"{stubs}:/usr/bin:/bin",
        "HOME": str(work),
        "TMPDIR": str(work / "tmp"),
        "LANG": "C",
        "SCOURGE_ROOT": str(work / "state"),
        "SCOURGE_FS_ROOT": str(work / "target"),
        "SCOURGE_SYSTEMCTL": str(stubs / "systemctl"),
        "SCOURGE_DBUS_SEND": str(stubs / "dbus-send"),
    }
    if gates is not None:
        env["SCOURGE_GATES"] = str(gates)
    return env


def vendor_copies(manifest: dict[str, Any]) -> list[dict[str, Any]]:
    changes = manifest.get("system_changes")
    if not isinstance(changes, list):
        return []
    return [change for change in changes
            if isinstance(change, dict) and change.get("kind") == "vendor-copy"]


def vendor_source_parts(source: str) -> list[str]:
    """The components of a vendor-copy source, or a refusal.

    The manifest comes from an untrusted archive, so this is the trust boundary
    for the one path the verifier itself writes: absolute, no empty/`.`/`..`
    components, no NUL, no backslash. The destination is additionally confined
    to the throwaway target root below.
    """
    if not isinstance(source, str) or not source.startswith("/"):
        raise VerifyError(f"vendor-copy source is not absolute: {source!r}")
    if "\x00" in source or "\\" in source:
        raise VerifyError(f"vendor-copy source has an unsafe character: {source!r}")
    parts = source.split("/")[1:]
    if not parts or any(part in ("", ".", "..") for part in parts):
        raise VerifyError(
            f"vendor-copy source has an empty, dot or parent component: {source!r}"
        )
    # A name the filesystem cannot hold must be a refusal, not an OSError
    # later: the source comes from the untrusted archive.
    try:
        encoded = source.encode("utf-8")
    except UnicodeEncodeError as exc:
        raise VerifyError(
            f"vendor-copy source is not valid UTF-8: {exc}"
        ) from exc
    if len(encoded) > MAX_VENDOR_PATH_BYTES:
        raise VerifyError(
            f"vendor-copy source is longer than {MAX_VENDOR_PATH_BYTES} bytes"
        )
    for part in parts:
        if len(part.encode("utf-8")) > MAX_VENDOR_COMPONENT_BYTES:
            raise VerifyError(
                "vendor-copy source has a component longer than "
                f"{MAX_VENDOR_COMPONENT_BYTES} bytes: {part[:32]!r}…"
            )
    return parts


def vendor_candidates(source: str, vendor_source: Path | None,
                      target_root: Path | None) -> list[tuple[Path, bool]]:
    """`(path, explicit)` pairs to try for the pinned vendor bytes.

    An explicit `--vendor-source` must exist: a typo is a usage error, not a
    reason to defer. A `--target-root` or environment candidate that is simply
    absent is skipped, so the next one can still satisfy the pin.
    """
    candidates: list[tuple[Path, bool]] = []
    if vendor_source is not None:
        candidates.append((vendor_source.expanduser(), True))
    if target_root is not None:
        candidates.append((target_root / source.lstrip("/"), False))
    env_source = os.environ.get("SCOURGE_VENDOR_SOURCE")
    if env_source:
        candidates.append((Path(env_source).expanduser(), True))
    return candidates


def materialize_vendor(manifest: dict[str, Any], work: Path,
                       vendor_source: Path | None,
                       target_root: Path | None) -> str | None:
    """Put the pinned vendor bytes in the throwaway target root.

    Returns None when there is nothing to copy, the path used when the bytes
    matched the pin, and "" when the bundle needs vendor bytes but no
    candidate supplied them. A candidate that exists but does not match the
    manifest pin is a failure, never a reason to try the next one.
    """
    copies = vendor_copies(manifest)
    if not copies:
        return None
    if len(copies) > 1:
        raise VerifyError(
            "this release declares more than one vendor-copy; the release "
            "lane verifies the single pinned vendor source"
        )
    change = copies[0]
    source = change.get("source")
    digest = change.get("sha256")
    mode = change.get("mode", 0o755)
    parts = vendor_source_parts(source)
    if not isinstance(digest, str) or not HEX64_RE.fullmatch(digest):
        raise VerifyError("vendor-copy has no 64-hex sha256")
    if mode != 0o755:
        raise VerifyError(f"vendor-copy mode is not 0755: {mode!r}")
    try:
        target = (work / "target").resolve()
        target.mkdir(parents=True, exist_ok=True)
        destination = target.joinpath(*parts)
        resolved = destination.resolve()
    except (OSError, UnicodeError) as exc:
        raise VerifyError(
            f"cannot prepare the vendor-copy destination {source!r}: {exc}"
        ) from exc
    if not resolved.is_relative_to(target):
        raise VerifyError(
            f"vendor-copy destination escapes the throwaway target: {source!r}"
        )
    for candidate, explicit in vendor_candidates(source, vendor_source, target_root):
        if not candidate.exists():
            if explicit:
                raise UsageError(f"vendor source missing: {candidate}")
            continue
        if not candidate.is_file() or candidate.is_symlink():
            raise VerifyError(f"vendor source is not a regular file: {candidate}")
        data = candidate.read_bytes()
        if sha256_bytes(data) != digest:
            raise VerifyError(
                f"vendor source {candidate} does not match the manifest pin "
                f"{digest} (got {sha256_bytes(data)})"
            )
        try:
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
            destination.chmod(0o755)
        except (OSError, UnicodeError) as exc:
            raise VerifyError(
                f"cannot write the vendor copy {source!r}: {exc}"
            ) from exc
        return str(candidate)
    return ""


# Battery 2.0.0 declares a capability requirement on the companion
# power-telemetry package.  The verifier's throwaway state starts empty, so a
# minimal installed provider receipt for that one capability is seeded before
# the plan call; this lets the planner assert the unsigned trust decision
# without weakening the live manager's dependency enforcement.
PLAN_FIXTURE_PROVIDERS = (
    {"id": "scourge.power-telemetry", "version": "0.0.0-plan-fixture",
     "provides": [{"name": "scourge.power-telemetry", "version": 1}]},
)


def seed_plan_providers(work: Path, manifest: dict[str, Any]) -> None:
    requires = (manifest.get("relations") or {}).get("requires") or []
    wanted = {(item.get("name"), item.get("version"))
              for item in requires if isinstance(item, dict)}
    wanted_ranges = {(item.get("name"), item.get("range"))
                     for item in requires if isinstance(item, dict)
                     and item.get("range") is not None}
    installed = work / "state" / "state" / "installed"
    for provider in PLAN_FIXTURE_PROVIDERS:
        satisfied = any(
            cap.get("name") == provider["id"]
            and cap.get("version") == provider["provides"][0]["version"]
            for cap in provider["provides"]
        )
        wanted_by_manifest = any(
            name == provider["id"] and version == provider["provides"][0]["version"]
            for name, version in wanted
        ) or any(name == provider["id"] for name, _ in wanted_ranges)
        if not (satisfied and wanted_by_manifest):
            continue
        installed.mkdir(parents=True, exist_ok=True)
        path = installed / f"{provider['id']}.json"
        path.write_text(json.dumps(provider, indent=2, sort_keys=True) + "\n",
                        encoding="utf-8")


def manager_plan(manager: Path, bundle: Path, work: Path,
                 gates: Path | None, manifest: dict[str, Any],
                 vendor_source: Path | None, target_root: Path | None,
                 allow_deferred: bool) -> dict[str, Any]:
    """Run the manager's planner and assert the unsigned trust decision."""
    if not manager.is_file() or not os.access(manager, os.X_OK):
        raise UsageError(
            f"the manager binary is missing or not executable: {manager} "
            "(build it with sh packages/manager/scripts/build.sh)"
        )
    used_vendor = materialize_vendor(manifest, work, vendor_source, target_root)
    if used_vendor == "":
        reason = (
            "the manifest pins a vendor-copy and no matching vendor source was "
            "supplied (pass --vendor-source PATH or --target-root DIR)"
        )
        if not allow_deferred:
            raise VerifyError(
                f"cannot assert the manager trust decision: {reason}"
            )
        return {"status": "deferred", "reason": reason}
    seed_plan_providers(work, manifest)
    env = plan_environment(work, gates)
    try:
        result = subprocess.run(
            [str(manager), "plan", str(bundle), "--allow-unsigned", "--json"],
            env=env, cwd=work, stdin=subprocess.DEVNULL,
            capture_output=True, text=True, timeout=PLAN_TIMEOUT,
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise VerifyError(f"the manager plan did not run: {exc}") from exc
    if result.returncode != 0:
        raise VerifyError(
            "the manager refused the extracted bundle "
            f"(exit {result.returncode}): {(result.stderr or result.stdout).strip()}"
        )
    try:
        plan = json.loads(result.stdout)
    except json.JSONDecodeError as exc:
        raise VerifyError(f"the manager plan did not print JSON: {exc}") from exc
    trust = plan.get("trust")
    if trust != "unsigned":
        raise VerifyError(
            f"the manager plan reports trust {trust!r}, expected 'unsigned'"
        )
    warnings = plan.get("warnings")
    if not isinstance(warnings, list):
        raise VerifyError("the manager plan printed no warnings list")
    h1 = [warning for warning in warnings
          if isinstance(warning, dict) and warning.get("code") == UNSIGNED_CODE]
    if not h1:
        raise VerifyError(
            f"the manager plan carries no {UNSIGNED_CODE} warning; an unsigned "
            "bundle must always declare it"
        )
    if not any(warning.get("h1") for warning in h1):
        raise VerifyError(f"the {UNSIGNED_CODE} warning is not an H1")
    if plan.get("id") != manifest.get("id"):
        raise VerifyError(
            f"the manager planned package {plan.get('id')!r} but the manifest "
            f"says {manifest.get('id')!r}"
        )
    return {
        "status": "asserted",
        "trust": trust,
        "code": UNSIGNED_CODE,
        "warnings": len(warnings),
        "plan_id": plan.get("plan_id"),
        "vendor_source": used_vendor,
    }


def release_path_for(archive: Path, explicit: Path | None) -> Path:
    return explicit if explicit is not None else archive.parent / RELEASE_NAME


def check_release(release_file: Path, archive: Path, archive_sha: str,
                  manifest: dict[str, Any], manifest_sha: str,
                  payload: list[dict[str, Any]],
                  catalog_override: Path | None,
                  plan_status: str | None = None) -> dict[str, Any]:
    """Cross-check `release.json` against the archive and the catalog file."""
    release = load_json(release_file, "release document")
    if not isinstance(release, dict):
        raise VerifyError(f"{release_file.name} is not an object")
    if release.get("trust") != "unsigned":
        raise VerifyError(
            f"{release_file.name} says trust {release.get('trust')!r}, "
            "expected 'unsigned'"
        )
    verification = release.get("verification")
    claimed_plan = (verification.get("plan")
                    if isinstance(verification, dict) else None)
    transport = (verification.get("transport")
                 if isinstance(verification, dict) else None)
    # The build-time document is pending/pending until the first verifier
    # run; it may then be rewritten to verified with a real plan result. Any
    # other combination is a false claim, including a tampered "pending"
    # transport that keeps an asserted plan.
    if isinstance(verification, dict):
        if transport == "pending":
            if claimed_plan != "pending":
                raise VerifyError(
                    f"{release_file.name} says verification.transport "
                    f"'pending' but verification.plan is {claimed_plan!r}"
                )
        elif transport == "verified":
            if claimed_plan not in ("asserted", "deferred"):
                raise VerifyError(
                    f"{release_file.name} says verification.transport "
                    f"'verified' but verification.plan is {claimed_plan!r}"
                )
            if plan_status is not None and claimed_plan != plan_status:
                raise VerifyError(
                    f"{release_file.name} claims verification.plan "
                    f"{claimed_plan!r} but this run is {plan_status!r}"
                )
        else:
            raise VerifyError(
                f"{release_file.name} has an unknown verification.transport "
                f"{transport!r}; expected 'pending' or 'verified'"
            )
    catalog_sha = release.get("catalog_sha256")
    if not isinstance(catalog_sha, str) or not HEX64_RE.fullmatch(catalog_sha):
        raise VerifyError(
            f"{release_file.name} has no 64-hex catalog_sha256: {catalog_sha!r}"
        )
    catalog = release.get("catalog")
    if isinstance(catalog, dict):
        if catalog.get("sha256") != catalog_sha:
            raise VerifyError(
                f"{release_file.name} catalog.sha256 "
                f"{catalog.get('sha256')!r} disagrees with catalog_sha256 "
                f"{catalog_sha}"
            )
        if catalog.get("schema") != 2:
            raise VerifyError(
                f"{release_file.name} describes catalog schema "
                f"{catalog.get('schema')!r}; expected 2"
            )
    if catalog_override is not None:
        catalog_path = catalog_override
    else:
        name = catalog.get("name") if isinstance(catalog, dict) else None
        if not isinstance(name, str) or not name:
            raise VerifyError(f"{release_file.name} does not name its catalog")
        if name.startswith("/") or "/" in name or name in (".", ".."):
            raise VerifyError(f"catalog name is not a plain file: {name!r}")
        catalog_path = release_file.parent / name
    if not catalog_path.is_file():
        raise VerifyError(f"catalog file missing: {catalog_path}")
    actual_catalog_sha = sha256_file(catalog_path)
    if actual_catalog_sha != catalog_sha:
        raise VerifyError(
            f"catalog_sha256 mismatch: {release_file.name} says {catalog_sha}, "
            f"{catalog_path.name} hashes to {actual_catalog_sha}"
        )
    try:
        catalog_doc = json.loads(catalog_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise VerifyError(f"invalid catalog {catalog_path}: {exc}") from exc
    if not isinstance(catalog_doc, dict) or catalog_doc.get("schema") != 2:
        raise VerifyError(f"{catalog_path.name} is not a schema-2 catalog")

    archive_doc = release.get("archive")
    if not isinstance(archive_doc, dict):
        raise VerifyError(f"{release_file.name} does not describe the archive")
    if archive_doc.get("name") != archive.name:
        raise VerifyError(
            f"{release_file.name} names archive {archive_doc.get('name')!r}, "
            f"not {archive.name!r}"
        )
    if archive_doc.get("sha256") != archive_sha:
        raise VerifyError(
            f"archive sha256 disagrees with {release_file.name}: "
            f"{archive_doc.get('sha256')} vs {archive_sha}"
        )
    if release.get("manifest_sha256") != manifest_sha:
        raise VerifyError(
            f"manifest sha256 disagrees with {release_file.name}: "
            f"{release.get('manifest_sha256')} vs {manifest_sha}"
        )
    if release.get("version") != manifest.get("version"):
        raise VerifyError(
            f"version disagrees with {release_file.name}: "
            f"{release.get('version')!r} vs {manifest.get('version')!r}"
        )
    if release.get("package") != manifest.get("id"):
        raise VerifyError(
            f"{release_file.name} names package {release.get('package')!r}, "
            f"the manifest is {manifest.get('id')!r}"
        )
    declared = release.get("payload")
    normalised = [{"path": item["path"], "sha256": item["sha256"],
                   "size": item["size"]} for item in payload]
    if declared != normalised:
        raise VerifyError(
            f"{release_file.name} payload list does not match the manifest"
        )
    return {
        "trust": release.get("trust"),
        "catalog_sha256": catalog_sha,
        "catalog": catalog_path.name,
        "manifest_sha256": manifest_sha,
        "payload_members": len(normalised),
    }


def verify(archive: Path, sidecar: Path, manager: Path,
           gates: Path | None = None, vendor_source: Path | None = None,
           target_root: Path | None = None, release_file: Path | None = None,
           catalog: Path | None = None, allow_deferred: bool = False,
           keep: bool = False) -> dict[str, Any]:
    archive = archive.resolve()
    sidecar = sidecar.resolve()
    manager = manager.resolve()
    if gates is not None:
        gates = gates.resolve()
    if vendor_source is not None:
        vendor_source = vendor_source.resolve()
    if target_root is not None:
        target_root = target_root.resolve()
    if release_file is not None:
        release_file = release_file.resolve()
    if catalog is not None:
        catalog = catalog.resolve()
    if not archive.is_file():
        raise UsageError(f"archive missing: {archive}")
    if not sidecar.is_file():
        raise UsageError(f"sidecar missing: {sidecar}")
    archive_sha = check_sidecar(archive, sidecar)

    work_root = Path(tempfile.mkdtemp(prefix="scourge-verify-"))
    try:
        extracted = extract(archive, work_root / "bundle")
        bundle = extracted["root"]
        manifest, manifest_sha, payload = check_manifest(bundle)
        plan = manager_plan(manager, bundle, work_root, gates, manifest,
                            vendor_source, target_root, allow_deferred)
        release = check_release(
            release_path_for(archive, release_file), archive, archive_sha,
            manifest, manifest_sha, payload, catalog,
            plan_status=plan["status"],
        )
        report = {
            "archive": {"name": archive.name, "sha256": archive_sha,
                        "size": archive.stat().st_size},
            "bundle": {"files": extracted["files"],
                       "entries": extracted["entries"],
                       "payload_members": len(payload)},
            "manifest": {"sha256": manifest_sha,
                         "id": manifest.get("id"),
                         "version": manifest.get("version")},
            "manager_plan": plan,
            "release": release,
            "trust": "unsigned",
        }
        if keep:
            report["workdir"] = str(work_root)
        return report
    finally:
        if not keep:
            shutil.rmtree(work_root, ignore_errors=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify an unsigned package release end to end."
    )
    parser.add_argument("archive", help="battery-<version>.scpkg")
    parser.add_argument("--sha256-file", required=True, dest="sidecar",
                        help="<archive>.sha256 sidecar")
    parser.add_argument("--manager", required=True,
                        help="scourge-pkg binary used for the plan assertion")
    parser.add_argument("--gates", default=None,
                        help="gate table for the manager plan (default: repo table)")
    parser.add_argument("--vendor-source", default=None,
                        help="the owner's own pinned vendor file (e.g. dbus-send)")
    parser.add_argument("--target-root", default=None,
                        help="an existing target root to read the vendor source from")
    parser.add_argument("--release", default=None,
                        help=f"release document (default: <archive dir>/{RELEASE_NAME})")
    parser.add_argument("--catalog", default=None,
                        help="catalog file (default: the name release.json carries)")
    parser.add_argument("--allow-plan-deferred", action="store_true",
                        help="report a missing vendor source as deferred instead of failing")
    parser.add_argument("--keep", action="store_true",
                        help="keep the throwaway directory for inspection")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    gates = Path(args.gates) if args.gates else None
    if gates is None:
        default_gates = Path(__file__).resolve().parents[2] / "config/update_gates.json"
        gates = default_gates if default_gates.is_file() else None
    try:
        report = verify(
            archive=Path(args.archive),
            sidecar=Path(args.sidecar),
            manager=Path(args.manager),
            gates=gates,
            vendor_source=Path(args.vendor_source) if args.vendor_source else None,
            target_root=Path(args.target_root) if args.target_root else None,
            release_file=Path(args.release) if args.release else None,
            catalog=Path(args.catalog) if args.catalog else None,
            allow_deferred=args.allow_plan_deferred,
            keep=args.keep,
        )
    except UsageError as exc:
        print(f"verify_release: ERROR: {exc}", file=sys.stderr)
        return 2
    except VerifyError as exc:
        print(f"verify_release: FAIL: {exc}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        plan = report["manager_plan"]
        plan_text = (f"asserted ({plan['code']}, {plan['warnings']} warnings)"
                     if plan["status"] == "asserted"
                     else f"deferred — {plan['reason']}")
        print(f"verify_release: archive {report['archive']['name']} "
              f"sha256={report['archive']['sha256']}")
        print(f"verify_release: manifest sha256={report['manifest']['sha256']} "
              f"payload={report['bundle']['payload_members']} files")
        print(f"verify_release: manager plan: {plan_text}")
        print(f"verify_release: release trust={report['release']['trust']} "
              f"catalog={report['release']['catalog']} "
              f"sha256={report['release']['catalog_sha256']}")
        print("verify_release: PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
