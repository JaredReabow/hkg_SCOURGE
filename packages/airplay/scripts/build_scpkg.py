#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Build the draft schema-2 AirPlay .scpkg bundles.

This is host/offline scaffolding for the package-platform workstream. The
schema-2 manager, trust store and adapter host are not in this tree yet, so
these bundles are not installable as finished packages.

The output is a deterministic tar+gzip archive named <id>-<version>.scpkg
containing manifest.json, payload/ and, when signed, manifest.sig. The
signature is a detached Ed25519 signature over the exact manifest.json bytes.
No key is generated or stored here; the owner supplies a path with --key or
SCOURGE_SIGNING_KEY. --allow-unsigned is for local smoke builds only and marks
the manifest as unsigned.
"""
from __future__ import annotations

import argparse
import gzip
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
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]

QML_COMPONENT = "app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay"
QML_PAGE = "app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay"
BIN_DIR = "app/share/scourge/packages/airplay/bin"
CONFIG_DIR = "app/share/scourge/packages/airplay"
LICENSES_DIR = "app/share/scourge/packages/airplay/licenses"
SERVICE_TARGET = "/etc/systemd/system/airplay-receiver.service"

OWNER_QML_COMPONENT = ("app/share/AppHomeScreen/qml_eco3.0/component/"
                       "scourge-packages/airplay-owner-override")
OWNER_QML_PAGE = ("app/share/AppHomeScreen/qml_eco3.0/HomeScreen/"
                  "scourge-packages/airplay-owner-override")
OWNER_BIN_DIR = "app/share/scourge/packages/airplay-owner-override/bin"
OWNER_CONFIG_DIR = "app/share/scourge/packages/airplay-owner-override"
OWNER_SERVICE_TARGET = "/etc/systemd/system/airplay-owner-override.service"

ALLOWED_TARGET_PREFIXES = (
    "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/",
    "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay/",
    "/app/share/scourge/packages/airplay/",
    "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay-owner-override/",
    "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay-owner-override/",
    "/app/share/scourge/packages/airplay-owner-override/",
)
ALLOWED_TARGETS = (SERVICE_TARGET, OWNER_SERVICE_TARGET)

# Package bundles must never carry the legacy USB installer or its marker.
FORBIDDEN_BUNDLE_TEXT = (
    "patch_advanced.sh",
    "run_stuff.sh",
    "run_stuff_restore.sh",
    "run_stuff_diag.sh",
    "manifest.md5",
    "/rw_data/airplay/bin",
    "AIRPLAY_PAYLOAD_260128",
    "Wants=carplay_mdnsd.service",
    "Restart=always",
    "AirPlayPage.qml",
    "AirPlayTile.qml",
)

VARIANTS = {
    "airplay": {
        "manifest": ROOT / "package/manifest.airplay.json",
        "config": ROOT / "package/config/airplay.json",
        "bin_dir": BIN_DIR,
        "qml_component": QML_COMPONENT,
        "qml_page": QML_PAGE,
        "config_target": "app/share/scourge/packages/airplay/airplay.json.example",
        "licenses_dir": LICENSES_DIR,
        "unit_source": ROOT / "artifacts/systemd/airplay-receiver.service",
        "unit_target": SERVICE_TARGET,
        "notice_target": None,
    },
    "airplay-owner-override": {
        "manifest": ROOT / "package/manifest.airplay-owner-override.json",
        "config": ROOT / "package/config/airplay-owner-override.json",
        "bin_dir": OWNER_BIN_DIR,
        "qml_component": OWNER_QML_COMPONENT,
        "qml_page": OWNER_QML_PAGE,
        "config_target": "app/share/scourge/packages/airplay-owner-override/airplay.json.example",
        "licenses_dir": "app/share/scourge/packages/airplay-owner-override/licenses",
        "unit_source": ROOT / "artifacts/systemd/airplay-owner-override.service",
        "unit_target": OWNER_SERVICE_TARGET,
        "notice_target": ("app/share/scourge/packages/airplay-owner-override/"
                          "UNSAFE-OWNER-OVERRIDE.txt"),
    },
}


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def cargo_version() -> str:
    text = (ROOT / "app/Cargo.toml").read_text(encoding="utf-8")
    match = re.search(r'^version\s*=\s*"([^"]+)"', text, re.MULTILINE)
    if not match:
        raise SystemExit("ERROR: cannot read version from app/Cargo.toml")
    return match.group(1)


def resolve_binary(env_name: str, default: Path, label: str,
                   required: bool = True) -> Path:
    value = os.environ.get(env_name)
    path = Path(value).expanduser() if value else default
    if required and not path.is_file():
        raise SystemExit(f"ERROR: {label} binary not found: {path}")
    return path.resolve()


def ensure_built(binaries: dict[str, Path], no_build: bool) -> None:
    if no_build:
        for label, path in binaries.items():
            if not path.is_file():
                raise SystemExit(f"ERROR: {label} binary not found: {path}")
        return

    if not binaries["receiver"].is_file():
        print("== building UxPlay 1.73.7 receiver", flush=True)
        subprocess.run(
            ["sh", str(ROOT / "scripts/build_uxplay.sh")],
            cwd=REPO,
            check=True,
        )
    if (not binaries["owner_receiver"].is_file()
            or not binaries["supervisor"].is_file()):
        print("== building Rust receiver and supervisor", flush=True)
        subprocess.run(
            ["sh", str(ROOT / "scripts/build_rust.sh")],
            cwd=REPO,
            check=True,
        )
    if not binaries["helper"].is_file():
        print("== building vendor helper", flush=True)
        subprocess.run(
            ["sh", str(ROOT / "scripts/build_helper.sh")],
            cwd=REPO,
            check=True,
        )
    for label, path in binaries.items():
        if not path.is_file():
            raise SystemExit(f"ERROR: {label} binary not found after build: {path}")


def copy_file(source: Path, destination: Path, mode: int) -> None:
    if not source.is_file():
        raise SystemExit(f"ERROR: missing package source: {source}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(source, destination)
    destination.chmod(mode)


def copy_optional_binary(source: Path, destination: Path) -> bool:
    if not source.is_file():
        print(f"== note: optional binary not built, omitting: {source}", file=sys.stderr)
        return False
    copy_file(source, destination, 0o755)
    return True


def payload_files(payload_root: Path) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
    payload_entries: list[dict[str, object]] = []
    file_entries: list[dict[str, object]] = []
    for path in sorted(payload_root.rglob("*")):
        if path.is_symlink():
            raise SystemExit(f"ERROR: refusing symlink in payload: {path}")
        if not path.is_file():
            continue
        rel = path.relative_to(payload_root).as_posix()
        target = "/" + rel
        if not (target in ALLOWED_TARGETS
                or any(target.startswith(prefix) for prefix in ALLOWED_TARGET_PREFIXES)):
            raise SystemExit(f"ERROR: payload target outside the package paths: {target}")
        digest = sha256_file(path)
        size = path.stat().st_size
        payload_entries.append({
            "path": rel,
            "sha256": digest,
            "size": size,
        })
        file_entries.append({
            "payload": rel,
            "destination": target,
            "sha256": digest,
            "size": size,
            "mode": int(stat.S_IMODE(path.stat().st_mode)),
            "uid": 0,
            "gid": 0,
            "prior": {"kind": "absent"},
        })
    return payload_entries, file_entries

def verify_no_legacy_references(payload_root: Path) -> None:
    for path in sorted(payload_root.rglob("*")):
        if not path.is_file():
            continue
        rel = path.relative_to(payload_root).as_posix()
        if rel.endswith((".png", ".jpg", ".jpeg", ".gif", ".ico")):
            continue
        try:
            text = path.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        for token in FORBIDDEN_BUNDLE_TEXT:
            if token in text:
                raise SystemExit(
                    f"ERROR: legacy/installer reference {token!r} in payload file {rel}"
                )


def manifest_bytes(manifest: dict) -> bytes:
    return (json.dumps(manifest, indent=2, sort_keys=True,
                       ensure_ascii=False) + "\n").encode("utf-8")


def sign_manifest(stage: Path, key: Path, key_id: str) -> None:
    manifest = stage / "manifest.json"
    signature = stage / "manifest.sig"
    openssl = shutil.which("openssl")
    if not openssl:
        raise SystemExit("ERROR: openssl not found; cannot sign the manifest")
    if not key_id or not re.fullmatch(r"[A-Za-z0-9._-]{1,64}", key_id):
        raise SystemExit("ERROR: key id must be 1-64 safe characters")
    with tempfile.TemporaryDirectory(prefix="scpkg-sign-") as tmp:
        raw_signature = Path(tmp) / "manifest.raw.sig"
        public = Path(tmp) / "public.pem"
        try:
            subprocess.run(
                [openssl, "pkeyutl", "-sign", "-rawin", "-inkey", str(key),
                 "-in", str(manifest), "-out", str(raw_signature)],
                check=True,
            )
            subprocess.run(
                [openssl, "pkey", "-in", str(key), "-pubout", "-out", str(public)],
                check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            subprocess.run(
                [openssl, "pkeyutl", "-verify", "-rawin", "-pubin",
                 "-inkey", str(public), "-in", str(manifest),
                 "-sigfile", str(raw_signature)],
                check=True, stdout=subprocess.DEVNULL,
            )
        except subprocess.CalledProcessError as error:
            raise SystemExit(
                "ERROR: Ed25519 manifest signing/verification failed; "
                "use an Ed25519 private key in PKCS#8 PEM form"
            ) from error
        envelope = {
            "alg": "ed25519",
            "key_id": key_id,
            "signature": raw_signature.read_bytes().hex(),
        }
    signature.write_text(json.dumps(envelope, indent=2) + "\n", encoding="utf-8")
    signature.chmod(0o644)


def add_directory(tar: tarfile.TarFile, arcname: str) -> None:
    info = tarfile.TarInfo(arcname)
    info.type = tarfile.DIRTYPE
    info.mode = 0o755
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    info.mtime = 0
    tar.addfile(info)


def write_archive(stage: Path, bundle: Path) -> None:
    entries = sorted(p.relative_to(stage).as_posix()
                     for p in stage.rglob("*") if p.is_file())
    directories = {"payload"}
    for entry in entries:
        parent = Path(entry).parent
        while parent.as_posix() not in (".", ""):
            directories.add(parent.as_posix())
            parent = parent.parent

    with bundle.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw,
                           mtime=0, compresslevel=9) as gz:
            with tarfile.open(fileobj=gz, mode="w",
                              format=tarfile.GNU_FORMAT) as tar:
                for directory in sorted(directories):
                    add_directory(tar, directory)
                for entry in entries:
                    path = stage / entry
                    info = tar.gettarinfo(str(path), arcname=entry)
                    info.uid = info.gid = 0
                    info.uname = info.gname = ""
                    info.mtime = 0
                    info.mode = stat.S_IMODE(path.stat().st_mode)
                    with path.open("rb") as handle:
                        tar.addfile(info, handle)


def build_variant(variant: str, version: str, binaries: dict[str, Path],
                  key: Path | None, key_id: str, allow_unsigned: bool,
                  out_dir: Path, include_audio: bool) -> Path:
    spec = VARIANTS[variant]
    manifest_template = json.loads(spec["manifest"].read_text(encoding="utf-8"))
    if manifest_template.get("id") != variant:
        raise SystemExit(
            f"ERROR: {spec['manifest']} id does not match variant {variant}"
        )

    with tempfile.TemporaryDirectory(prefix=f".scpkg-{variant}-", dir=out_dir) as tmp:
        stage = Path(tmp)
        payload = stage / "payload"

        receiver = (binaries["receiver"] if variant == "airplay"
                    else binaries["owner_receiver"])
        copy_file(receiver, payload / spec["bin_dir"] / "airplay-receiver", 0o755)
        copy_file(binaries["helper"], payload / spec["bin_dir"] / "airplay-helper", 0o755)
        if include_audio:
            copy_optional_binary(binaries["audio"],
                                 payload / spec["bin_dir"] / "airplay-audio")
        if variant == "airplay":
            copy_file(binaries["supervisor"],
                      payload / spec["bin_dir"] / "airplay-supervisor", 0o755)
            copy_file(ROOT / "artifacts/systemd/airplay-firewall.sh",
                      payload / spec["bin_dir"] / "airplay-firewall.sh", 0o755)

        copy_file(ROOT / "artifacts/qml/AppHomeScreen/qml_eco3.0/component/"
                         "scourge-packages/airplay/Tile.qml",
                  payload / spec["qml_component"] / "Tile.qml", 0o644)
        for icon in ("airplay_icon_n.png", "airplay_icon_d.png"):
            copy_file(ROOT / "artifacts/qml/AppHomeScreen/qml_eco3.0/component/"
                             "scourge-packages/airplay/assets" / Path(icon),
                      payload / spec["qml_component"] / "assets" / icon, 0o644)
        copy_file(ROOT / "artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/"
                         "scourge-packages/airplay/Page.qml",
                  payload / spec["qml_page"] / "Page.qml", 0o644)
        if variant == "airplay-owner-override":
            page = payload / spec["qml_page"] / "Page.qml"
            text = page.read_text(encoding="utf-8")
            marker = 'property string packageId: "airplay"'
            if marker not in text:
                raise SystemExit("ERROR: Page.qml has no packageId marker")
            page.write_text(
                text.replace(marker,
                             'property string packageId: "airplay-owner-override"',
                             1),
                encoding="utf-8",
            )
            page.chmod(0o644)
        copy_file(spec["unit_source"],
                  payload / spec["unit_target"].lstrip("/"), 0o644)
        copy_file(spec["config"],
                  payload / spec["config_target"], 0o644)
        copy_file(ROOT / "docs/THIRD_PARTY_NOTICES.md",
                  payload / spec["licenses_dir"] / "THIRD_PARTY_NOTICES.md", 0o644)
        upstream_license = (REPO / "third_party/rust/vendor/airplay/rust-airplay/LICENSE")
        uxplay_license = ROOT / "build/uxplay-LICENSE.txt"
        if variant == "airplay":
            # UxPlay 1.73.7 is GPL-3.0; build_uxplay.sh copies its LICENSE
            # beside the binary. Fixture/no-build test runs fall back to the
            # identical GPL-3.0 text in the vendored rust-airplay license.
            # Notices carry the UxPlay source URL/commit and the
            # OpenSSL/libplist source-availability notices.
            license_source = (uxplay_license if uxplay_license.is_file()
                              else upstream_license)
            if license_source.is_file():
                copy_file(license_source,
                          payload / spec["licenses_dir"] / "uxplay-LICENSE.txt", 0o644)
        elif upstream_license.is_file():
            copy_file(upstream_license,
                      payload / spec["licenses_dir"] / "rust-airplay-LICENSE.txt", 0o644)
        if spec["notice_target"] is not None:
            copy_file(ROOT / "package/UNSAFE-OWNER-OVERRIDE.txt",
                      payload / spec["notice_target"], 0o644)

        verify_no_legacy_references(payload)
        payload_entries, file_entries = payload_files(payload)

        manifest = manifest_template
        manifest["version"] = version
        manifest["payload"] = payload_entries
        manifest["files"] = file_entries
        if key is None and not allow_unsigned:
            raise SystemExit(
                "ERROR: no signing key. Use --key/SCOURGE_SIGNING_KEY or "
                "--allow-unsigned for a local smoke bundle."
            )

        (stage / "manifest.json").write_bytes(manifest_bytes(manifest))
        (stage / "manifest.json").chmod(0o644)
        if key is not None:
            sign_manifest(stage, key, key_id)

        bundle = out_dir / f"{variant}-{version}.scpkg"
        write_archive(stage, bundle)
        digest = sha256_file(bundle)
        sidecar = bundle.with_name(bundle.name + ".sha256")
        sidecar.write_text(f"{digest}  {bundle.name}\n", encoding="utf-8")
        signature_state = "signed" if key is not None else "UNSIGNED local smoke"
        print(f"wrote {bundle} ({signature_state}, sha256 {digest})")
        return bundle


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Build the draft schema-2 AirPlay .scpkg bundles.")
    parser.add_argument("--out", default=str(ROOT / "out/scpkg"),
                        help="output directory (default: packages/airplay/out/scpkg)")
    parser.add_argument("--variant", choices=["all", *VARIANTS],
                        default="all", help="variant to build (default: all)")
    parser.add_argument("--version", default=None,
                        help="override the version from app/Cargo.toml")
    parser.add_argument("--key", default=os.environ.get("SCOURGE_SIGNING_KEY"),
                        help="owner-supplied Ed25519 private key (PKCS#8 PEM)")
    parser.add_argument("--key-id", default=os.environ.get("SCOURGE_SIGNING_KEY_ID",
                                                             "airplay-local"),
                        help="trust-store key id for manifest.sig")
    parser.add_argument("--allow-unsigned", action="store_true",
                        help="local smoke only: produce bundles without manifest.sig")
    parser.add_argument("--no-build", action="store_true",
                        help="reuse existing build/ binaries instead of building")
    parser.add_argument("--without-audio", action="store_true",
                        help="do not include build/airplay-audio even if present")
    return parser.parse_args(argv)


def main(argv: list[str]) -> int:
    args = parse_args(argv)
    if args.allow_unsigned and args.key:
        raise SystemExit("ERROR: --allow-unsigned and --key are mutually exclusive")
    if not args.allow_unsigned and not args.key:
        raise SystemExit(
            "ERROR: a signing key is required. Set SCOURGE_SIGNING_KEY or --key, "
            "or use --allow-unsigned for a local smoke bundle."
        )

    key = Path(args.key).expanduser().resolve() if args.key else None
    if key is not None:
        if not key.is_file():
            raise SystemExit(f"ERROR: signing key not found: {key}")
        try:
            key.relative_to(REPO.resolve())
            print("warning: signing key is inside the repository; keep it "
                  "gitignored and never commit it", file=sys.stderr)
        except ValueError:
            pass

    version = args.version or cargo_version()
    out_dir = Path(args.out).expanduser().resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    binaries = {
        # Missing binaries are built by ensure_built() below; only --no-build
        # requires them to exist up front. The main bundle uses UxPlay
        # (build/uxplay) and the supervisor; the owner-override bundle keeps
        # the old Rust receiver built by build_rust.sh.
        "receiver": resolve_binary(
            "AIRPLAY_RECEIVER_BIN", ROOT / "build/uxplay",
            "uxplay-receiver", required=False),
        "owner_receiver": resolve_binary(
            "AIRPLAY_OWNER_RECEIVER_BIN", ROOT / "build/airplay-receiver",
            "airplay-owner-receiver", required=False),
        "supervisor": resolve_binary(
            "AIRPLAY_SUPERVISOR_BIN", ROOT / "build/airplay-supervisor",
            "airplay-supervisor", required=False),
        "helper": resolve_binary(
            "AIRPLAY_HELPER_BIN", ROOT / "build/airplay-helper",
            "airplay-helper", required=False),
        "audio": resolve_binary(
            "AIRPLAY_AUDIO_BIN", ROOT / "build/airplay-audio",
            "airplay-audio", required=False),
    }
    ensure_built({
        "receiver": binaries["receiver"],
        "owner_receiver": binaries["owner_receiver"],
        "supervisor": binaries["supervisor"],
        "helper": binaries["helper"],
    }, args.no_build)

    include_audio = not args.without_audio and binaries["audio"].is_file()
    variants = list(VARIANTS) if args.variant == "all" else [args.variant]
    for variant in variants:
        build_variant(variant, version, binaries, key, args.key_id,
                      args.allow_unsigned, out_dir, include_audio)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
