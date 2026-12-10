#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Pack a package bundle directory into a deterministic `.scpkg` tar.zst.

A bundle is a directory with `manifest.json`, `payload/` and, for a signed
bundle, `manifest.sig` (docs/25 §2). The archive is transport only: the
manager reads the extracted directory, so nothing in the archive is trusted
beyond the manifest and its hashes.

Determinism is the point. Packing the same input twice produces identical
bytes, so a release hash identifies the input and not the machine, the clock
or the umask:

* entries are sorted by name, and directory entries sort before their
  children (`payload/` < `payload/bin` < `payload/bin/battery_daemon`);
* every entry carries `mtime=0`, `uid=gid=0`, empty `uname`/`gname`;
* modes are normalised to `0755` (any execute bit) or `0644`;
* the tar is `ustar` (no PAX extensions, so no host-dependent records);
* the compressor is invoked with a fixed level and a single thread.

A non-deterministic input is refused, never packed best-effort: symlinks,
hardlinks, special files, absolute names, `..`, dot components, duplicate or
Unicode-colliding names and payload entries the manifest does not declare all
stop the tool.

Compression uses the `zstd` CLI (default `/usr/bin/zstd`, then `PATH`). There
is no pure-Python fallback on purpose: any other encoder would produce a
different (still valid but unverifiable-against-this-tool) archive, so the
tool fails with an actionable message instead of silently changing the
format.

Usage:
  python3 tools/battery/pack_bundle.py <bundle-dir> --out /tmp/battery.scpkg
  python3 tools/battery/pack_bundle.py <bundle-dir> --out DIR --version 1.0.1

Writes `<archive>.sha256` beside the archive as `sha256  <name>\\n`
(`sha256sum -c` compatible). Offline only: no network, no target access.
"""

from __future__ import annotations

import argparse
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
import unicodedata
from pathlib import Path
from typing import Any

ARCHIVE_SUFFIX = ".scpkg"
SIDECAR_SUFFIX = ".sha256"
MANIFEST_NAME = "manifest.json"
PAYLOAD_DIR = "payload"
SIGNATURE_NAME = "manifest.sig"
ARCHIVE_PREFIX = "battery-"

# A release version ends up in a file name, so it is validated narrowly: a
# numeric core (x.y.z) with an optional suffix, never a path component.
VERSION_RE = re.compile(r"^[0-9][0-9A-Za-z.+-]{0,63}$")
HEX64_RE = re.compile(r"^[0-9a-f]{64}$")

FILE_MODE_EXEC = 0o755
FILE_MODE_PLAIN = 0o644
DIR_MODE = 0o755
MAX_NAME_BYTES = 250
MAX_MEMBER_BYTES = 256 * 1024 * 1024
ZSTD_LEVEL = 19


class PackError(RuntimeError):
    """The input cannot be packed as a deterministic bundle."""


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sidecar_line(name: str, digest: str) -> str:
    """One `sha256sum -c` line: two spaces between the digest and the name."""
    return f"{digest}  {name}\n"


def write_sidecar(path: Path, name: str, digest: str) -> Path:
    sidecar = path.with_name(path.name + SIDECAR_SUFFIX)
    sidecar.write_text(sidecar_line(name, digest), encoding="utf-8")
    return sidecar


def find_zstd(explicit: str | None = None) -> str:
    """The zstd CLI: the explicit path, `/usr/bin/zstd`, then `PATH`."""
    candidates: list[str] = []
    if explicit:
        candidates.append(explicit)
    candidates.append("/usr/bin/zstd")
    found = shutil.which("zstd")
    if found:
        candidates.append(found)
    for candidate in candidates:
        path = Path(candidate)
        if path.is_file() and os.access(path, os.X_OK):
            return str(path)
    raise PackError(
        "the zstd CLI is required to pack a bundle and was not found "
        "(looked at --zstd, /usr/bin/zstd and PATH); install zstd or pass "
        "--zstd PATH — there is deliberately no fallback compressor because "
        "it would change the archive bytes"
    )


def compress(tar_path: Path, out_path: Path, zstd: str) -> None:
    result = subprocess.run(
        [zstd, f"-{ZSTD_LEVEL}", "-T1", "-q", "-f", str(tar_path),
         "-o", str(out_path)],
        capture_output=True, text=True,
    )
    if result.returncode != 0:
        raise PackError(
            f"zstd failed ({result.returncode}): "
            f"{(result.stderr or result.stdout).strip()}"
        )


def decompress(archive: Path, out_path: Path, zstd: str | None = None) -> None:
    """Decompress an archive to `out_path` (used by the extractor and tests)."""
    binary = zstd or find_zstd()
    result = subprocess.run(
        [binary, "-d", "-q", "-f", str(archive), "-o", str(out_path)],
        capture_output=True, text=True,
    )
    if result.returncode != 0:
        raise PackError(
            f"cannot decompress {archive.name}: "
            f"{(result.stderr or result.stdout).strip()}"
        )


def normalize_mode(mode: int, is_dir: bool) -> int:
    """One mode per kind, independent of the packing host's umask."""
    if is_dir:
        return DIR_MODE
    return FILE_MODE_EXEC if mode & 0o111 else FILE_MODE_PLAIN


def _check_member_name(rel: str) -> None:
    if not rel:
        raise PackError("empty entry name")
    if "\x00" in rel:
        raise PackError(f"entry name contains NUL: {rel!r}")
    if rel.startswith("/"):
        raise PackError(f"absolute entry name: {rel!r}")
    if "\\" in rel:
        raise PackError(f"entry name contains a backslash: {rel!r}")
    if len(rel.encode("utf-8")) > MAX_NAME_BYTES:
        raise PackError(f"entry name is too long for ustar: {rel!r}")
    parts = rel.split("/")
    for part in parts:
        if part in ("", ".", ".."):
            raise PackError(f"entry name has an empty, dot or parent component: {rel!r}")


def collect_entries(root: Path) -> list[tuple[str, str]]:
    """Sorted `(relative name, kind)` for a bundle tree; kinds: `dir`, `file`.

    Symlinks, hardlink-shaped entries and special files are refused: a bundle
    is data, and the transport must not be able to point outside itself.
    """
    entries: list[tuple[str, str]] = []
    seen: dict[str, str] = {}

    def walk(directory: Path, prefix: str) -> None:
        try:
            with os.scandir(directory) as scanned:
                children = sorted(scanned, key=lambda entry: entry.name)
        except OSError as exc:
            raise PackError(f"cannot read {directory}: {exc}") from exc
        for child in children:
            rel = f"{prefix}{child.name}"
            _check_member_name(rel)
            key = unicodedata.normalize("NFC", rel)
            if key in seen:
                raise PackError(
                    f"duplicate entry after Unicode normalisation: "
                    f"{rel!r} collides with {seen[key]!r}"
                )
            seen[key] = rel
            if child.is_symlink():
                raise PackError(f"symlink in bundle: {rel}")
            if child.is_dir(follow_symlinks=False):
                entries.append((rel, "dir"))
                walk(Path(child.path), rel + "/")
            elif child.is_file(follow_symlinks=False):
                status = child.stat(follow_symlinks=False)
                if status.st_nlink > 1:
                    raise PackError(f"hardlinked file in bundle: {rel}")
                entries.append((rel, "file"))
            else:
                raise PackError(f"special file in bundle: {rel}")

    walk(root, "")
    return entries


def load_manifest(path: Path) -> dict[str, Any]:
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise PackError(f"bundle has no {MANIFEST_NAME}: {path}") from exc
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise PackError(f"invalid {MANIFEST_NAME} in {path}: {exc}") from exc
    if not isinstance(manifest, dict):
        raise PackError(f"{MANIFEST_NAME} is not an object")
    return manifest


def check_bundle_shape(root: Path, manifest: dict[str, Any]) -> list[dict[str, Any]]:
    """The bundle is exactly what the manifest declares, plus its own files."""
    payload_dir = root / PAYLOAD_DIR
    if not payload_dir.is_dir() or payload_dir.is_symlink():
        raise PackError(f"bundle has no {PAYLOAD_DIR}/ directory: {root}")
    declared = manifest.get("payload")
    if not isinstance(declared, list) or not declared:
        raise PackError(f"{MANIFEST_NAME} declares no payload")
    members: dict[str, dict[str, Any]] = {}
    for item in declared:
        if not isinstance(item, dict):
            raise PackError("payload entry is not an object")
        member = item.get("path")
        if not isinstance(member, str) or not member:
            raise PackError("payload entry has no path")
        _check_member_name(member)
        if member in members:
            raise PackError(f"duplicate payload member: {member}")
        digest = item.get("sha256")
        if not isinstance(digest, str) or not HEX64_RE.fullmatch(digest):
            raise PackError(f"payload {member} has no 64-hex sha256")
        size = item.get("size")
        if not isinstance(size, int) or size < 0:
            raise PackError(f"payload {member} has an invalid size")
        members[member] = item

    staged: set[str] = set()
    for path in payload_dir.rglob("*"):
        if path.is_symlink():
            raise PackError(f"symlink under payload/: {path.relative_to(root)}")
        if path.is_file():
            staged.add(path.relative_to(payload_dir).as_posix())
    missing = sorted(set(members) - staged)
    extra = sorted(staged - set(members))
    if missing:
        raise PackError(f"payload members missing from {PAYLOAD_DIR}/: {missing}")
    if extra:
        raise PackError(f"undeclared files under {PAYLOAD_DIR}/: {extra}")
    for member, item in sorted(members.items()):
        path = payload_dir / member
        if path.stat().st_size != item["size"]:
            raise PackError(f"payload size drift: {member}")
        if sha256_file(path) != item["sha256"]:
            raise PackError(f"payload hash drift: {member}")
    return [members[member] for member in sorted(members)]


def _open_regular(path: Path) -> tuple[int, int]:
    """Open a bundle member without following a symlink; return (fd, size).

    The walk already refused symlinks; opening with `O_NOFOLLOW` and checking
    `fstat` closes the window between the walk and the read, so a member
    swapped for a link can never smuggle outside bytes into the archive.
    """
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    try:
        fd = os.open(path, flags)
    except OSError as exc:
        raise PackError(f"cannot open bundle member {path}: {exc}") from exc
    info = os.fstat(fd)
    if not stat.S_ISREG(info.st_mode):
        os.close(fd)
        raise PackError(f"bundle member is not a regular file: {path}")
    return fd, info.st_size


def write_tar(root: Path, entries: list[tuple[str, str]], tar_path: Path) -> None:
    """Write the ustar archive; every header field is fixed by this function."""
    try:
        handle = tarfile.open(tar_path, "w", format=tarfile.USTAR_FORMAT)
    except OSError as exc:
        raise PackError(f"cannot create {tar_path}: {exc}") from exc
    with handle:
        for rel, kind in entries:
            source = root / rel
            info = tarfile.TarInfo(name=rel + "/" if kind == "dir" else rel)
            info.uid = 0
            info.gid = 0
            info.uname = ""
            info.gname = ""
            info.mtime = 0
            try:
                if kind == "dir":
                    status = os.lstat(source)
                    if not stat.S_ISDIR(status.st_mode):
                        raise PackError(f"bundle entry changed type: {rel}")
                    info.type = tarfile.DIRTYPE
                    info.size = 0
                    info.mode = normalize_mode(status.st_mode, True)
                    handle.addfile(info)
                else:
                    fd, size = _open_regular(source)
                    if size > MAX_MEMBER_BYTES:
                        os.close(fd)
                        raise PackError(f"bundle member is too large: {rel}")
                    status = os.fstat(fd)
                    info.type = tarfile.REGTYPE
                    info.size = size
                    info.mode = normalize_mode(status.st_mode, False)
                    with os.fdopen(fd, "rb") as payload:
                        handle.addfile(info, payload)
            except (OSError, ValueError) as exc:
                raise PackError(f"cannot add {rel}: {exc}") from exc


def pack_directory(
    root: Path,
    out: Path,
    version: str | None = None,
    zstd: str | None = None,
    self_check: bool = True,
) -> dict[str, Any]:
    """Pack `root` into `out`; returns the archive report.

    `self_check` packs the same input a second time and requires identical
    bytes, so a host that would break determinism fails here instead of at a
    user's hash comparison.
    """
    root = root.resolve()
    if not root.is_dir():
        raise PackError(f"bundle directory missing: {root}")
    manifest = load_manifest(root / MANIFEST_NAME)
    payload = check_bundle_shape(root, manifest)
    manifest_version = manifest.get("version")
    if not isinstance(manifest_version, str) or not VERSION_RE.fullmatch(manifest_version):
        raise PackError(f"manifest version is not a release version: {manifest_version!r}")
    if version is not None and version != manifest_version:
        raise PackError(
            f"--version {version} does not match the manifest version "
            f"{manifest_version}; the archive name must not lie"
        )
    release_version = version or manifest_version
    binary = find_zstd(zstd)
    entries = collect_entries(root)
    names = {name.rstrip("/") for name, _ in entries}
    if MANIFEST_NAME not in names:
        raise PackError(f"bundle has no {MANIFEST_NAME} at its root")

    out = out.resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    report = {
        "archive": str(out),
        "version": release_version,
        "entries": len(entries),
        "payload_members": len(payload),
        "manifest_sha256": sha256_bytes((root / MANIFEST_NAME).read_bytes()),
        "compressor": binary,
        "deterministic": True,
        # A signed bundle is optional compatibility; the unsigned lane only
        # records what it saw and never produces one.
        "signed": SIGNATURE_NAME in names,
    }
    with tempfile.TemporaryDirectory(prefix="battery-pack-") as tmp:
        tmpdir = Path(tmp)
        tar_path = tmpdir / "bundle.tar"
        write_tar(root, entries, tar_path)
        staged = tmpdir / "bundle.tar.zst"
        compress(tar_path, staged, binary)
        digest = sha256_file(staged)
        if self_check:
            second_tar = tmpdir / "bundle-2.tar"
            write_tar(root, entries, second_tar)
            second = tmpdir / "bundle-2.tar.zst"
            compress(second_tar, second, binary)
            if second.read_bytes() != staged.read_bytes():
                raise PackError(
                    "packing the same input twice produced different bytes; "
                    "the host compressor or the input tree is not deterministic"
                )
            if sha256_file(second) != digest:
                raise PackError("determinism self-check hash mismatch")
        shutil.copyfile(staged, out)
    digest = sha256_file(out)
    report["sha256"] = digest
    report["size"] = out.stat().st_size
    report["sidecar"] = str(write_sidecar(out, out.name, digest))
    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Pack a package bundle into a deterministic .scpkg tar.zst."
    )
    parser.add_argument("bundle", help="bundle directory (manifest.json + payload/)")
    parser.add_argument("--out", default=None,
                        help="archive path, or a directory to write "
                             f"{ARCHIVE_PREFIX}<version>{ARCHIVE_SUFFIX} into")
    parser.add_argument("--version", default=None,
                        help="release version (must match the manifest)")
    parser.add_argument("--zstd", default=None, help="zstd CLI path")
    parser.add_argument("--no-self-check", action="store_true",
                        help="skip the second pack (not recommended)")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    root = Path(args.bundle)
    try:
        manifest = load_manifest(root / MANIFEST_NAME)
        version = args.version or manifest.get("version")
        if not isinstance(version, str) or not VERSION_RE.fullmatch(version):
            raise PackError(f"invalid release version: {version!r}")
        name = f"{ARCHIVE_PREFIX}{version}{ARCHIVE_SUFFIX}"
        if args.out is None:
            out = Path(name)
        else:
            out = Path(args.out)
            if out.is_dir() or args.out.endswith("/"):
                out = out / name
        report = pack_directory(root, out, version=version,
                                zstd=args.zstd,
                                self_check=not args.no_self_check)
    except PackError as exc:
        print(f"pack_bundle: ERROR: {exc}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(f"pack_bundle: packed {report['entries']} entries -> {report['archive']}")
        print(f"pack_bundle: sha256={report['sha256']} size={report['size']}")
        print(f"pack_bundle: sidecar={report['sidecar']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
