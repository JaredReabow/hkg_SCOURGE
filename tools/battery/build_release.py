#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Build one unsigned Battery release directory.

The release lane is repo-trust plus hash pinning, not signing (docs/25 §2):
the bundle is built from the owner's own checkout, the manager accepts it with
`--allow-unsigned`, and every byte a reviewer sees is re-hashable from the
manifest. No key, no keyring, no trust store, and no `manifest.sig` is
required — a signed bundle stays optional compatibility.

One run produces, in `--out`:

```text
bundle/                          the directory bundle the archive wraps
battery-<version>.scpkg          deterministic tar.zst (tools/battery/pack_bundle.py)
battery-<version>.scpkg.sha256   `sha256  <name>` sidecar
legacy_catalog.json              the schema-2 catalog bytes, copied verbatim
legacy_catalog.json.sha256       its sidecar
release.json                     trust, manifest, archive, catalog and payload digests
```

`release.json` is written before verification and rewritten with the verified
result, so the artifact never claims more than the run proved. `--require-plan`
turns a deferred manager plan into a failure; by default the plan is deferred
only when the pinned vendor source is unavailable (SCOURGE never ships those
bytes), and the deferral is printed and recorded.

Offline only: the build reads the checkout, the daemon binary and the catalog.
It never contacts the network, the car, a real service manager or sudo. No
package-manager path is car-validated (docs/25).

Usage:
  python3 tools/battery/build_release.py --source packages/battery \\
      --out /tmp/opencode/release-a --version 1.0.1
  python3 tools/battery/build_release.py --source packages/battery \\
      --out /tmp/opencode/release-a --version 1.0.1 \\
      --vendor-source /path/to/own/usr/bin/dbus-send
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import pack_bundle  # noqa: E402
import verify_release  # noqa: E402  (the final document is re-checked below)

REPO = Path(__file__).resolve().parents[2]
VERIFIER = Path(__file__).resolve().parent / "verify_release.py"
DEFAULT_MANAGER = REPO / "packages/manager/out/bin/scourge-pkg"
CATALOG_NAME = "legacy_catalog.json"
RELEASE_NAME = "release.json"
BUNDLE_DIR = "bundle"
VERSION_RE = re.compile(r"^[0-9][0-9A-Za-z.+-]{0,63}$")


class BuildError(RuntimeError):
    """The release could not be built or did not verify."""


def sha256_file(path: Path) -> str:
    return pack_bundle.sha256_file(path)


def load_json(path: Path, label: str) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise BuildError(f"missing {label}: {path}") from exc
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise BuildError(f"invalid {label} {path}: {exc}") from exc


def run(command: list[str], label: str) -> subprocess.CompletedProcess[str]:
    try:
        result = subprocess.run(command, stdin=subprocess.DEVNULL,
                                capture_output=True, text=True, timeout=1800)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise BuildError(f"{label} did not run: {exc}") from exc
    if result.returncode != 0:
        raise BuildError(
            f"{label} failed (exit {result.returncode}):\n"
            f"{(result.stdout + result.stderr).strip()}"
        )
    return result


def package_lane(source: Path) -> Path:
    lane = source / "package"
    for name in ("build_bundle.py", "manifest.template.json", CATALOG_NAME):
        if not (lane / name).is_file():
            raise BuildError(f"{source} is not the Battery package: missing {lane / name}")
    return lane


def prepare_out(out: Path, force: bool) -> None:
    """Create or empty the release directory, refusing anything unsafe."""
    if out == Path(out.anchor) or len(out.parts) < 3:
        raise BuildError(f"refusing to use {out} as a release directory")
    if out == REPO or REPO.is_relative_to(out):
        raise BuildError(f"refusing to use {out}: it contains the repository")
    if out.exists():
        if not out.is_dir():
            raise BuildError(f"--out is not a directory: {out}")
        if any(out.iterdir()):
            if not force:
                raise BuildError(f"output directory is not empty: {out} (use --force)")
            for child in out.iterdir():
                if child.is_dir() and not child.is_symlink():
                    shutil.rmtree(child)
                else:
                    child.unlink()
    out.mkdir(parents=True, exist_ok=True)


def build_bundle(source: Path, lane: Path, bundle: Path, version: str,
                 binary: Path | None, no_build: bool,
                 vendor_pins: Path | None) -> None:
    command = [
        sys.executable, str(lane / "build_bundle.py"),
        "--out", str(bundle), "--unsigned", "--force",
        "--battery-root", str(source), "--package-root", str(lane),
        "--version", version,
    ]
    if binary is not None:
        command += ["--binary", str(binary), "--no-build"]
    elif no_build:
        command.append("--no-build")
    if vendor_pins is not None:
        command += ["--vendor-pins", str(vendor_pins)]
    run(command, "bundle build")


def check_bundle(bundle: Path, version: str) -> tuple[dict[str, Any], str]:
    manifest_path = bundle / "manifest.json"
    manifest = load_json(manifest_path, "built manifest")
    if not isinstance(manifest, dict):
        raise BuildError("the built manifest is not an object")
    if manifest.get("schema") != 2:
        raise BuildError("the built manifest is not schema 2")
    if manifest.get("id") != "battery":
        raise BuildError("the built manifest is not the battery package")
    if manifest.get("version") != version:
        raise BuildError(
            f"the built manifest version {manifest.get('version')!r} is not {version!r}"
        )
    if (bundle / "manifest.sig").exists():
        raise BuildError(
            "the unsigned release lane must not carry manifest.sig "
            "(a signed bundle stays a separate, optional compatibility path)"
        )
    payload = manifest.get("payload")
    if not isinstance(payload, list) or not payload:
        raise BuildError("the built manifest declares no payload")
    return manifest, sha256_file(manifest_path)


def copy_catalog(lane: Path, out: Path) -> dict[str, Any]:
    source = lane / CATALOG_NAME
    if not source.is_file():
        raise BuildError(f"catalog missing: {source}")
    catalog = load_json(source, "legacy catalog")
    if not isinstance(catalog, dict) or catalog.get("schema") != 2:
        raise BuildError(f"{source} is not a schema-2 catalog")
    destination = out / CATALOG_NAME
    shutil.copyfile(source, destination)
    if destination.read_bytes() != source.read_bytes():
        raise BuildError("catalog copy does not match the tracked catalog")
    digest = sha256_file(destination)
    pack_bundle.write_sidecar(destination, destination.name, digest)
    check = subprocess.run(
        ["sha256sum", "-c", destination.name + ".sha256"],
        cwd=out, capture_output=True, text=True,
    )
    if check.returncode != 0:
        raise BuildError(f"catalog sidecar check failed:\n{check.stdout}{check.stderr}")
    return {"name": destination.name, "schema": 2, "sha256": digest,
            "size": destination.stat().st_size}


def release_document(manifest: dict[str, Any], version: str,
                     archive: dict[str, Any], manifest_sha: str,
                     catalog: dict[str, Any], plan: str,
                     transport: str) -> dict[str, Any]:
    payload = [
        {"path": item["path"], "sha256": item["sha256"], "size": item["size"]}
        for item in sorted(manifest["payload"], key=lambda entry: entry["path"])
    ]
    return {
        "schema": 1,
        "package": manifest["id"],
        "version": version,
        "trust": "unsigned",
        "claim": "offline-only",
        "firmware": manifest.get("firmware"),
        "manifest_sha256": manifest_sha,
        "archive": {
            "name": archive["archive_name"],
            "sha256": archive["sha256"],
            "size": archive["size"],
        },
        "catalog": catalog,
        "catalog_sha256": catalog["sha256"],
        "payload": payload,
        "payload_members": len(payload),
        "verification": {
            "transport": transport,
            "plan": plan,
        },
    }


def write_release(out: Path, document: dict[str, Any]) -> Path:
    path = out / RELEASE_NAME
    path.write_text(json.dumps(document, indent=2, sort_keys=True) + "\n",
                    encoding="utf-8")
    return path


def verify_release_output(archive: Path, sidecar: Path, manager: Path,
                          gates: Path | None, vendor_source: Path | None,
                          target_root: Path | None,
                          require_plan: bool) -> dict[str, Any]:
    command = [
        sys.executable, str(VERIFIER), str(archive),
        "--sha256-file", str(sidecar), "--manager", str(manager), "--json",
    ]
    if gates is not None:
        command += ["--gates", str(gates)]
    if vendor_source is not None:
        command += ["--vendor-source", str(vendor_source)]
    if target_root is not None:
        command += ["--target-root", str(target_root)]
    if not require_plan and vendor_source is None and target_root is None:
        # The pinned vendor bytes are the owner's, never ours: without them the
        # plan cannot run. Record it as deferred instead of failing the
        # transport verification; --require-plan makes this a failure.
        command.append("--allow-plan-deferred")
    result = subprocess.run(command, stdin=subprocess.DEVNULL,
                            capture_output=True, text=True, timeout=1800)
    if result.returncode != 0:
        raise BuildError(
            f"release verification failed (exit {result.returncode}):\n"
            f"{(result.stderr or result.stdout).strip()}"
        )
    try:
        report = json.loads(result.stdout)
    except json.JSONDecodeError as exc:
        raise BuildError(f"the verifier did not print JSON: {exc}") from exc
    plan = report.get("manager_plan", {})
    if plan.get("status") == "deferred" and require_plan:
        raise BuildError(
            "--require-plan: the manager plan was deferred "
            f"({plan.get('reason')})"
        )
    return report


def build_release(source: Path, out: Path, version: str, binary: Path | None,
                  no_build: bool, vendor_pins: Path | None, manager: Path,
                  gates: Path | None, vendor_source: Path | None,
                  target_root: Path | None, require_plan: bool,
                  force: bool) -> dict[str, Any]:
    source = source.resolve()
    out = out.resolve()
    lane = package_lane(source)
    if not VERSION_RE.fullmatch(version):
        raise BuildError(f"invalid version: {version!r}")
    if not manager.is_file() or not os.access(manager, os.X_OK):
        raise BuildError(
            f"the manager binary is missing: {manager}\n"
            "  build it first: sh packages/manager/scripts/build.sh"
        )
    if out == source or out.is_relative_to(source):
        raise BuildError(
            f"refusing to use {out} as a release directory: it is inside the "
            f"package source {source}"
        )
    git_dir = (REPO / ".git").resolve()
    if out == git_dir or out.is_relative_to(git_dir):
        raise BuildError(f"refusing to use {out} as a release directory")
    prepare_out(out, force)

    bundle = out / BUNDLE_DIR
    if bundle.exists():
        shutil.rmtree(bundle)
    build_bundle(source, lane, bundle, version, binary, no_build, vendor_pins)
    manifest, manifest_sha = check_bundle(bundle, version)
    catalog = copy_catalog(lane, out)

    archive = out / f"{pack_bundle.ARCHIVE_PREFIX}{version}{pack_bundle.ARCHIVE_SUFFIX}"
    packed = pack_bundle.pack_directory(bundle, archive, version=version)
    packed["archive_name"] = archive.name
    sidecar = archive.with_name(archive.name + pack_bundle.SIDECAR_SUFFIX)
    if not sidecar.is_file():
        raise BuildError(f"the packer wrote no sidecar: {sidecar}")

    # Nothing is claimed before the verifier has run: both fields start
    # pending and are rewritten only with the result that actually happened.
    document = release_document(manifest, version, packed, manifest_sha,
                                catalog, plan="pending", transport="pending")
    release_file = write_release(out, document)

    report = verify_release_output(archive, sidecar, manager, gates,
                                   vendor_source, target_root, require_plan)
    plan_status = report["manager_plan"]["status"]
    document = release_document(manifest, version, packed, manifest_sha,
                                catalog, plan=plan_status, transport="verified")
    document["verification"]["entries"] = report["bundle"]["entries"]
    document["verification"]["files"] = report["bundle"]["files"]
    write_release(out, document)
    # The verifier read the *pending* document. The final document is the
    # artifact a reviewer reads, so re-check its trust, digests, version and
    # payload list against the same archive and catalog instead of trusting
    # the rewrite.
    try:
        verify_release.check_release(
            release_file, archive, packed["sha256"], manifest, manifest_sha,
            document["payload"], out / CATALOG_NAME, plan_status=plan_status,
        )
    except verify_release.VerifyError as exc:
        raise BuildError(
            f"the final release document did not re-check: {exc}"
        ) from exc

    return {
        "out": str(out),
        "release": str(release_file),
        "archive": str(archive),
        "sidecar": str(sidecar),
        "archive_sha256": packed["sha256"],
        "archive_size": packed["size"],
        "manifest_sha256": manifest_sha,
        "catalog_sha256": catalog["sha256"],
        "payload_members": document["payload_members"],
        "plan": plan_status,
        "trust": "unsigned",
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Build one unsigned Battery release directory."
    )
    parser.add_argument("--source", default="packages/battery",
                        help="Battery package directory (contains package/)")
    parser.add_argument("--out", required=True, help="release directory to create")
    parser.add_argument("--version", default=None,
                        help="release version (default: the manifest template's)")
    parser.add_argument("--binary", default=None,
                        help="prebuilt battery_daemon (implies --no-build)")
    parser.add_argument("--no-build", action="store_true",
                        help="use a daemon binary that is already built")
    parser.add_argument("--vendor-pins", default=None,
                        help="vendor pin file (default: the package's own)")
    parser.add_argument("--manager", default=str(DEFAULT_MANAGER),
                        help="scourge-pkg used for the plan assertion")
    parser.add_argument("--gates", default=None,
                        help="gate table for the manager plan")
    parser.add_argument("--vendor-source", default=None,
                        help="the owner's own pinned vendor file")
    parser.add_argument("--target-root", default=None,
                        help="an existing target root to read the vendor source from")
    parser.add_argument("--require-plan", action="store_true",
                        help="fail when the manager plan cannot be asserted")
    parser.add_argument("--force", action="store_true",
                        help="replace a non-empty --out directory")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    source = Path(args.source)
    version = args.version
    if version is None:
        template = source / "package/manifest.template.json"
        template_doc = load_json(template, "manifest template")
        version = template_doc.get("version") if isinstance(template_doc, dict) else None
        if not isinstance(version, str):
            print("build_release: ERROR: --version is required", file=sys.stderr)
            return 2
    gates = Path(args.gates) if args.gates else None
    if gates is None:
        default_gates = REPO / "config/update_gates.json"
        gates = default_gates if default_gates.is_file() else None
    try:
        report = build_release(
            source=source,
            out=Path(args.out),
            version=version,
            binary=Path(args.binary) if args.binary else None,
            no_build=args.no_build,
            vendor_pins=Path(args.vendor_pins) if args.vendor_pins else None,
            manager=Path(args.manager),
            gates=gates,
            vendor_source=Path(args.vendor_source) if args.vendor_source else None,
            target_root=Path(args.target_root) if args.target_root else None,
            require_plan=args.require_plan,
            force=args.force,
        )
    except (BuildError, pack_bundle.PackError) as exc:
        print(f"build_release: ERROR: {exc}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(report, indent=2, sort_keys=True))
    else:
        print(f"build_release: release directory {report['out']}")
        print(f"build_release: archive {Path(report['archive']).name} "
              f"sha256={report['archive_sha256']} size={report['archive_size']}")
        print(f"build_release: manifest sha256={report['manifest_sha256']} "
              f"payload={report['payload_members']}")
        print(f"build_release: catalog sha256={report['catalog_sha256']}")
        print(f"build_release: manager plan: {report['plan']}")
        if report["plan"] != "asserted":
            print("build_release: WARNING: the manager trust decision was NOT "
                  "asserted for this build (no matching vendor source); pass "
                  "--vendor-source <own /usr/bin/dbus-send> and --require-plan "
                  "to assert it", file=sys.stderr)
        print("build_release: PASS (offline build + transport verification; "
              "not VM- or car-validated)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
