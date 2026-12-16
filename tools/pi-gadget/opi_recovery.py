#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Manage the Orange Pi USB recovery mass-storage backing image.

The gadget's mass-storage LUN normally points at an empty 64 MiB exFAT disk
image with an MBR partition table.  ``arm`` builds a second image from a
payload directory (which must contain ``run_stuff.sh`` at its root), points
the LUN at it, and ``disarm`` returns the LUN to the empty image and can copy
the files written back by the head unit.
"""

from __future__ import annotations

import argparse
import errno
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SPDX = (
    "SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors\n"
    "SPDX-License-Identifier: AGPL-3.0-only"
)

IMAGE_SIZE = 64 * 1024 * 1024
SECTOR = 512
PART_START_SECTOR = 2048
PART_SECTORS = IMAGE_SIZE // SECTOR - PART_START_SECTOR
PART_TYPE = "07"
VOLUME_LABEL = "SCOURGE_REC"
EMPTY_IMAGE = "recovery-empty.img"
PAYLOAD_IMAGE = "payload.img"
FUNCTION = "mass_storage.usb0"


class RecoveryError(Exception):
    pass


def recovery_dir() -> Path:
    return Path(os.environ.get("OPI_RECOVERY_DIR", "/var/lib/opi-gadget"))


def gadget_dir() -> Path:
    return Path(os.environ.get(
        "OPI_GADGET_DIR", "/sys/kernel/config/usb_gadget/opi"
    ))


def empty_image_path() -> Path:
    return recovery_dir() / EMPTY_IMAGE


def payload_image_path() -> Path:
    return recovery_dir() / PAYLOAD_IMAGE


def find_tool(name: str) -> str:
    found = shutil.which(name)
    if found:
        return found
    for directory in ("/usr/sbin", "/sbin", "/usr/bin", "/bin"):
        candidate = Path(directory) / name
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return str(candidate)
    raise RecoveryError(f"required tool not found: {name}")


def run(cmd: list[str], *, input_text: str | None = None,
        check: bool = True) -> subprocess.CompletedProcess[str]:
    proc = subprocess.run(
        cmd,
        input=input_text,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if check and proc.returncode != 0:
        detail = (proc.stderr or proc.stdout or "").strip()
        raise RecoveryError(
            f"command failed ({proc.returncode}): {' '.join(cmd)}"
            + (f": {detail}" if detail else "")
        )
    return proc


def require_root() -> None:
    if os.geteuid() != 0:
        raise RecoveryError("this operation must run as root on the Orange Pi")


def write_attr(path: Path, value: str) -> None:
    try:
        path.write_text(value + "\n", encoding="utf-8")
    except OSError as exc:
        raise RecoveryError(f"cannot write {path}: {exc}") from exc


def read_attr(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def lun_dir() -> Path:
    return gadget_dir() / "functions" / FUNCTION / "lun.0"


def current_lun_file() -> str:
    return read_attr(lun_dir() / "file")


def validate_payload(payload_dir: Path) -> list[Path]:
    if not payload_dir.is_dir():
        raise RecoveryError(f"payload directory not found: {payload_dir}")
    root = payload_dir.resolve()
    if not (root / "run_stuff.sh").is_file() or (root / "run_stuff.sh").is_symlink():
        raise RecoveryError(
            "payload directory must contain a regular run_stuff.sh at its root"
        )
    files: list[Path] = []
    total = 0
    max_bytes = PART_SECTORS * SECTOR - 2 * 1024 * 1024
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        current = Path(dirpath)
        for name in list(dirnames):
            path = current / name
            if path.is_symlink():
                raise RecoveryError(f"payload must not contain symlinks: {path}")
        for name in filenames:
            path = current / name
            if path.is_symlink() or not path.is_file():
                raise RecoveryError(f"payload entry is not a regular file: {path}")
            total += path.stat().st_size
            files.append(path.relative_to(root))
    if total > max_bytes:
        raise RecoveryError(
            f"payload is too large for the 64 MiB recovery image "
            f"({total} > {max_bytes} bytes)"
        )
    if Path("run_stuff.sh") not in files:
        raise RecoveryError("payload directory must contain run_stuff.sh")
    return sorted(files)


def copy_payload(root: Path, files: list[Path], target: Path) -> None:
    for rel in files:
        src = root / rel
        dst = target / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)
        mode = src.stat().st_mode & 0o777
        os.chmod(dst, mode or 0o644)


def build_image(path: Path, payload: Path | None = None) -> None:
    require_root()
    path.parent.mkdir(parents=True, exist_ok=True)
    files: list[Path] = []
    if payload is not None:
        files = validate_payload(payload)
    tmp = path.with_name(path.name + ".tmp")
    if tmp.exists():
        tmp.unlink()
    with tmp.open("wb") as handle:
        handle.truncate(IMAGE_SIZE)
    os.chmod(tmp, 0o640)
    loop: str | None = None
    mounted = False
    mount_dir: Path | None = None
    ok = False
    try:
        sfdisk = find_tool("sfdisk")
        table = (
            "label: dos\n"
            "unit: sectors\n"
            "\n"
            f"start={PART_START_SECTOR}, size={PART_SECTORS}, type={PART_TYPE}\n"
        )
        run([sfdisk, "--quiet", str(tmp)], input_text=table)
        losetup = find_tool("losetup")
        proc = run([
            losetup, "--find", "--show",
            "--offset", str(PART_START_SECTOR * SECTOR),
            "--sizelimit", str(PART_SECTORS * SECTOR),
            str(tmp),
        ])
        loop = proc.stdout.strip()
        if not loop:
            raise RecoveryError("losetup did not return a loop device")
        mkfs = find_tool("mkfs.exfat")
        run([mkfs, "-L", VOLUME_LABEL, loop])
        if payload is not None:
            run([find_tool("modprobe"), "exfat"], check=False)
            mount_dir = Path(tempfile.mkdtemp(prefix="opi-recovery-mnt-"))
            run([
                find_tool("mount"), "-t", "exfat",
                "-o", "rw,uid=0,gid=0,umask=022",
                loop, str(mount_dir),
            ])
            mounted = True
            copy_payload(payload.resolve(), files, mount_dir)
            os.sync()
            run([find_tool("umount"), str(mount_dir)])
            mounted = False
        os.sync()
        ok = True
    finally:
        if mounted and mount_dir is not None:
            run([find_tool("umount"), str(mount_dir)], check=False)
        if mount_dir is not None:
            shutil.rmtree(mount_dir, ignore_errors=True)
        if loop is not None:
            run([find_tool("losetup"), "-d", loop], check=False)
        if not ok and tmp.exists():
            tmp.unlink()
    os.replace(tmp, path)
    os.chmod(path, 0o640)


def ensure_image(path: Path, *, force: bool = False) -> None:
    if not force and path.is_file() and path.stat().st_size == IMAGE_SIZE:
        return
    if force:
        require_root()
    if path.is_file() and path.stat().st_size != IMAGE_SIZE and not force:
        raise RecoveryError(
            f"existing image {path} has the wrong size; re-run with --force"
        )
    build_image(path, None)


def ensure_empty_if_missing() -> None:
    path = empty_image_path()
    if path.is_file() and path.stat().st_size == IMAGE_SIZE:
        return
    require_root()
    build_image(path, None)
    print(f"created empty recovery image: {path}")


def set_lun_file(image: Path, *, rebind: bool = False) -> None:
    if not image.is_file():
        raise RecoveryError(f"image not found: {image}")
    device_dir = gadget_dir()
    lun = lun_dir()
    if not lun.is_dir():
        raise RecoveryError(
            f"mass-storage LUN not present in {device_dir}; "
            "is the gadget running in a storage mode?"
        )
    udc_path = device_dir / "UDC"
    udc = read_attr(udc_path)
    if rebind:
        if udc:
            write_attr(udc_path, "")
            time.sleep(0.2)
        write_attr(lun / "file", str(image))
        if udc:
            write_attr(udc_path, udc)
            time.sleep(0.2)
        return
    try:
        write_attr(lun / "file", str(image))
    except RecoveryError as exc:
        # f_mass_storage returns EBUSY for lun.0/file while the host has the
        # current medium open.  Fall back to a controlled UDC cycle, which
        # re-enumerates the composite device and selects the new backing file.
        try:
            (lun / "file").write_text(str(image) + "\n", encoding="utf-8")
        except OSError as direct:
            if direct.errno == errno.EBUSY:
                print("opi-recovery: LUN busy; cycling UDC to switch image",
                      file=sys.stderr)
                set_lun_file(image, rebind=True)
                return
            raise RecoveryError(f"cannot write {lun / 'file'}: {direct}") from direct
        raise RecoveryError(
            f"{exc}; re-run with --rebind to cycle the UDC"
        ) from exc


def cycle_udc() -> None:
    device_dir = gadget_dir()
    udc_path = device_dir / "UDC"
    udc = read_attr(udc_path)
    if not udc:
        raise RecoveryError(f"gadget is not bound to a UDC: {device_dir}")
    write_attr(udc_path, "")
    time.sleep(0.2)
    write_attr(udc_path, udc)
    time.sleep(0.2)


def collect_image(image: Path, out_dir: Path) -> list[str]:
    require_root()
    if not image.is_file():
        raise RecoveryError(f"image not found: {image}")
    out_dir.mkdir(parents=True, exist_ok=True)
    loop: str | None = None
    mounted = False
    mount_dir = Path(tempfile.mkdtemp(prefix="opi-recovery-src-"))
    copied: list[str] = []
    try:
        proc = run([
            find_tool("losetup"), "--find", "--show",
            "--offset", str(PART_START_SECTOR * SECTOR),
            "--sizelimit", str(PART_SECTORS * SECTOR),
            str(image),
        ])
        loop = proc.stdout.strip()
        if not loop:
            raise RecoveryError("losetup did not return a loop device")
        run([find_tool("modprobe"), "exfat"], check=False)
        run([find_tool("mount"), "-t", "exfat", "-o", "ro", loop, str(mount_dir)])
        mounted = True
        for dirpath, dirnames, filenames in os.walk(mount_dir, followlinks=False):
            current = Path(dirpath)
            for name in filenames:
                src = current / name
                if not src.is_file() or src.is_symlink():
                    continue
                rel = src.relative_to(mount_dir)
                dst = out_dir / rel
                dst.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(src, dst)
                copied.append(str(rel))
        run([find_tool("umount"), str(mount_dir)])
        mounted = False
    finally:
        if mounted:
            run([find_tool("umount"), str(mount_dir)], check=False)
        if loop is not None:
            run([find_tool("losetup"), "-d", loop], check=False)
        shutil.rmtree(mount_dir, ignore_errors=True)
    return sorted(copied)


def status_lines() -> list[str]:
    device_dir = gadget_dir()
    lun = lun_dir()
    udc = read_attr(device_dir / "UDC")
    active = current_lun_file()
    empty = str(empty_image_path())
    payload = str(payload_image_path())
    state = "unknown"
    if active == empty:
        state = "empty"
    elif active == payload:
        state = "payload"
    elif not active:
        state = "no-medium"
    lines = [
        f"recovery_dir={recovery_dir()}",
        f"gadget={device_dir}",
        f"UDC={udc or 'unbound'}",
        f"lun_file={active or 'none'}",
        f"lun_state={state}",
        f"lun_ro={read_attr(lun / 'ro') or '?'}",
        f"lun_removable={read_attr(lun / 'removable') or '?'}",
        f"empty_image={empty} exists={Path(empty).is_file()}",
        f"payload_image={payload} exists={Path(payload).is_file()}",
    ]
    return lines


def cmd_status(_args: argparse.Namespace) -> int:
    for line in status_lines():
        print(line)
    return 0


def cmd_ensure_empty(_args: argparse.Namespace) -> int:
    ensure_empty_if_missing()
    return 0


def cmd_init(args: argparse.Namespace) -> int:
    if args.if_missing:
        ensure_empty_if_missing()
        return 0
    require_root()
    path = empty_image_path()
    if not args.force and not path.exists():
        build_image(path, None)
        print(f"created empty recovery image: {path}")
        return 0
    if not args.force:
        print(f"empty recovery image already exists: {path}")
        return 0
    if current_lun_file() == str(path) and read_attr(gadget_dir() / "UDC"):
        raise RecoveryError(
            "the gadget is using the empty image; stop opi-usb-gadget.service "
            "before rebuilding with --force"
        )
    build_image(path, None)
    print(f"rebuilt empty recovery image: {path}")
    return 0


def cmd_arm(args: argparse.Namespace) -> int:
    require_root()
    payload = Path(args.payload_dir)
    validate_payload(payload)
    ensure_empty_if_missing()
    target = payload_image_path()
    build_image(target, payload)
    set_lun_file(target, rebind=args.rebind)
    print(f"armed recovery image: {target}")
    print(f"payload: {payload}")
    if not args.rebind:
        print("if the head unit does not see the new volume, re-run with --rebind")
    return 0


def cmd_disarm(args: argparse.Namespace) -> int:
    require_root()
    ensure_empty_if_missing()
    old_file = current_lun_file()
    payload = payload_image_path()
    source = Path(old_file) if old_file and old_file != str(empty_image_path()) else payload
    set_lun_file(empty_image_path(), rebind=args.rebind)
    print(f"recovery volume returned to empty image: {empty_image_path()}")
    if args.collect:
        if source.is_file():
            copied = collect_image(source, Path(args.collect))
            print(f"collected {len(copied)} file(s) into {args.collect}:")
            for rel in copied:
                print(f"  {rel}")
        else:
            print(f"no payload image to collect: {source}")
    if args.forget and payload.exists():
        payload.unlink()
        print(f"removed payload image: {payload}")
    return 0


def cmd_rebind(_args: argparse.Namespace) -> int:
    require_root()
    cycle_udc()
    print("UDC rebound")
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="opi-recovery",
        description="Manage the Orange Pi USB recovery mass-storage volume.",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    p = sub.add_parser("status", help="show LUN and image status")
    p.set_defaults(func=cmd_status)

    p = sub.add_parser("ensure-empty", help="create empty.img if missing")
    p.set_defaults(func=cmd_ensure_empty)

    p = sub.add_parser("init", help="create the empty 64 MiB exFAT image")
    p.add_argument("--if-missing", action="store_true",
                   help="do nothing when the image already exists")
    p.add_argument("--force", action="store_true",
                   help="rebuild an existing empty image")
    p.set_defaults(func=cmd_init)

    p = sub.add_parser("arm", help="serve a payload image on the LUN")
    p.add_argument("payload_dir", help="directory containing run_stuff.sh")
    p.add_argument("--rebind", action="store_true",
                   help="cycle the UDC instead of only swapping lun.0/file")
    p.set_defaults(func=cmd_arm)

    p = sub.add_parser("disarm", help="return the LUN to the empty image")
    p.add_argument("--rebind", action="store_true",
                   help="cycle the UDC while swapping back")
    p.add_argument("--collect", metavar="DIR",
                   help="copy files from the payload image after disarming")
    p.add_argument("--forget", action="store_true",
                   help="delete payload.img after disarming")
    p.set_defaults(func=cmd_disarm)

    p = sub.add_parser("rebind", help="cycle the gadget UDC")
    p.set_defaults(func=cmd_rebind)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return args.func(args)
    except RecoveryError as exc:
        print(f"opi-recovery: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
