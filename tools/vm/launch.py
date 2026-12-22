#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

"""Local QEMU harness for the decrypted EU 260128 vendor rootfs.

Boots the vendor 4.1.27-abl bzImage with the vendor rootfs image. QEMU's
sdhci-pci controller is not in the kernel's PCI ID table, so the harness
stops at sdhci_driver_init and replaces exactly one table entry in guest RAM.
The base image and kernel are never modified (snapshot disk, no writes).

Usage:
  ./launch.py run --cmd "uname -r; id" --timeout 240
  ./launch.py run --interactive
  ./launch.py screenshot --run <run-id> --output /tmp/shot.png
"""
from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import math
import os
import random
import re
import select
import signal
import shutil
import socket
import stat
import struct
import subprocess
import sys
import threading
import time
import uuid
from contextlib import nullcontext
from pathlib import Path

from patch_kernel import COMPAT, TABLE_ENTRY, vaddr_to_offset
from harness.audit import audit_script, parse_audit
from harness.artifacts import extract_artifacts, wrap_command
from harness import daemon as daemon_mod
from harness.checkpoints import (CheckpointWatcher, normalize_checkpoints,
                                 required_failures as checkpoint_failures)
from harness.compat import verify_kernel_pin
from harness.config import SCENARIO_NAMES, load_profile, load_scenario, scenario_command
from harness.governor import LockTimeout, run_lock
from harness.doctor import (MIN_QEMU, REQUIRED_DEVICES, compat_state, qemu_devices,
                            qemu_displays, running_vm_pids, runs_stats, version_tuple)
from harness.images import cleanup_overlays, create_overlays, drive_path, validate_output
from harness.lifecycle import parse_lifecycle
from harness.manager import parse_manager_snapshots
from harness.protocol import command_frame, command_output, completion_pattern
from harness.qmp import QmpError
from harness.qmp import click as qmp_click
from harness.qmp import device_del as qmp_device_del
from harness.qmp import drag as qmp_drag
from harness.qmp import key as qmp_key
from harness.qmp import screendump as qmp_screendump
from harness.runs import (allocate_qmp_socket, collect_runs,
                          extract as extract_run, filter_runs, latest_live,
                          prune as prune_runs, run_qmp_socket)
from harness.share import MOUNTPOINT, mount_script as share_mount_script
from harness.share import qemu_option as share_qemu_option
from harness.screenshots import nonblack_bbox
from harness.state import StateBusy, create_state_overlays
from harness.visual import baseline as visual_baseline
from harness.visual import compare as visual_compare
from harness.visual import list_baselines
from harness.capture import check_capture
from harness.dm_queue import (OEM_COMMAND_TYPE, OEM_EVENT_TYPE, QueueError,
                              decode_message, encode_event, encode_command,
                              parse_strace)
from harness.dm_tree import check_dm_tree, diff_trees
from harness.dp import check_dp
from harness.fumo import run_exchange, run_script
from harness.mof import MofError, build_notification, decode_notification
from harness.update_state import check_update_state
from harness.update_media import check_update_media
from harness.update_media_image import build_update_image
from harness.result_schema import (check_all_bench, check_all_bench_dir,
                                   check_all_results, schema_state,
                                   validate_bench, validate_file,
                                   validate_result)
from harness.results import (evaluate, evaluate_boot_only,
                             evaluate_systemd_transition, phase_summary)
from harness.scenarios import (PROFILE_NAMES, profile_state,
                               scenario_state, validate_profile,
                               validate_scenario)
from harness.storage import VOLUMES, cleanup_storage, create_storage, mount_script, parse_sizes
from harness.tools import check_tools

VM = Path(__file__).resolve().parent
KERNEL = VM / "bzImage"
KERNEL_PATCHED = VM / "vmlinux.patched"
ROOTFS = VM / "rootfs.img"
TOOLS = VM / "tools.img"
COMPAT_DIR = VM / "compat"
COMPAT_INITRAMFS = COMPAT_DIR / "initramfs-linux.img"
COMPAT_KERNEL = COMPAT_DIR / "kernel"
HOST_KERNEL = Path(f"/usr/lib/modules/{os.uname().release}/vmlinuz")
COMPAT_CMDLINE = ("root=/dev/vda rw rootwait rootfstype=ext4 init=/init "
                  "console=ttyS0,115200 panic=-1 loglevel=6 lsm=smack")
# Fixed guest identity: repeat runs must not acquire a random SMBIOS UUID.
VM_UUID = "b3f5c8d2-4b2a-5f13-9a7e-6d0c1e8f4a21"
UPDATE = VM / "update-k.img"
HASH_CACHE = VM / ".cache" / "hashes.json"

DRIVER_INIT = 0xFFFFFFFF81B24BAC
TABLE_ENTRY = 0xFFFFFFFF8164D100
EXPECTED = bytes.fromhex(
    "22100000ffffffffffffffffffffffff0005080000ffff0040d16481ffffffff")
COMPAT = struct.pack("<6IQ", 0x1B36, 7, 0xFFFFFFFF, 0xFFFFFFFF,
                     0x080500, 0xFFFF00, 0)

CMDLINE = (
    "root=/dev/mmcblk0 rw rootwait rootdelay=2 rootfstype=ext4 "
    "init=/init console=ttyS0,115200 panic=-1 loglevel=7 noapic"
)

_LIBC = ctypes.CDLL("libc.so.6", use_errno=True)


def pdeathsig() -> None:
    """Make QEMU die if the Python launcher is killed by an outer timeout."""
    _LIBC.prctl(1, 9, 0, 0, 0)  # PR_SET_PDEATHSIG, SIGKILL


def validate_pin_cpu(cpu: int | None) -> int | None:
    if cpu is None:
        return None
    allowed = os.sched_getaffinity(0)
    if cpu not in allowed:
        raise ValueError(f'pin cpu {cpu} is not available; allowed: {sorted(allowed)}')
    return cpu


DAEMON_KERNELS = ('vendor', 'compat')
DAEMON_DISPLAYS = ('none', 'gtk', 'vnc', 'egl-headless')
DAEMON_DISPLAY_DEVICES = ('none', 'std', 'virtio-vga', 'virtio-vga-gl')
DAEMON_CACHES = ('writeback', 'writethrough', 'directsync', 'unsafe', 'none')


def restart_config_problem(config) -> str | None:
    """Return why a stored daemon config cannot be restarted, if anything."""
    if not isinstance(config, dict):
        return 'config must be an object'
    kernel = config.get('kernel_target', 'vendor')
    if kernel not in DAEMON_KERNELS:
        return f'unsupported kernel_target: {kernel!r}'
    display = config.get('display', 'none')
    if display not in DAEMON_DISPLAYS:
        return f'unsupported display: {display!r}'
    device = config.get('display_device', 'none')
    if device not in DAEMON_DISPLAY_DEVICES:
        return f'unsupported display_device: {device!r}'
    cache = config.get('cache', 'writeback')
    if cache not in DAEMON_CACHES:
        return f'unsupported cache: {cache!r}'
    if kernel != 'compat' and (config.get('share') or config.get('network')
                               or config.get('audio') or config.get('usb_host')):
        return 'share/network/audio/usb_host require the compat kernel'
    for key in ('ready_timeout', 'lock_timeout'):
        value = config.get(key)
        if value is not None:
            if (not isinstance(value, (int, float))
                    or isinstance(value, bool) or not math.isfinite(value)
                    or value <= 0):
                return f'{key} must be a finite positive number'
    for key in ('command_log_max', 'screenshot_keep', 'exec_output_max'):
        value = config.get(key)
        if value is not None and (not isinstance(value, int)
                                  or isinstance(value, bool) or value <= 0):
            return f'{key} must be a positive integer'
    return None


def daemon_restart_argv(config: dict, daemon_dir: Path,
                        reset: bool = False) -> list[str]:
    """Build `daemon start` arguments from a stored daemon config."""
    argv = [sys.executable, '-B', str(VM / 'launch.py'), 'daemon', 'start',
            '--daemon-dir', str(daemon_dir),
            '--kernel', config.get('kernel_target', 'vendor')]
    if reset:
        argv.append('--reset')
    mapping = (
        ('state', '--state'), ('tools', '--tools'), ('usb', '--usb'),
        ('payload', '--payload'), ('share', '--share'),
        ('rootfs', '--rootfs'),
        ('display', '--display'), ('vnc_display', '--vnc-display'),
        ('display_device', '--display-device'),
        ('smp', '--smp'), ('memory_mb', '--memory'),
        ('label', '--label'), ('cache', '--cache'),
        ('ready_timeout', '--ready-timeout'),
        ('lock_timeout', '--lock-timeout'),
        ('command_log_max', '--command-log-max'),
        ('screenshot_keep', '--screenshot-keep'),
        ('exec_output_max', '--exec-output-max'),
        ('pin_cpu', '--pin-cpu'),
    )
    for key, flag in mapping:
        value = config.get(key)
        if value is not None:
            argv.extend([flag, str(value)])
    if config.get('network'):
        argv.append('--network')
    if config.get('audio'):
        argv.append('--audio')
    if config.get('apic'):
        argv.append('--apic')
    for device in config.get('usb_host') or []:
        argv.extend(['--usb-host', str(device)])
    return argv


def daemon_screenshot(daemon_dir: Path, requested: Path | None = None) -> dict:
    """Capture through the daemon control socket and optionally copy it out."""
    daemon_dir = Path(daemon_dir)
    capture = daemon_dir / f'screenshot-{time.time_ns()}.png'
    response = daemon_mod.request(
        daemon_dir, {'action': 'screenshot', 'output': str(capture)},
        timeout=30)
    if not response.get('ok'):
        raise RuntimeError(response.get('error', 'daemon screenshot failed'))
    if requested is not None:
        try:
            shutil.copy2(capture, requested)
        except OSError as exc:
            capture.unlink(missing_ok=True)
            raise RuntimeError(
                f'cannot copy screenshot to {requested}: {exc}') from exc
        response['copied_to'] = str(requested)
        # The daemon dir is normalised by its retention policy; keep only
        # the requested copy when one was asked for.
        capture.unlink(missing_ok=True)
    return response


def screenshot_output(requested: Path | None, owner: Path, kind: str,
                      stamp: int, index: int, count: int) -> Path:
    """Choose a safe-ish output path for one live capture."""
    if requested is None:
        base = f'screenshot-{stamp}' if kind == 'daemon' else f'live-screenshot-{stamp}'
        name = f'{base}.png' if count == 1 else f'{base}-{index:03d}.png'
        return Path(owner) / name
    requested = Path(requested)
    if requested.is_symlink():
        raise ValueError(f'refusing symlink screenshot output: {requested}')
    if requested.is_dir():
        name = (f'screenshot-{stamp}.png' if count == 1
                else f'screenshot-{stamp}-{index:03d}.png')
        return requested / name
    if count == 1:
        return requested
    suffix = requested.suffix or '.png'
    stem = requested.stem if requested.suffix else requested.name
    return requested.with_name(f'{stem}-{index:03d}{suffix}')


def parse_click(value: str) -> tuple[int, int]:
    """Parse --click X,Y with clear errors."""
    parts = value.split(',')
    if len(parts) != 2:
        raise ValueError('--click requires X,Y')
    try:
        return int(parts[0].strip()), int(parts[1].strip())
    except ValueError as exc:
        raise ValueError('--click coordinates must be integers') from exc


def parse_drag(value: str) -> tuple[int, int, int, int]:
    """Parse --drag X1,Y1,X2,Y2 with clear errors."""
    parts = value.split(',')
    if len(parts) != 4:
        raise ValueError('--drag requires X1,Y1,X2,Y2')
    try:
        return tuple(int(part.strip()) for part in parts)
    except ValueError as exc:
        raise ValueError('--drag coordinates must be integers') from exc


def qemu_preexec(pin_cpu: int | None = None):
    """Child-side setup: parent-death signal plus optional host CPU pinning."""
    def _preexec() -> None:
        pdeathsig()
        if pin_cpu is not None:
            os.sched_setaffinity(0, {pin_cpu})
    return _preexec


class RSP:
    def __init__(self, sock: socket.socket, deadline: float | None = None):
        self.sock = sock
        self.buf = b""
        self.deadline = deadline

    def _budget(self) -> None:
        if self.deadline is not None:
            remaining = self.deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError('SDHCI patch deadline exceeded')
            self.sock.settimeout(remaining)

    def _send(self, payload: bytes) -> None:
        self._budget()
        csum = sum(payload) & 0xFF
        self.sock.sendall(b"$" + payload + b"#" + f"{csum:02x}".encode())
        # QEMU may send '+' immediately, or only with the reply. _recv skips it.

    def _recv(self) -> bytes:
        while b"$" not in self.buf:
            self._budget()
            chunk = self.sock.recv(4096)
            if not chunk:
                raise EOFError("QEMU gdb socket closed")
            self.buf += chunk
        self.buf = self.buf[self.buf.index(b"$") + 1:]
        while b"#" not in self.buf or len(self.buf) < self.buf.index(b"#") + 3:
            self._budget()
            chunk = self.sock.recv(4096)
            if not chunk:
                raise EOFError("QEMU gdb socket closed")
            self.buf += chunk
        i = self.buf.index(b"#")
        payload, csum = self.buf[:i], self.buf[i + 1:i + 3]
        self.buf = self.buf[i + 3:]
        if int(csum, 16) != sum(payload) & 0xFF:
            raise RuntimeError("RSP checksum mismatch")
        try:
            self.sock.sendall(b"+")
        except OSError:
            # A stub may close immediately after its final packet (D/detach).
            pass
        return payload

    def cmd(self, payload: str, stop: bool = False) -> bytes:
        self._send(payload.encode())
        data = self._recv()
        if stop and not (data.startswith(b"T") or data.startswith(b"S")):
            raise RuntimeError(f"expected stop packet, got {data!r}")
        return data


def _rsp_expect_ok(response: bytes, operation: str) -> None:
    if response != b"OK":
        raise RuntimeError(f"gdbstub {operation} failed: {response!r}")


def _rsp_connect(sock_path: Path, proc: subprocess.Popen,
                 deadline: float) -> tuple[socket.socket, int]:
    """Connect once the stub is actually servicing the socket.

    QEMU creates the socket before the stub is ready, so a single connect can
    race with startup. Retry transient connect errors until the deadline.
    """
    attempts = 0
    while True:
        attempts += 1
        sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        sock.settimeout(max(0.05, deadline - time.monotonic()))
        try:
            sock.connect(str(sock_path))
            return sock, attempts
        except OSError as exc:
            sock.close()
            if proc.poll() is not None:
                raise RuntimeError(
                    f"QEMU exited before gdb connect (rc={proc.returncode})") from exc
            if time.monotonic() > deadline:
                raise TimeoutError(
                    f"QEMU gdbstub connect failed after {attempts} attempts: {exc}") from exc
            time.sleep(0.1)


def patch_sdhci(run_dir: Path, proc: subprocess.Popen, timeout: float = 30) -> dict:
    sock_path = run_dir / "gdb.sock"
    deadline = time.monotonic() + min(timeout, 30)
    while not sock_path.exists():
        if proc.poll() is not None:
            raise RuntimeError(f"QEMU exited before gdb socket (rc={proc.returncode})")
        if time.monotonic() > deadline:
            raise TimeoutError("QEMU gdb socket did not appear")
        time.sleep(0.05)
    print(f"[vm] gdb socket present: {sock_path}", flush=True)
    sock, attempts = _rsp_connect(sock_path, proc, deadline)
    print(f"[vm] gdb connected after {attempts} attempt(s); querying status", flush=True)
    rsp = RSP(sock, deadline)
    try:
        status = rsp.cmd("?")
        if not (status.startswith(b"T") or status.startswith(b"S")):
            raise RuntimeError(f"unexpected gdbstub status packet: {status!r}")
        print("[vm] status ok; setting driver-init breakpoint", flush=True)
        _rsp_expect_ok(rsp.cmd(f"Z1,{DRIVER_INIT:x},1"), "breakpoint insert")
        print("[vm] breakpoint set; continuing", flush=True)
        stop = rsp.cmd("c", stop=True)
        signal = stop[:3]
        if signal not in (b"T05", b"S05"):
            raise RuntimeError(
                "expected a breakpoint trap (T05/S05), "
                f"got {stop.decode(errors='replace')!r}")
        print(f"[vm] stopped at driver init ({stop.decode(errors='replace')})", flush=True)
        actual = bytes.fromhex(rsp.cmd(f"m{TABLE_ENTRY:x},20").decode())
        if actual != EXPECTED:
            raise RuntimeError(
                "SDHCI table bytes differ; refusing guest-memory write\n"
                f"expected {EXPECTED.hex()}\nactual   {actual.hex()}")
        _rsp_expect_ok(rsp.cmd(f"M{TABLE_ENTRY:x},20:{COMPAT.hex()}"), "memory write")
        check = bytes.fromhex(rsp.cmd(f"m{TABLE_ENTRY:x},20").decode())
        if check != COMPAT:
            raise RuntimeError("guest-memory readback mismatch")
        _rsp_expect_ok(rsp.cmd(f"z1,{DRIVER_INIT:x},1"), "breakpoint remove")
        _rsp_expect_ok(rsp.cmd("D"), "detach")
        return {"driver_init": hex(DRIVER_INIT), "table_entry": hex(TABLE_ENTRY),
                "stop": stop.decode(errors="replace"), "stop_signal": signal.decode(),
                "connect_attempts": attempts,
                "original": EXPECTED.hex(), "replacement": COMPAT.hex()}
    finally:
        sock.close()


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as fh:
        for chunk in iter(lambda: fh.read(4 * 1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def cached_sha256(path: Path, refresh: bool = False, cache_only: bool = False) -> str | None:
    st = path.stat()
    key = f"{path.resolve()}:{st.st_dev}:{st.st_ino}:{st.st_size}:{st.st_mtime_ns}:{st.st_ctime_ns}"
    cache: dict[str, str] = {}
    try:
        cache = json.loads(HASH_CACHE.read_text())
    except Exception:
        pass
    if key in cache and not refresh:
        return cache[key]
    if cache_only:
        return None
    digest = sha256_file(path)
    HASH_CACHE.parent.mkdir(parents=True, exist_ok=True)
    cache[key] = digest
    temporary = HASH_CACHE.with_name(f"hashes-{uuid.uuid4().hex}.tmp")
    temporary.write_text(json.dumps(cache, indent=2) + "\n")
    temporary.replace(HASH_CACHE)
    return digest


def image_identity(path: Path, verify: bool = False) -> dict:
    st = path.stat()
    if not stat.S_ISREG(st.st_mode):
        raise ValueError(f'input must be a regular image file, not a device or pipe: {path}')
    return {'path': str(path.resolve()), 'size': st.st_size,
            'mtime_ns': st.st_mtime_ns, 'ctime_ns': st.st_ctime_ns,
            'sha256': cached_sha256(path, refresh=verify,
                                    cache_only=not verify and st.st_size > 256 * 1024 ** 2),
            'fresh_digest': verify, 'trusted_reference_verified': False}


def retained_overlays(run_dir: Path, overlays: dict) -> bool:
    """True only for overlays still present *inside* the run directory.

    Persistent `--state` overlays live in the state dir; they must not mark
    the run dir as retained (that would protect it from pruning forever).
    """
    run_dir = Path(run_dir).resolve()
    for item in overlays.values():
        path = Path(item['path'])
        if not path.exists():
            continue
        if run_dir in path.resolve().parents:
            return True
    return False


def source_identities() -> dict:
    paths = [VM / 'launch.py', VM / 'patch_kernel.py']
    for directory, patterns in (
        ('harness', ('*.py',)),
        ('profiles', ('*.json',)),
        ('scenarios', ('*.json',)),
        ('guest', ('*.c', '*.sh')),
        ('probes', ('*.py', '*.sh', '*.md')),
        ('toolsroot', ('*.sh',)),
        ('compat', ('*.py', '*.sh', '*.conf')),
    ):
        for pattern in patterns:
            paths.extend(sorted((VM / directory).glob(pattern)))
    return {str(path.relative_to(VM)): sha256_file(path)
            for path in paths
            if path.is_file() and path.name != 'manifest.json'}


def kernel_is_patched(path: Path) -> bool:
    try:
        blob = path.read_bytes()
        off = vaddr_to_offset(blob, TABLE_ENTRY)
        return blob[off:off + 32] == COMPAT
    except (Exception, SystemExit):
        return False


def qemu_version() -> str:
    try:
        out = subprocess.run(["qemu-system-x86_64", "--version"],
                             capture_output=True, text=True, check=True)
        return out.stdout.splitlines()[0]
    except Exception as exc:  # noqa: BLE001
        return f"unavailable: {exc}"


def build_payload_image(src: Path, out: Path) -> Path:
    """Build a small ext4 image from a directory for the third USB stick."""
    if not src.is_dir():
        raise SystemExit(f"payload is not a directory: {src}")
    total = sum(p.stat().st_size for p in src.rglob("*") if p.is_file())
    # ext4 journal + 4 KiB block granularity + directory overhead need real
    # headroom on top of the raw byte total.
    size_mb = max(8, (total + 12 * 1024 * 1024 + 1024 * 1024 - 1) // (1024 * 1024))
    validate_output(out, (ROOTFS, KERNEL, TOOLS, UPDATE))
    subprocess.run(["truncate", "-s", f"{size_mb}M", str(out)], check=True)
    subprocess.run([
        "fakeroot", "mkfs.ext4", "-F", "-b", "4096", "-I", "256",
        "-O", "none,has_journal,ext_attr,resize_inode,dir_index,filetype,"
              "extent,flex_bg,sparse_super,large_file,huge_file,dir_nlink,"
              "extra_isize",
        "-E", "lazy_itable_init=0,lazy_journal_init=0,root_owner=0:0",
        "-d", str(src), str(out),
    ], check=True, stdout=subprocess.DEVNULL)
    return out


def compat_kernel_path() -> Path:
    return COMPAT_KERNEL if COMPAT_KERNEL.is_file() else HOST_KERNEL


def usb_host_option(value: str) -> str:
    match = re.fullmatch(r'([0-9a-fA-F]{1,4}):([0-9a-fA-F]{1,4})', value)
    if not match:
        raise ValueError(f"invalid USB host id: {value}; use VENDOR:PRODUCT hex")
    vendor, product = match.groups()
    return (f"usb-host,vendorid=0x{int(vendor, 16):04x},"
            f"productid=0x{int(product, 16):04x},bus=ehci0.0")


def resolve_rootfs(path: Path | None) -> Path:
    """Return a usable base rootfs image, refusing a missing override."""
    if path is None:
        if not ROOTFS.is_file():
            raise ValueError('missing vm/rootfs.img; prepare inputs explicitly')
        return ROOTFS
    resolved = Path(path).resolve()
    if not resolved.is_file():
        raise ValueError(f'missing rootfs image: {resolved}')
    return resolved


def _vendor_cmdline(noapic: bool, init_override: str | None = None,
                    root_partition: str | None = None,
                    vendor_scenario: str | None = None,
                    vendor_tools_id: str | None = None) -> str:
    cmdline = CMDLINE if noapic else CMDLINE.replace(" noapic", "")
    if init_override:
        cmdline = cmdline.replace("init=/init", f"init={init_override}")
    if root_partition:
        if not re.fullmatch(r'/dev/mmcblk0p\d+', root_partition):
            raise ValueError(f'unsupported root partition: {root_partition!r}')
        cmdline = cmdline.replace("root=/dev/mmcblk0", f"root={root_partition}", 1)
    if vendor_scenario:
        # The in-guest oneshot (/init-clean-image-check.sh) reads these tokens
        # and runs exactly /media/tools/scenarios.sh <name>, but only from the
        # tools image whose manifest build id the host declared.
        if not re.fullmatch(r'[a-z0-9][a-z0-9-]{0,63}', vendor_scenario):
            raise ValueError(f'invalid vendor scenario name: {vendor_scenario!r}')
        if not vendor_tools_id or not re.fullmatch(r'[0-9a-f]{64}',
                                                   vendor_tools_id):
            raise ValueError(
                'a vendor_command scenario needs the tools image build id')
        cmdline += (f' scourge.scenario={vendor_scenario}'
                    f' scourge.tools_id={vendor_tools_id}')
    return cmdline


def qemu_argv(run_dir: Path, usb: Path | None = None,
              tools: Path | None = None,
              patched_kernel: bool = False,
              payload: Path | None = None,
              overlays: dict[str, dict] | None = None,
              artifacts_serial: Path | None = None,
              qmp_socket: Path | None = None,
              display_device: str = "none",
              display_size: tuple[int, int] = (1280, 720),
              smp: int = 1, memory_mb: int = 4096,
              noapic: bool = True,
              kernel_target: str = "vendor",
              init_override: str | None = None,
              vendor_scenario: str | None = None,
              vendor_tools_id: str | None = None,
              root_partition: str | None = None,
              kernel_image: Path | None = None,
              share: Path | None = None,
              display: str = "none",
              vnc_display: str = ":1",
              network: bool = False,
              audio: bool = False,
              usb_host: list[str] | None = None,
              cache: str = "writeback") -> list[str]:
    kvm = os.path.exists("/dev/kvm") and os.access("/dev/kvm", os.R_OK | os.W_OK)
    if kvm:
        accel, cpu = "kvm", "host"
    else:
        accel, cpu = "tcg,thread=single", "max,vendor=GenuineIntel"
    if kernel_target == "compat":
        kernel = compat_kernel_path()
        initrd = COMPAT_INITRAMFS
    elif kernel_target == "vendor":
        if kernel_image is not None:
            kernel = Path(kernel_image).resolve()
            if not kernel.is_file():
                raise ValueError(f'kernel image missing: {kernel}')
        else:
            kernel = KERNEL_PATCHED if patched_kernel else KERNEL
        initrd = None
    else:
        raise ValueError(f"unknown kernel target: {kernel_target}")

    def drive(name: str, source: Path) -> str:
        if overlays is None or name not in overlays:
            raise ValueError(f"missing explicit overlay: {name}")
        cache_mode = "writethrough" if overlays[name].get('persistent') else cache
        return (f"if=none,id={name},format=qcow2,"
                f"file={drive_path(Path(overlays[name]['path']))},cache={cache_mode}")

    argv = [
        "qemu-system-x86_64",
        "-no-user-config",
        "-nodefaults",
        "-name", "vm-lab",
        "-uuid", VM_UUID,
        "-machine", "q35,hpet=off",
        "-accel", accel,
        "-cpu", cpu,
        "-m", str(memory_mb), "-smp", str(smp),
        "-nic", "none",
        "-rtc", "base=utc",
    ]
    if display == "none":
        argv += ["-display", "none"]
    elif display == "gtk":
        argv += ["-display", "gtk"]
    elif display == "vnc":
        argv += ["-vnc", vnc_display]
    elif display == "egl-headless":
        argv += ["-display", "egl-headless"]
    else:
        raise ValueError(f"unknown display: {display}")
    if network:
        argv += [
            "-netdev", "user,id=net0,restrict=on,hostfwd=tcp:127.0.0.1:2222-:22",
            "-device", "virtio-net-pci,netdev=net0",
        ]
    if audio:
        argv += [
            "-audiodev", "none,id=audio0",
            "-device", "intel-hda",
            "-device", "hda-duplex,audiodev=audio0",
        ]
    if kernel_target == "compat":
        argv += [
            "-kernel", str(kernel), "-initrd", str(initrd),
            "-drive", drive('rootfs', ROOTFS),
            "-device", "virtio-blk-pci,drive=rootfs",
            "-device", "virtio-tablet-pci",
            "-device", "virtio-keyboard-pci",
            "-append", COMPAT_CMDLINE + (" noapic" if noapic else ""),
        ]
        if share is not None:
            argv += ["-virtfs", share_qemu_option(share)]
    else:
        argv += [
            "-kernel", str(kernel),
            "-drive", drive('rootfs', ROOTFS),
            "-device", "sdhci-pci,id=sdhci0",
            "-device", "sd-card,drive=rootfs",
            "-append", _vendor_cmdline(noapic, init_override, root_partition,
                                       vendor_scenario, vendor_tools_id),
        ]
    argv += ["-serial", "stdio", "-monitor", "none", "-no-reboot"]
    if display_device == "std":
        argv += ["-vga", "std"]
    elif display_device == "virtio-vga":
        argv += ["-vga", "none", "-device", f"virtio-vga,xres={display_size[0]},yres={display_size[1]}"]
    elif display_device == "virtio-vga-gl":
        argv += ["-vga", "none", "-device", f"virtio-vga-gl,xres={display_size[0]},yres={display_size[1]}"]
    elif display_device == "none":
        argv += ["-vga", "none"]
    else:
        raise ValueError(f"unknown display device: {display_device}")
    if qmp_socket is not None:
        argv += ["-qmp", f"unix:{qmp_socket},server=on,wait=off"]
    if artifacts_serial is not None:
        argv += [
            "-chardev", f"file,id=artifacts,path={artifacts_serial}",
            "-serial", "chardev:artifacts",
        ]
    if kernel_target == "vendor" and not patched_kernel:
        argv += ["-gdb", "unix:gdb.sock,server=on,wait=off", "-S"]
    storage_names = [f'storage_{name}' for name in VOLUMES if f'storage_{name}' in (overlays or {})]
    if (usb is not None or tools is not None or payload is not None
            or storage_names or usb_host):
        argv += ["-device", "ich9-usb-ehci1,id=ehci0"]
    if usb is not None:
        argv += [
            "-drive", drive('usb', usb),
            "-device", "usb-storage,id=usbdev,drive=usb,bus=ehci0.0",
        ]
    if tools is not None:
        argv += [
            "-drive", drive('tools', tools),
            "-device", "usb-storage,drive=tools,bus=ehci0.0",
        ]
    if payload is not None:
        argv += [
            "-drive", drive('payload', payload),
            "-device", "usb-storage,drive=payload,bus=ehci0.0",
        ]
    for value in usb_host or []:
        argv += ["-device", usb_host_option(value)]
    for name in storage_names:
        argv += ['-drive', drive(name, Path(overlays[name]['backing'])),
                 '-device', f'usb-storage,drive={name},bus=ehci0.0,serial=hns-{name}']
    return argv


class Serial:
    """Drain QEMU stdio continuously so a full pipe can never block QEMU."""

    def __init__(self, proc: subprocess.Popen, log_path: Path | None = None):
        self.proc = proc
        self.log = bytearray()
        self.cond = threading.Condition()
        self.eof = False
        self.fh = open(log_path, "ab") if log_path else None
        self.thread = threading.Thread(target=self._reader, daemon=True)
        self.thread.start()

    def _reader(self) -> None:
        try:
            while True:
                chunk = os.read(self.proc.stdout.fileno(), 65536)
                if not chunk:
                    break
                with self.cond:
                    self.log += chunk
                    if self.fh:
                        self.fh.write(chunk)
                        self.fh.flush()
                    self.cond.notify_all()
        finally:
            with self.cond:
                self.eof = True
                self.cond.notify_all()

    def close(self) -> None:
        self.thread.join(timeout=2)
        if self.thread.is_alive():
            raise RuntimeError('serial reader did not stop; retaining its log handle')
        if self.fh:
            self.fh.close()
            self.fh = None

    def read_until(self, needle: bytes, timeout: float,
                   fatal: bool = False) -> bytes:
        deadline = time.monotonic() + timeout
        with self.cond:
            while needle not in self.log:
                if fatal and b"Kernel panic" in self.log:
                    raise RuntimeError(
                        "guest kernel panic while waiting for "
                        f"{needle.decode(errors='replace')!r}; tail:\n"
                        + self.log[-2000:].decode(errors="replace"))
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError(
                        f"timed out waiting for {needle!r}; tail:\n"
                        + self.log[-2000:].decode(errors="replace"))
                if self.eof:
                    raise EOFError("QEMU serial closed")
                self.cond.wait(min(remaining, 1.0))
        return bytes(self.log)

    def read_match(self, pattern: bytes, timeout: float, offset: int = 0) -> bytes:
        deadline = time.monotonic() + timeout
        with self.cond:
            while not re.search(pattern, self.log[offset:]):
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError(f"command completion timed out; tail:\n{self.log[-2000:].decode(errors='replace')}")
                if self.eof:
                    raise EOFError('QEMU serial closed before command completion')
                self.cond.wait(min(remaining, 1))
            return bytes(self.log[offset:])

    def send(self, text: str) -> None:
        self.proc.stdin.write(text.encode())
        self.proc.stdin.flush()


def wait_shell(ser: "Serial", timeout: float) -> None:
    """Probe until the guest shell actually executes something."""
    deadline = time.monotonic() + min(timeout, 60)
    while time.monotonic() < deadline:
        a, b = random.randint(100000, 900000), random.randint(100000, 900000)
        token = f"VM_PROBE_{a + b}"
        ser.send(f"echo VM_PROBE_$(({a}+{b}))\n")
        try:
            ser.read_until(token.encode(), min(5, max(0, deadline - time.monotonic())))
            return
        except TimeoutError:
            continue
    raise TimeoutError("guest shell did not respond to probe")


def execute_guest(ser: Serial, command: str, timeout: float) -> tuple[str, str, int, float]:
    with ser.cond:
        offset = len(ser.log)
    token, framed = command_frame(command)
    started = time.monotonic()
    ser.send(framed)
    text = ser.read_match(completion_pattern(token), timeout, offset).decode(errors='replace')
    output, guest_rc = command_output(text, token)
    return token, output, guest_rc, round(time.monotonic() - started, 3)


def run(*args, **kwargs) -> int:
    """Run one managed boot and return the final result rc.

    The core body can update the verdict in its finally block (QMP screenshot
    checks, recovery-thread errors, cleanup); capture the final rc after that
    block instead of returning an earlier value.
    """
    outcome = {'rc': 1}
    _run_impl(*args, outcome=outcome, **kwargs)
    return outcome['rc']


def vendor_completion(text: str) -> tuple[bool, int | None]:
    """Return (reported, rc) for the in-guest CLEAN_IMAGE_DONE line.

    The line is the wrapper's completion signal; a nonzero rc is a failed
    run even when every check marker printed PASS before it.
    """
    match = re.search(r'CLEAN_IMAGE_DONE rc=(\d+)\r?\n', text)
    if not match:
        return False, None
    return True, int(match.group(1))


def _run_impl(cmd: str | None, interactive: bool, timeout: float,
        usb: Path | None = None, tools: Path | None = None,
        kernel_mode: str = "auto", payload: Path | None = None,
        profile_name: str = 'research', scenario_name: str | None = None,
        keep_overlay: bool = False, verify_images: bool = False,
        graphics: str = 'patched-offscreen', storage_mode: str = 'flat',
        storage_sizes: dict[str, int] | None = None, collect_audit: bool = False,
        allow_stale_tools: bool = False, screenshot: bool = False,
        qmp_screenshot: bool = False, display_device: str = "none",
        display_size: tuple[int, int] = (1280, 720),
        smp: int = 1, memory_mb: int = 4096, apic: bool = False,
        failure_bundle: bool = True, kernel_target: str = "vendor",
        allow_kernel_mismatch: bool = False, share: Path | None = None,
        display: str = "none", vnc_display: str = ":1",
        label: str = "", state: Path | None = None, reset: bool = False,
        network: bool = False, audio: bool = False,
        usb_host: list[str] | None = None, cache: str = "writeback",
        pin_cpu: int | None = None, dry_run: bool = False,
        lock_info: dict | None = None, outcome: dict | None = None,
        rootfs: Path | None = None, root_partition: str | None = None,
        kernel_image: Path | None = None) -> int:
    profile = load_profile(profile_name)
    scenario = load_scenario(scenario_name) if scenario_name else None
    checkpoints = (normalize_checkpoints(scenario.get('screenshots'))
                   if scenario else [])
    if profile_name == 'conformance' and (scenario is None or interactive):
        raise ValueError('conformance requires a managed --scenario; arbitrary commands are research only')
    if interactive and screenshot:
        raise ValueError('--screenshot requires noninteractive execution')
    if dry_run and interactive:
        raise ValueError('--dry-run cannot be interactive')
    if dry_run and (screenshot or qmp_screenshot):
        raise ValueError('--dry-run cannot capture screenshots')
    if display_device not in ('none', 'std', 'virtio-vga', 'virtio-vga-gl'):
        raise ValueError(f'unknown display device: {display_device}')
    if (qmp_screenshot or checkpoints) and display_device == 'none':
        display_device = ('virtio-vga-gl' if display == 'egl-headless' else 'virtio-vga') \
            if kernel_target == 'compat' else 'std'
    if display not in ('none', 'gtk', 'vnc', 'egl-headless'):
        raise ValueError(f'unknown display backend: {display}')
    if display != 'none' and display_device == 'none':
        display_device = ('virtio-vga-gl' if display == 'egl-headless' else 'virtio-vga') \
            if kernel_target == 'compat' else 'std'
    if smp not in (1, 2, 4):
        raise ValueError('smp must be 1, 2 or 4 (vendor NR_CPUS=4)')
    if not 1024 <= memory_mb <= 8192:
        raise ValueError('memory_mb must be between 1024 and 8192')
    if cache not in ('writeback', 'writethrough', 'directsync', 'unsafe', 'none'):
        raise ValueError(f'unknown cache mode: {cache}')
    pin_cpu = validate_pin_cpu(pin_cpu)
    if kernel_target not in ('vendor', 'compat'):
        raise ValueError(f'unknown kernel target: {kernel_target}')
    if root_partition and kernel_target != 'vendor':
        raise ValueError('--root-partition requires --kernel vendor')
    if kernel_image is not None and kernel_target != 'vendor':
        raise ValueError('--kernel-image requires --kernel vendor')
    if kernel_image is not None:
        kernel_image = Path(kernel_image).resolve()
        if not kernel_image.is_file():
            raise ValueError(f'kernel image missing: {kernel_image}')
    if kernel_target == 'compat':
        if not COMPAT_INITRAMFS.is_file():
            raise ValueError('compat initramfs missing; run sh compat/build-initramfs.sh')
        if not compat_kernel_path().is_file():
            raise ValueError(f'compat kernel missing: {compat_kernel_path()}')
        compat_pin_status = verify_kernel_pin()
        if not compat_pin_status['ok'] and not allow_kernel_mismatch:
            detail = '; '.join(compat_pin_status.get('problems', [])) or compat_pin_status.get('detail', '')
            raise ValueError(f'compat kernel pin mismatch: {detail} '
                             '(re-pin with sh compat/pin-kernel.sh or pass --allow-kernel-mismatch)')
    else:
        compat_pin_status = None
    if share is not None:
        if kernel_target != 'compat':
            raise ValueError('--share requires --kernel compat (the vendor kernel has no 9p/virtio)')
        share = Path(share).resolve()
        if not share.is_dir():
            raise ValueError(f'share directory missing: {share}')
    if reset and state is None:
        raise ValueError('--reset requires --state')
    if state is not None:
        state = Path(state).resolve()
        if storage_mode != 'flat':
            raise ValueError('--state currently supports flat storage only')
    if network:
        if kernel_target != 'compat':
            raise ValueError('--network requires --kernel compat (Mode C first)')
        if profile_name == 'conformance':
            raise ValueError('--network is forbidden by the conformance profile')
    if audio and kernel_target != 'compat':
        raise ValueError('--audio requires --kernel compat')
    if usb_host:
        if kernel_target != 'compat':
            raise ValueError('--usb-host requires --kernel compat')
        for value in usb_host:
            usb_host_option(value)  # validate early
    if not math.isfinite(timeout) or timeout <= 0:
        raise ValueError('timeout must be finite and positive')
    if storage_mode not in ('flat', 'split') or storage_mode == 'flat' and storage_sizes:
        raise ValueError('volume sizes require --storage split; unknown storage mode is not allowed')
    if interactive and (storage_mode != 'flat' or collect_audit):
        raise ValueError('split storage and audits currently require noninteractive execution')
    run_dir = VM / 'runs' / f'{time.time_ns()}'
    run_dir.mkdir(parents=True)
    print(f'run: {run_dir}', flush=True)
    result = {'schema_version': 3, 'run_dir': str(run_dir), 'profile': profile,
              'label': label,
              'scenario': scenario, 'cmd': cmd, 'interactive': interactive,
              'timeout': timeout, 'verdict': 'FAIL', 'rc': 1, 'guest_rc': None,
              'error': None, 'boot_seconds': None, 'readiness_seconds': None,
              'scenario_seconds': None, 'phase': None, 'images': {}, 'overlays': {},
              'keep_overlay': keep_overlay, 'qemu': qemu_version(),
              'applied_substitutions': [], 'output_streams': 'stdout/stderr merged on serial'}
    if lock_info is not None:
        result['lock'] = lock_info
    result['pin_cpu'] = pin_cpu
    result['graphics_mode'] = graphics
    result['mode'] = kernel_target
    result['kernel_target'] = kernel_target
    result['root_partition'] = root_partition
    result['kernel_image'] = str(kernel_image) if kernel_image else None
    result['fidelity'] = (
        'compat kernel: graphics/UI substrate only; security and policy claims require Mode V'
        if kernel_target == 'compat' else
        'vendor 4.1.27-abl kernel: policy/security ground truth; headless by kernel config'
    )
    result['compat_pin'] = compat_pin_status
    result['share'] = ({'path': str(share), 'mountpoint': MOUNTPOINT}
                       if share is not None else None)
    result['state'] = ({'path': str(state), 'reset': reset} if state is not None else None)
    result['network'] = ({'enabled': True, 'mode': 'user-restrict',
                          'hostfwd': 'tcp:127.0.0.1:2222-:22'} if network else None)
    result['audio'] = ({'enabled': True, 'device': 'intel-hda/hda-duplex',
                        'host_backend': 'none'} if audio else None)
    result['usb_host'] = list(usb_host) if usb_host else None
    result['cache'] = cache
    result['tools_manifest'] = None
    result['display_device'] = display_device
    result['display'] = display
    result['vnc_display'] = vnc_display if display == 'vnc' else None
    result['smp'] = smp
    result['memory_mb'] = memory_mb
    result['apic'] = apic
    result['failure_bundle'] = None
    result['screenshot'] = {'requested': screenshot or qmp_screenshot or bool(checkpoints),
                            'ok': None, 'artifacts': [], 'qmp': None,
                            'qmp_error': None}
    usb_removal = scenario.get('usb_removal') if scenario else None
    result['usb_removal'] = ({'requested': True,
                              'device_id': usb_removal.get('device_id', 'usbdev'),
                              'marker': usb_removal.get('marker', 'USB_REMOVAL_READY_')}
                             if usb_removal else None)
    power_loss = scenario.get('power_loss') if scenario else None
    result['power_loss'] = ({'requested': True,
                             'marker': power_loss.get('marker', 'POWER_LOSS_READY')}
                            if power_loss else None)
    result['harness_sources'] = source_identities()
    storage = {'mode': 'flat', 'volumes': {}}
    result['storage'] = storage
    result['audit_requested'] = collect_audit or scenario_name == 'environment-audit'
    result['audit'] = {'status': 'not-collected', 'reason': 'disabled' if not result['audit_requested'] else 'run did not reach collection'}
    proc = None
    ser = None
    overlays = {}
    artifact_serial = None
    qmp_socket = None
    qmp_temp_dir = None
    watcher = None
    state_lock = None
    removal_thread = None
    power_loss_thread = None
    t0 = time.monotonic()
    old_handlers = {}

    def remaining() -> float:
        value = timeout - (time.monotonic() - t0)
        if value <= 0:
            raise TimeoutError('run deadline exceeded')
        return value

    def interrupted(signum, frame):
        raise InterruptedError(f'launcher received signal {signum}')

    try:
        for signum in (signal.SIGTERM, signal.SIGINT):
            old_handlers[signum] = signal.signal(signum, interrupted)
        if scenario:
            if scenario.get('requires_mode') and scenario['requires_mode'] != kernel_target:
                result.update(verdict='BLOCKED',
                              blockers=[f"requires kernel mode {scenario['requires_mode']}"],
                              rc=77)
                return 77
            if scenario.get('requires_share') and share is None:
                result.update(verdict='BLOCKED',
                              blockers=['requires --share DIR (host payload)'], rc=77)
                return 77
            blockers = scenario['blockers'].get(profile_name, [])
            if blockers:
                result.update(verdict='BLOCKED', blockers=blockers, rc=77)
                return 77
            if checkpoints and kernel_target != 'compat':
                raise ValueError(
                    'scenario screenshots require --kernel compat (QMP display)')
            for requirement in scenario['requires']:
                if {'usb': usb, 'tools': tools, 'payload': payload}.get(requirement) is None:
                    raise ValueError(f'scenario {scenario_name} requires --{requirement}')
            if scenario.get('requires_storage') and scenario['requires_storage'] != storage_mode:
                raise ValueError(f'{scenario_name} requires --storage {scenario["requires_storage"]}')
        tools_id = None
        if tools is not None:
            tools_status = check_tools(tools)
            tools_id = tools_status.get('build_id')
            result['tools_manifest'] = tools_status
            if not tools_status['ok']:
                message = (f"tools image {tools} is {tools_status['state']}: "
                           f"{tools_status['detail']}")
                if scenario_name is not None and not allow_stale_tools:
                    raise ValueError(message + ' (or pass --allow-stale-tools for research)')
                print(f"[vm] WARNING: {message}", flush=True)
        rootfs = resolve_rootfs(rootfs)
        if (kernel_target == 'vendor' and kernel_image is None
                and not KERNEL.is_file()):
            raise ValueError('missing vm/bzImage; prepare inputs explicitly')
        patched = (kernel_target == 'vendor' and kernel_mode == 'vmlinux'
                   and kernel_is_patched(KERNEL_PATCHED))
        if kernel_target == 'vendor' and kernel_mode == 'vmlinux' and not patched:
            raise ValueError('vmlinux mode requested but patched kernel is invalid')
        inputs = {'rootfs': rootfs}
        for name, path in (('usb', usb), ('tools', tools)):
            if path is not None:
                inputs[name] = path.resolve(strict=True)
        if payload is not None:
            payload = payload.resolve(strict=True)
            inputs['payload'] = (build_payload_image(payload, run_dir / 'payload.img')
                                 if payload.is_dir() else payload)
        if storage_mode == 'split':
            effective_sizes = storage_sizes
            if not effective_sizes and scenario and scenario.get('storage_size'):
                effective_sizes = scenario['storage_size']
            storage = create_storage(run_dir, effective_sizes)
            result['storage'] = storage
            for name, item in storage['volumes'].items():
                inputs[item['overlay_name']] = Path(item['backing'])
        boot_only = bool(scenario and scenario.get('init_override'))
        transition = dict(scenario.get('systemd_transition') or {}) if scenario else None
        if boot_only and transition:
            raise ValueError('scenario cannot be both boot-only and systemd-transition')
        if (boot_only or transition) and collect_audit:
            raise ValueError('--audit is not available for boot-only or '
                             'systemd-transition scenarios')
        if transition and (screenshot or qmp_screenshot or checkpoints):
            raise ValueError('screenshots are not available for systemd-transition scenarios')
        if checkpoints and boot_only:
            raise ValueError('scenario screenshots are not available for boot-only scenarios')
        if transition and interactive:
            raise ValueError('--interactive is not available for systemd-transition scenarios')
        if scenario and not boot_only:
            cmd = scenario_command(scenario, profile, graphics, storage, kernel_target)
            result['cmd'] = cmd
        if screenshot:
            if cmd is None:
                raise ValueError('--screenshot requires a command or scenario')
            cmd = wrap_command(cmd, True)
            result['cmd'] = cmd
        artifact_serial = run_dir / 'artifact-serial.bin' if screenshot else None
        if artifact_serial is not None:
            result['screenshot']['serial'] = str(artifact_serial)
        if qmp_screenshot or usb_removal is not None or checkpoints:
            qmp_socket, qmp_temp_dir = allocate_qmp_socket(run_dir)
        else:
            qmp_socket = None
        if qmp_socket is not None:
            result['screenshot']['qmp_socket'] = str(qmp_socket)
        kernel = compat_kernel_path() if kernel_target == 'compat' else (
            kernel_image or (KERNEL_PATCHED if patched else KERNEL))
        identities = {**inputs, 'kernel': kernel}
        if kernel_target == 'compat':
            identities['initramfs'] = COMPAT_INITRAMFS
        result['images'] = {name: image_identity(path, verify_images)
                            for name, path in identities.items()}
        # Populate incrementally so a failed qemu-img call still leaves enough
        # ownership information for cleanup and post-mortem inspection.
        if state is not None:
            try:
                overlays, state_lock = create_state_overlays(
                    state, inputs, reset=reset, mode=kernel_target)
            except StateBusy as exc:
                raise RuntimeError(str(exc)) from exc
            result['state'].update({
                'overlays': {name: item['path'] for name, item in overlays.items()},
                'persistent': True,
            })
        else:
            for name, path in inputs.items():
                overlays.update(create_overlays(run_dir, {name: path}))
        result['overlays'] = overlays
        vendor_scenario = (scenario.get('name')
                           if scenario and scenario.get('vendor_command')
                           else None)
        if vendor_scenario and not tools_id:
            raise ValueError(
                f'{vendor_scenario} requires a manifest-backed --tools image')
        argv = qemu_argv(run_dir, usb, tools, patched, inputs.get('payload'), overlays,
                         artifact_serial, qmp_socket, display_device, display_size,
                         smp, memory_mb, not apic, kernel_target,
                         scenario.get('init_override') if scenario else None,
                         vendor_scenario, tools_id,
                         root_partition, kernel_image, share, display, vnc_display,
                         network, audio, usb_host, cache)
        (run_dir / 'command.json').write_text(json.dumps(argv, indent=2) + '\n')
        if dry_run:
            result.update(verdict='DRY-RUN', rc=0, dry_run=True)
            print(f"[vm] dry-run: {run_dir / 'command.json'}", flush=True)
            print(json.dumps(argv, indent=2))
            return 0
        if kernel_target == 'compat':
            result['kernel_mode'] = 'compat'
        else:
            result['kernel_mode'] = 'vmlinux.patched' if patched else 'bzImage+gdb'
        boot_start = time.monotonic()
        proc = subprocess.Popen(argv, cwd=run_dir, env={**os.environ, 'TMPDIR': str(run_dir)},
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                stderr=subprocess.STDOUT,
                                preexec_fn=qemu_preexec(pin_cpu))
        result['qemu_pid'] = proc.pid
        ser = Serial(proc, run_dir / 'serial.log')
        if kernel_target == 'compat':
            result['patch'] = {'mode': 'compat-no-gdb',
                               'kernel': str(kernel),
                               'initramfs': str(COMPAT_INITRAMFS)}
        elif patched:
            result['patch'] = {'mode': 'offline_vmlinux', 'kernel': str(kernel)}
        else:
            result['patch'] = patch_sdhci(run_dir, proc, remaining())
        if boot_only:
            marker = str(scenario.get('boot_marker', 'Reached target Multi-User System'))
            vendor_command = bool(scenario.get('vendor_command'))
            text = ''
            try:
                ser.read_until(marker.encode(), remaining(), fatal=True)
                if vendor_command:
                    # The in-guest oneshot reports completion with a whole
                    # CLEAN_IMAGE_DONE rc=<n> line. The serial stream splits
                    # at arbitrary byte boundaries, so wait for the complete
                    # line rather than the bare token; the wait stays bounded
                    # by the run timeout and a hung unit fails closed.
                    ser.read_match(rb'CLEAN_IMAGE_DONE rc=\d+\r?\n',
                                   remaining())
                else:
                    # Brief settle so unit failures around the target are captured.
                    time.sleep(float(scenario.get('settle_seconds', 2)))
                text = bytes(ser.log).decode(errors='replace')
            except (TimeoutError, EOFError):
                text = bytes(ser.log).decode(errors='replace')
            boot = evaluate_boot_only(scenario, text)
            done, done_rc = (vendor_completion(text) if vendor_command
                             else (False, None))
            if vendor_command and (not done or done_rc != 0):
                # The markers cannot stand in for a wrapper that never
                # reported completion or reported a failure: fail closed,
                # never PASS on a nonzero guest code.
                boot['verdict'] = 'FAIL'
                boot['rc'] = 1
                boot['failures'] = list(boot.get('failures') or []) + [
                    ('CLEAN_IMAGE_DONE rc=<n> missing' if not done else
                     f'the guest reported CLEAN_IMAGE_DONE rc={done_rc}')]
            failed_units = re.findall(r'Failed to start ([^\r\n]+)', text)
            result.update(
                checks=boot['checks'],
                failures=boot['failures'],
                marker_evidence=boot['marker_evidence'],
                failed_unit_descriptions=sorted(set(failed_units))[:20],
                boot_only=True,
                boot_marker=boot['boot_marker'],
                verdict=boot['verdict'],
                rc=boot['rc'],
                guest_rc=None,
            )
            print(f"[vm] boot-only marker "
                  f"{'found' if boot['marker_present'] else 'missing'}: "
                  f"{boot['boot_marker']}", flush=True)
            if vendor_command:
                print(f"[vm] vendor command "
                      f"{'completed' if done and done_rc == 0 else 'failed'}: "
                      f"CLEAN_IMAGE_DONE rc={done_rc}" if done else
                      "[vm] vendor command did not complete: "
                      "no CLEAN_IMAGE_DONE line", flush=True)
            return result['rc']
        if interactive:
            written = 0
            while proc.poll() is None:
                with ser.cond:
                    chunk = bytes(ser.log[written:])
                    written = len(ser.log)
                if chunk:
                    sys.stdout.buffer.write(chunk)
                    sys.stdout.buffer.flush()
                ready, _, _ = select.select([sys.stdin], [], [], 0.2)
                if ready:
                    data = os.read(sys.stdin.fileno(), 4096)
                    if data:
                        proc.stdin.write(data)
                        proc.stdin.flush()
            result.update(rc=proc.returncode, verdict='PASS' if proc.returncode == 0 else 'FAIL')
            return result['rc']
        ser.read_until(b'IONIQ_VM_READY', remaining(), fatal=True)
        result['boot_seconds'] = round(time.monotonic() - boot_start, 3)
        wait_shell(ser, remaining())
        result['readiness_seconds'] = round(time.monotonic() - boot_start, 3)
        # Disable echo and canonical line-length limits before sending scripts.
        setup_token, setup = command_frame('stty -echo -icanon min 1 time 0')
        ser.send(setup)
        setup_text = ser.read_match(completion_pattern(setup_token), remaining()).decode(errors='replace')
        if command_output(setup_text, setup_token)[1]:
            raise RuntimeError('failed to configure serial command channel')
        if storage_mode == 'split':
            _, setup_output, setup_rc, setup_seconds = execute_guest(
                ser, mount_script(storage, kernel_target), remaining())
            (run_dir / 'storage-setup.log').write_text(setup_output + '\n')
            required = {'checks': [f'storage-{name}' for name in VOLUMES]}
            storage['setup'] = evaluate(setup_output, setup_rc, required, profile)
            storage['setup_seconds'] = setup_seconds
            if storage['setup']['verdict'] != 'PASS':
                raise RuntimeError(f'storage setup failed; see {run_dir / "storage-setup.log"}')
        if share is not None:
            _, share_output, share_rc, share_seconds = execute_guest(
                ser, share_mount_script(), remaining())
            (run_dir / 'share-setup.log').write_text(share_output + '\n')
            result['share'].update({'setup_rc': share_rc, 'seconds': share_seconds})
            if share_rc != 0:
                raise RuntimeError(f'host share mount failed; see {run_dir / "share-setup.log"}')
        if transition:
            if cmd is None:
                raise RuntimeError('systemd-transition scenario has no preparation command')
            # Mark the run before the handoff so a later exception never tries
            # shell-dependent cleanup against a shell-less systemd guest.
            result['systemd_transition'] = True
            try:
                settle_seconds = float(transition.get('settle_seconds', 2))
            except (TypeError, ValueError) as exc:
                raise ValueError('invalid systemd transition settle_seconds') from exc
            transition_start = time.monotonic()
            _, prep_output, prep_rc, prep_seconds = execute_guest(
                ser, cmd, remaining())
            (run_dir / 'systemd-prep.log').write_text(prep_output + '\n')
            text = ''
            if prep_rc == 0 and 'P28_PREP_OK' in prep_output:
                markers = transition.get('required_markers') or {}
                final_marker = transition.get('final_marker') or (
                    list(markers)[-1] if markers else None)
                with ser.cond:
                    offset = len(ser.log)
                raw_exec = str(transition.get('exec', '/lib/systemd/systemd'))
                # The echo is a synchronization point and proves the handoff
                # came from PID 1, not a command-framing child shell.
                ser.send(f'echo P28_SHELL pid=$$ ppid=$PPID; exec {raw_exec}\n')
                try:
                    if final_marker:
                        ser.read_until(final_marker.encode(), remaining(), fatal=True)
                    # Settle so post-target unit failures are recorded too.
                    time.sleep(settle_seconds)
                except (TimeoutError, EOFError):
                    pass
                text = bytes(ser.log[offset:]).decode(errors='replace')
            transition_seconds = round(time.monotonic() - transition_start, 3)
            evaluated = evaluate_systemd_transition(
                scenario, prep_rc, prep_output, text)
            result.update(
                checks=evaluated['checks'],
                failures=evaluated['failures'],
                markers=evaluated['markers'],
                ordering=evaluated['ordering'],
                exec_shell=evaluated['exec_shell'],
                started_units=evaluated['started_units'],
                reached_targets=evaluated['reached_targets'],
                failed_unit_descriptions=evaluated['failed_unit_descriptions'],
                exec_command=str(transition.get('exec', '/lib/systemd/systemd')),
                prep_seconds=prep_seconds,
                transition_seconds=transition_seconds,
                scenario_seconds=transition_seconds,
                guest_rc=None,
                verdict=evaluated['verdict'],
                rc=evaluated['rc'],
            )
            missing = sum(1 for present in evaluated['markers'].values() if not present)
            print(f"[vm] systemd transition {evaluated['verdict']}: "
                  f"{missing} marker(s) missing", flush=True)
            return result['rc']
        if usb_removal is not None:
            marker = str(usb_removal.get('marker', 'USB_REMOVAL_READY_')).encode()
            device_id = str(usb_removal.get('device_id', 'usbdev'))
            delay = float(usb_removal.get('delay', 0.5))

            def detach_usb():
                deadline = time.monotonic() + 60
                with ser.cond:
                    while marker not in ser.log:
                        if time.monotonic() > deadline:
                            result['usb_removal']['error'] = 'marker timeout'
                            return
                        ser.cond.wait(0.5)
                result['usb_removal']['marker_seen'] = True
                time.sleep(delay)
                try:
                    result['usb_removal']['qmp'] = qmp_device_del(qmp_socket, device_id)
                except Exception as exc:  # noqa: BLE001
                    result['usb_removal']['error'] = f'{type(exc).__name__}: {exc}'

            removal_thread = threading.Thread(target=detach_usb, daemon=True)
            removal_thread.start()
        if power_loss is not None:
            marker = str(power_loss.get('marker', 'POWER_LOSS_READY')).encode()
            delay = float(power_loss.get('delay', 0.2))

            def lose_power():
                deadline = time.monotonic() + 60
                with ser.cond:
                    while marker not in ser.log:
                        if time.monotonic() > deadline:
                            result['power_loss']['error'] = 'marker timeout'
                            return
                        ser.cond.wait(0.2)
                result['power_loss']['marker_seen'] = True
                time.sleep(delay)
                if proc.poll() is None:
                    proc.kill()
                result['power_loss']['killed'] = True

            power_loss_thread = threading.Thread(target=lose_power, daemon=True)
            power_loss_thread.start()
        if checkpoints:
            watcher = CheckpointWatcher(
                ser, qmp_socket, run_dir / 'screenshots', checkpoints)
            watcher.start()
        token, output, guest_rc, scenario_seconds = execute_guest(
            ser, cmd or 'uname -a; id; cat /proc/partitions', remaining())
        result['command_id'] = token
        (run_dir / 'guest-output.log').write_text(output + '\n')
        result.update(evaluate(output, guest_rc, scenario, profile,
                               {'storage': storage_mode}))
        result['guest_rc'] = guest_rc
        result['scenario_seconds'] = scenario_seconds
        if 'MANAGER_SNAPSHOT ' in output:
            manager = parse_manager_snapshots(output)
            (run_dir / 'manager-initialization.json').write_text(json.dumps(manager, indent=2) + '\n')
            result['manager_initialization'] = manager
        if scenario_name == 'vendor-lifecycle' and 'LIFECYCLE_CLIENT_PID ' in output:
            lifecycle = parse_lifecycle(output)
            (run_dir / 'lifecycle.json').write_text(json.dumps(lifecycle, indent=2) + '\n')
            result['lifecycle'] = lifecycle
            if result['verdict'] == 'PASS' and not (lifecycle['reaped'] and lifecycle['sigkill_requested']
                    and lifecycle['manager_plane1_registration_observed']):
                result['verdict'] = 'FAIL'
                result['failures'].append('lifecycle evidence did not confirm plane-1 registration, escalation and signaled-child reaping')
        elif scenario_name == 'vendor-lifecycle' and result['verdict'] == 'PASS':
            result['verdict'] = 'FAIL'
            result['failures'].append('lifecycle client identity/trace missing')
        result['applied_substitutions'] = sorted(set(result['applied_substitutions']) |
            set(storage.get('setup', {}).get('applied_substitutions', [])))
        if result['audit_requested']:
            result['audit'] = {'status': 'incomplete', 'reason': 'collection or validation did not complete'}
            if scenario_name == 'environment-audit':
                audit_output, audit_rc = output, guest_rc
            else:
                _, audit_output, audit_rc, audit_seconds = execute_guest(ser, audit_script(), remaining())
                result['audit_seconds'] = audit_seconds
            (run_dir / 'environment-audit.log').write_text(audit_output + '\n')
            audit = parse_audit(audit_output)
            (run_dir / 'environment.json').write_text(json.dumps(audit, indent=2) + '\n')
            status = evaluate(audit_output, audit_rc, {'checks': ['environment-audit']}, profile)
            result['audit'] = {'status': status['verdict'], 'path': str(run_dir / 'environment.json'),
                               'gaps': audit['gaps'], 'missing_required': audit['missing_required']}
            if status['verdict'] != 'PASS' or audit['missing_required']:
                result['verdict'] = 'FAIL'
        result['rc'] = (77 if result['verdict'] == 'BLOCKED' else
                        (guest_rc or 1) if result['verdict'] == 'FAIL' else 0)
        print(output)
        return result['rc']
    except Exception as exc:  # noqa: BLE001
        if (scenario and scenario.get('expect_qemu_exit') and ser is not None
                and proc is not None):
            exit_marker = str(scenario.get(
                'expect_qemu_exit_marker', 'HARNESS_CHECK reboot-marker PASS')).encode()
            exit_check = scenario.get('expect_qemu_exit_check', 'reboot-marker')
            if exit_marker in bytes(ser.log):
                try:
                    proc.wait(5)
                except subprocess.TimeoutExpired:
                    pass
                if proc.poll() is not None:
                    # Evaluate only this command's serial window so boot-time
                    # noise cannot fail the run. The exit check itself is
                    # harness evidence (marker + exit), not a guest-emitted
                    # HARNESS_CHECK line, so it is excluded from evaluation
                    # and synthesized as PASS afterwards.
                    captured = bytes(ser.log).decode(errors='replace')
                    frame = captured.rfind('IONIQ_COMMAND_BEGIN ')
                    window = captured[frame:] if frame >= 0 else captured
                    scenario_for_eval = dict(scenario)
                    scenario_for_eval['checks'] = [
                        name for name in scenario.get('checks', [])
                        if name != exit_check]
                    evaluated = evaluate(window, 0, scenario_for_eval, profile,
                                         {'storage': storage_mode})
                    checks = dict(evaluated.get('checks') or {})
                    checks[exit_check] = 'PASS'
                    evaluated.update(checks=checks, missing_checks=[])
                    result.update(evaluated)
                    result.update(error=None, guest_rc=None, reboot_exit=True,
                                  rc=0 if evaluated['verdict'] == 'PASS' else 1)
                    if evaluated['verdict'] == 'PASS':
                        print(f"[vm] expected exit marker observed; QEMU exited "
                              f"rc={proc.returncode}", flush=True)
                        return 0
                    result['error'] = ('expected exit marker present but checks '
                                       'failed: '
                                       f"{evaluated.get('failures') or evaluated.get('missing_checks')}")
                    print(f"ERROR: {result['error']}", file=sys.stderr)
                    return 1
        result.update(verdict='FAIL', rc=1, error=f'{type(exc).__name__}: {exc}')
        print(f"ERROR: {result['error']}", file=sys.stderr)
        return 1
    finally:
        # A second Ctrl-C must not interrupt the bounded owned-process cleanup.
        for signum in old_handlers:
            signal.signal(signum, signal.SIG_IGN)
        cleanup_errors = []
        stopped = True
        if watcher is not None:
            try:
                entries = watcher.finalize()
            except Exception as exc:  # noqa: BLE001
                entries = []
                result['screenshot']['checkpoint_error'] = (
                    f'{type(exc).__name__}: {exc}')
            result['screenshot']['checkpoints'] = entries
            reasons = checkpoint_failures(entries)
            if reasons and result.get('verdict') != 'BLOCKED':
                result['verdict'] = 'FAIL'
                result['rc'] = 1
                failures = result.setdefault('failures', [])
                for reason in reasons:
                    if reason not in failures:
                        failures.append(reason)
        if qmp_screenshot and qmp_socket is not None and proc is not None and proc.poll() is None:
            try:
                result['screenshot']['qmp'] = qmp_screendump(
                    qmp_socket, run_dir / 'qmp-screenshot.png')
            except Exception as exc:  # noqa: BLE001
                result['screenshot']['qmp_error'] = f'{type(exc).__name__}: {exc}'
        if (scenario and scenario.get('requires_visible_frame')
                and result.get('verdict') != 'BLOCKED'):
            qmp = result['screenshot'].get('qmp')
            if qmp:
                try:
                    pixels = nonblack_bbox(Path(qmp['path']))
                except RuntimeError as exc:
                    pixels = None
                    result['screenshot']['pixel_error'] = str(exc)
                result['screenshot']['qmp_pixels'] = pixels
                if not pixels or not pixels.get('bbox'):
                    result['verdict'] = 'FAIL'
                    result['rc'] = 1
                    reason = (result['screenshot'].get('pixel_error')
                              or 'visible frame required: QMP screenshot is blank')
                    result.setdefault('failures', []).append(reason)
            else:
                result['verdict'] = 'FAIL'
                result['rc'] = 1
                result.setdefault('failures', []).append(
                    'visible frame required: QMP screenshot missing (use --qmp-screenshot)')
        if (failure_bundle and result.get('verdict') == 'FAIL'
                and not result.get('boot_only')
                and not result.get('systemd_transition')
                and ser is not None and proc is not None and proc.poll() is None):
            try:
                from harness.failures import collect_failure_bundle
                collect_failure_bundle(ser, run_dir, result)
            except Exception as exc:  # noqa: BLE001
                result['failure_bundle'] = {
                    'error': f'{type(exc).__name__}: {exc}'
                }
        if (state is not None and not result.get('boot_only')
                and not result.get('systemd_transition')
                and ser is not None and proc is not None and proc.poll() is None):
            try:
                _, _, flush_rc, flush_seconds = execute_guest(ser, 'sync', 10)
                result['state'].update({'flush_rc': flush_rc, 'flush_seconds': flush_seconds})
            except Exception as exc:  # noqa: BLE001
                result['state']['flush_error'] = f'{type(exc).__name__}: {exc}'
        if proc is not None:
            try:
                if proc.poll() is None:
                    proc.kill()
                proc.wait(timeout=10)
            except Exception as exc:
                cleanup_errors.append(f'QEMU cleanup: {exc}')
                stopped = proc.poll() is not None
            result['qemu_returncode'] = proc.returncode
        if ser is not None:
            try:
                ser.close()
            except Exception as exc:
                cleanup_errors.append(f'serial cleanup: {exc}')
        if proc is not None:
            for stream in (proc.stdin, proc.stdout):
                if stream:
                    stream.close()
        for signum, handler in old_handlers.items():
            signal.signal(signum, handler)
        result['overlays'] = overlays
        result['applied_substitutions'] = sorted(set(result['applied_substitutions']) |
            set(storage.get('setup', {}).get('applied_substitutions', [])))
        if state_lock is not None:
            state_lock.close()
        if state is None and not keep_overlay and stopped:
            try:
                cleanup_overlays(run_dir, overlays)
            except Exception as exc:
                cleanup_errors.append(f'overlay cleanup: {exc}')
        result['overlays_retained'] = retained_overlays(run_dir, overlays)
        if state is None and not keep_overlay and stopped and not result['overlays_retained']:
            try:
                cleanup_storage(run_dir, storage)
            except Exception as exc:
                cleanup_errors.append(f'generated storage cleanup: {exc}')
        result['generated_storage_retained'] = any(
            Path(item['backing']).exists() for item in storage['volumes'].values())
        if artifact_serial is not None:
            try:
                artifacts = extract_artifacts(artifact_serial, run_dir)
                result['screenshot']['artifacts'] = artifacts
                result['screenshot']['ok'] = any(
                    item.get('name') == 'wayland-screenshot.png' and 'sha256' in item
                    for item in artifacts)
                if not result['screenshot']['ok']:
                    result['screenshot']['error'] = 'no wayland-screenshot.png artifact'
            except Exception as exc:  # noqa: BLE001
                result['screenshot']['error'] = f'artifact extraction: {exc}'
        if qmp_screenshot:
            result['screenshot']['ok'] = bool(
                result['screenshot'].get('qmp') or result['screenshot'].get('ok'))
        # Join host-side recovery threads before serializing result.json so
        # they can never mutate it mid-write, and make their errors part of
        # the verdict on every path (success, failure and early exit).
        for thread, key, label in (
                (removal_thread, 'usb_removal', 'usb removal'),
                (power_loss_thread, 'power_loss', 'power loss')):
            if thread is None:
                continue
            if thread.is_alive():
                thread.join(5)
            info = result.get(key)
            if not isinstance(info, dict):
                continue
            if thread.is_alive() and not info.get('error'):
                info['error'] = 'thread did not finish'
            error = info.get('error')
            if error and result.get('verdict') != 'BLOCKED':
                result['verdict'] = 'FAIL'
                result['rc'] = 1
                failures = result.setdefault('failures', [])
                message = f'{label}: {error}'
                if message not in failures:
                    failures.append(message)
        if cleanup_errors:
            result.update(verdict='FAIL', rc=1, cleanup_errors=cleanup_errors)
        if qmp_temp_dir is not None:
            shutil.rmtree(qmp_temp_dir, ignore_errors=True)
            (run_dir / 'qmp.path').unlink(missing_ok=True)
        result['total_seconds'] = round(time.monotonic() - t0, 3)
        (run_dir / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
        if outcome is not None:
            outcome['rc'] = result['rc']
        print(f"[vm] {result['verdict']} rc={result['rc']} result={run_dir / 'result.json'}", flush=True)
        if cleanup_errors:
            raise OSError('; '.join(cleanup_errors))


def prepare() -> None:
    if not KERNEL.exists() or not ROOTFS.exists():
        raise ValueError('missing inputs: prepare backing-image links explicitly; automatic rebuilding is disabled')
    print(f"kernel: {KERNEL} {KERNEL.stat().st_size}")
    print(f"kernel patched: {KERNEL_PATCHED} "
          f"{'yes' if kernel_is_patched(KERNEL_PATCHED) else 'no'}")
    print(f"rootfs: {ROOTFS} {ROOTFS.stat().st_size}")


def doctor(verify_images: bool = False, tools: Path | None = None,
           storage_mode: str = 'flat', graphics: bool = False,
           rootfs: Path | None = None) -> int:
    tools = tools or (VM / 'tools.dev.img' if (VM / 'tools.dev.img').is_file() else TOOLS)
    base_rootfs = Path(rootfs).resolve() if rootfs is not None else ROOTFS
    checks: dict[str, object] = {}
    ok = True

    def check(name: str, value: bool, detail: object = None) -> None:
        nonlocal ok
        checks[name] = {"ok": value, "detail": detail}
        ok = ok and value

    def note(name: str, detail: object) -> None:
        checks[name] = {"ok": True, "detail": detail}

    check("kvm_device", os.path.exists("/dev/kvm") and os.access("/dev/kvm", os.R_OK | os.W_OK),
          "/dev/kvm")
    version = qemu_version()
    check("qemu", bool(shutil.which("qemu-system-x86_64")), version)
    check("qemu_version", version_tuple(version) >= MIN_QEMU, {
        "found": version, "minimum": ".".join(map(str, MIN_QEMU))})
    check("qemu_img", bool(shutil.which("qemu-img")), shutil.which("qemu-img"))
    check("debugfs", bool(shutil.which("debugfs")), shutil.which("debugfs"))

    devices = qemu_devices()
    for device in REQUIRED_DEVICES:
        check(f"qemu_device_{device}", device in devices, device)
    displays = qemu_displays()
    check("qemu_display_none", "none" in displays, sorted(displays))
    note("qemu_display_backends", sorted(displays))

    if storage_mode == 'split':
        for command in ('fakeroot', 'mkfs.ext4'):
            check(f'split_storage_{command}', bool(shutil.which(command)), shutil.which(command))
        checks['split_storage_note'] = 'Synthetic USB-backed filesystems; production eMMC layout/settings/labels are not reproduced.'
    for name, path in (("kernel", KERNEL), ("rootfs", base_rootfs),
                       ("update", UPDATE), ("tools", tools)):
        check(name, path.exists(), str(path))
    checks['patched_kernel_optional'] = {'ok': kernel_is_patched(KERNEL_PATCHED),
                                         'detail': 'experimental; not required for bzImage+gdb'}
    try:
        tools_list = subprocess.run(
            ["debugfs", "-R", "ls -l /", str(tools)],
            capture_output=True, text=True, check=False).stdout
        check("tools_contents", "phase4.sh" in tools_list and "scenarios.sh" in tools_list,
              [line.split()[-1] for line in tools_list.splitlines()
               if line.strip() and not line.rstrip().endswith(" .")][:16])
    except Exception as exc:  # noqa: BLE001
        check("tools_contents", False, str(exc))
    try:
        tools_status = check_tools(tools)
        check("tools_manifest", tools_status["ok"], tools_status)
    except Exception as exc:  # noqa: BLE001
        check("tools_manifest", False, str(exc))

    pids = running_vm_pids()
    check("no_running_vm", not pids, {"pids": pids, "name": "vm-lab"})
    usage = shutil.disk_usage(VM)
    check("free_disk_gb", usage.free > 10 * 1024 ** 3,
          round(usage.free / 1024 ** 3, 1))
    note("runs", runs_stats(VM))
    scenarios = scenario_state(VM)
    check("scenarios", scenarios["ok"], scenarios)
    profiles = profile_state(VM)
    check("profiles", profiles["ok"], profiles)
    result_schema = check_all_results(VM)
    check("result_schema", result_schema["ok"], {
        k: result_schema[k]
        for k in ("checked", "valid", "legacy", "invalid", "missing",
                  "bench_only")
    })
    bench_schema = check_all_bench(VM)
    check("bench_schema", bench_schema["ok"], {
        k: bench_schema[k] for k in ("checked", "valid", "invalid")
    })

    state = compat_state(VM)
    if graphics:
        check("compat_host_kernel", state["host_kernel_ok"], state["host_kernel"])
        check("compat_initramfs", state["initramfs_ok"],
              state["initramfs"] + " (run: sh compat/build-initramfs.sh)")
        check("compat_modules", state["modules_ok"], state["missing_modules"])
        check("compat_spike", state["spike_ok"], state["spike"])
        check("compat_pin", state["pin"]["ok"], state["pin"])
    else:
        note("compat_capability", state)

    for name, path in (('kernel', KERNEL), ('rootfs', base_rootfs),
                       ('tools', tools), ('usb', UPDATE)):
        if path.is_file():
            checks[f'{name}_identity'] = image_identity(path, verify_images)
    checks['identity_note'] = 'Digests identify artifacts; no trusted reference manifest has been supplied.'

    actions: list[str] = []
    if checks.get("no_running_vm", {}).get("ok") is False:
        actions.append("stop the running vm-lab QEMU processes before a managed run")
    if checks.get("tools_manifest", {}).get("ok") is False:
        actions.append("rebuild the tools image: sh build_tools.sh tools.$(date +%Y%m%d).img")
    if checks.get("scenarios", {}).get("ok") is False:
        actions.append("fix scenario JSON contract problems reported by doctor")
    if checks.get("profiles", {}).get("ok") is False:
        actions.append("fix profile JSON contract problems reported by doctor")
    if checks.get("result_schema", {}).get("ok") is False:
        actions.append("inspect invalid runs: launch.py check-run --all")
    if checks.get("bench_schema", {}).get("ok") is False:
        actions.append("inspect invalid benchmark documents under runs/bench-*")
    if graphics:
        if checks.get("compat_initramfs", {}).get("ok") is False:
            actions.append("build the compat initramfs: sh compat/build-initramfs.sh")
        if checks.get("compat_modules", {}).get("ok") is False:
            actions.append("install the host virtio_gpu/bochs modules")
        if checks.get("compat_pin", {}).get("ok") is False:
            actions.append("record the compat kernel pin: sh compat/pin-kernel.sh")
    if actions:
        checks["next_actions"] = actions
    print(json.dumps({"ok": ok, "checks": checks}, indent=2))
    return 0 if ok else 1


def _recovery_power_loss(args, lock_info: dict) -> int:
    """Two-phase power-loss check; children run under the caller's lock."""
    state = args.state.resolve()
    phase1 = [sys.executable, '-B', str(VM / 'launch.py'), 'run', '--no-lock',
              '--profile', 'conformance', '--scenario', 'recovery-power-loss',
              '--state', str(state), '--timeout', str(args.timeout)]
    if args.reset:
        phase1.append('--reset')
    first = subprocess.run(phase1, capture_output=True, text=True)
    print(first.stdout, end='')
    if first.stderr:
        print(first.stderr, file=sys.stderr, end='')
    match = re.search(r'result=(\S+)', first.stdout)
    if first.returncode != 0 or not match:
        return first.returncode or 1
    result1 = json.loads(Path(match.group(1)).read_text())
    if result1.get('verdict') != 'PASS':
        print(json.dumps(result1, indent=2))
        return 1
    verify = ("test -f /tmp/power-loss-marker && echo POWER_LOSS_RECOVERED || "
              "{ echo POWER_LOSS_ABSENT; exit 1; }")
    phase2 = [sys.executable, '-B', str(VM / 'launch.py'), 'run', '--no-lock',
              '--profile', 'research', '--cmd', verify,
              '--state', str(state), '--timeout', str(args.timeout)]
    second = subprocess.run(phase2, capture_output=True, text=True)
    print(second.stdout, end='')
    if second.stderr:
        print(second.stderr, file=sys.stderr, end='')
    match = re.search(r'result=(\S+)', second.stdout)
    if second.returncode != 0 or not match:
        return second.returncode or 1
    result2 = json.loads(Path(match.group(1)).read_text())
    output = (Path(result2['run_dir']) / 'guest-output.log').read_text()
    summary = {
        'ok': result2.get('verdict') == 'PASS' and 'POWER_LOSS_RECOVERED' in output,
        'phase1': {'verdict': result1.get('verdict'),
                   'power_loss': result1.get('power_loss')},
        'phase2': {'verdict': result2.get('verdict'),
                   'recovered_marker': 'POWER_LOSS_RECOVERED' in output},
        'state': str(state),
        'lock': lock_info,
    }
    print(json.dumps(summary, indent=2))
    return 0 if summary['ok'] else 1


def parse_display_size(value: str) -> tuple[int, int]:
    try:
        width, height = (int(part) for part in value.lower().split('x', 1))
    except (TypeError, ValueError) as exc:
        raise argparse.ArgumentTypeError('expected WxH, e.g. 1920x720') from exc
    if not (320 <= width <= 3840 and 200 <= height <= 2160):
        raise argparse.ArgumentTypeError('display size out of range')
    return (width, height)


def main() -> int:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="action", required=True)
    sub.add_parser("prepare")
    d = sub.add_parser("doctor")
    d.add_argument('--verify-images', action='store_true', help='freshly hash large backing images (slow on CIFS)')
    d.add_argument('--tools', type=Path, help='tools image to check (prefers tools.dev.img)')
    d.add_argument('--rootfs', type=Path, default=None,
                   help='base vendor rootfs image to check (default: vm/rootfs.img)')
    d.add_argument('--storage', choices=('flat', 'split'), default='flat')
    d.add_argument('--graphics', action='store_true',
                   help='include Mode C compat-kernel graphics readiness checks')
    sub.add_parser('list-scenarios')
    inp = sub.add_parser('input', help='send a click or key to a running compat VM via QMP')
    inp.add_argument('--qmp', type=Path, required=True, help='QMP socket from the run directory')
    inp.add_argument('--click', metavar='X,Y', help='absolute tablet click in video pixels')
    inp.add_argument('--drag', metavar='X1,Y1,X2,Y2',
                     help='absolute tablet drag/swipe in video pixels')
    inp.add_argument('--key', metavar='QCODE', help='QEMU qcode, e.g. ret or a')
    inp.add_argument('--width', type=int, default=1280)
    inp.add_argument('--height', type=int, default=720)
    inp.add_argument('--button', choices=('left', 'middle', 'right'), default='left')
    shot = sub.add_parser('screenshot', help='capture a PNG from a running VM')
    target = shot.add_mutually_exclusive_group(required=True)
    target.add_argument('--qmp', type=Path, help='QMP socket from a run directory')
    target.add_argument('--run', metavar='RUN', help='run id or run directory')
    target.add_argument('--daemon-dir', type=Path,
                        help='persistent daemon directory')
    target.add_argument('--latest', action='store_true',
                        help='newest live daemon or one-shot run')
    shot.add_argument('--output', type=Path, default=None,
                      help='copy/rename the capture (base name for sequences)')
    shot.add_argument('--shots', type=int, default=1,
                      help='number of captures (default 1)')
    shot.add_argument('--interval', type=float, default=None,
                      help='seconds between captures (default 1s when --shots > 1)')
    shot.add_argument('--pixels', dest='pixels', action='store_true',
                      default=True, help='include non-black pixel metadata')
    shot.add_argument('--no-pixels', dest='pixels', action='store_false',
                      help='skip the host-side pixel scan')
    shot.add_argument('--timeout', type=float, default=15.0,
                      help='QMP connect/capture timeout in seconds')
    lst = sub.add_parser('list', help='list runs')
    lst.add_argument('--label', default=None)
    lst.add_argument('--scenario', default=None)
    lst.add_argument('--verdict', default=None)
    lst.add_argument('--schema', choices=('ok', 'legacy', 'invalid', 'missing'),
                     default=None, help='filter by result schema state')
    lst.add_argument('--limit', type=int, default=20)
    lst.add_argument('--json', action='store_true')
    show = sub.add_parser('show', help='print a run result')
    show.add_argument('run')
    show.add_argument('--strict', action='store_true',
                      help='exit 1 when the result schema has problems')
    check = sub.add_parser('check-run', help='validate a run result against the schema')
    check.add_argument('run', nargs='?')
    check.add_argument('--all', action='store_true',
                       help='validate every run result under runs/')
    check_bench = sub.add_parser('check-bench',
                                 help='validate a bench directory or bench.json')
    check_bench.add_argument('path', type=Path, nargs='?')
    check_bench.add_argument('--all', action='store_true',
                             help='validate every runs/bench-*/bench.json')
    check_bench.add_argument('--root', type=Path, default=None,
                             help='bench root for --all (default: runs/)')
    check_capture_parser = sub.add_parser(
        'check-capture', help='validate a car ground-truth capture directory')
    check_capture_parser.add_argument('path', type=Path)
    check_capture_parser.add_argument(
        '--verify-hashes', action='store_true',
        help='hash every file listed in meta/SHA256SUMS (slow)')
    check_capture_parser.add_argument(
        '--reject-maps', action='store_true',
        help='fail when an archive or raw image looks like map data')
    check_update_parser = sub.add_parser(
        'check-update', help='validate an offline update directory or ext4 image')
    check_update_parser.add_argument('path', type=Path)
    check_update_parser.add_argument(
        '--verify-hashes', action='store_true',
        help='hash every MANIFEST.sha256 target (slow for large payloads)')
    check_update_parser.add_argument(
        '--verify-files', action='store_true',
        help='compare declared IONIQ5_EU.ver sizes for files present on the media')
    check_dp_parser = sub.add_parser(
        'check-dp', help='validate a RedBend EF DP container')
    check_dp_parser.add_argument('path', type=Path)
    check_dp_parser.add_argument(
        '--key', default=None,
        help='lab HMAC key for the optional signature trailer')
    check_dm_parser = sub.add_parser(
        'check-dm-tree', help='validate a RedBend RDM tree without exposing credentials')
    check_dm_parser.add_argument('path', type=Path)
    check_dm_parser.add_argument('--compare', type=Path, default=None,
                                 help='diff leaf paths against a second tree (redacted)')
    check_dm_parser.add_argument('--fail-on-diff', action='store_true',
                                 help='with --compare, exit 1 when the trees differ')
    fumo = sub.add_parser(
        'fumo-exchange', help='run the offline FUMO state-machine exchange model')
    fumo.add_argument('--installed', default=None, metavar='VERSION')
    fumo.add_argument('--package-version', default='8')
    fumo.add_argument('--fail', choices=('download', 'install'), default=None)
    fumo.add_argument('--chunk-size', type=int, default=7)
    fumo.add_argument('--script', type=Path, default=None,
                      help='JSON list of FUMO operations (download, install, failures)')
    check_state = sub.add_parser(
        'check-update-state', help='audit vendor /update metadata without exposing URLs')
    check_state.add_argument('path', type=Path)
    mof = sub.add_parser(
        'mof-notify', help='decode a MOF/FUMO notification URI or build a lab one')
    mof.add_argument('uri', nargs='?')
    mof.add_argument('--encode', action='store_true')
    mof.add_argument('--vin', default='VIN:LABVIN00000000000_AVN')
    mof.add_argument('--previous', default='NE_E.EUR.S5W_L.001.001.250226')
    mof.add_argument('--next', dest='next_version',
                     default='NE_E.EUR.S5W_L.001.001.250604')
    mof.add_argument('--update-id', default='54728')
    mof.add_argument('--host', default='127.0.0.1:8002')
    dmq = sub.add_parser(
        'dmengine-queue', help='encode/decode vendor dmengine OEM queue messages')
    dmq.add_argument('queue_action', choices=('decode', 'encode', 'trace'))
    dmq.add_argument('--mtype', type=lambda value: int(value, 0),
                     default=OEM_COMMAND_TYPE)
    dmq.add_argument('--hex', default=None)
    dmq.add_argument('--code', type=int, default=1)
    dmq.add_argument('--field1', type=int, default=0)
    dmq.add_argument('--field2', type=int, default=0)
    dmq.add_argument('--text', default='')
    dmq.add_argument('--file', type=Path, default=None)
    build_media = sub.add_parser(
        'make-update-media', help='build a small synthetic update-stick image')
    build_media.add_argument('--output', type=Path, required=True)
    build_media.add_argument('--size-mb', type=int, default=32)
    build_media.add_argument('--payload-size', type=int, default=65536)
    check_scenario = sub.add_parser('check-scenario',
                                    help='validate scenario JSON contracts')
    check_scenario.add_argument('scenario', nargs='?',
                                help='registered scenario name or JSON path')
    check_scenario.add_argument('--all', action='store_true',
                                help='validate every registered scenario')
    check_profile = sub.add_parser('check-profile',
                                   help='validate profile JSON contracts')
    check_profile.add_argument('profile', nargs='?',
                               help='research|conformance or profile JSON path')
    check_profile.add_argument('--all', action='store_true',
                               help='validate every registered profile')
    extract = sub.add_parser('extract', help='copy an artifact out of a run')
    extract.add_argument('run')
    extract.add_argument('member')
    extract.add_argument('destination', type=Path)
    graft = sub.add_parser('prune', help='prune old runs (dry-run unless --apply)')
    graft.add_argument('--keep', type=int, default=20)
    graft.add_argument('--apply', action='store_true')
    graft.add_argument('--label', default=None)
    graft.add_argument('--scenario', default=None)
    graft.add_argument('--allow-no-result', action='store_true',
                       help='also prune dirs without result.json (regression bundles, interrupted runs)')
    gc = sub.add_parser('gc', help='prune with a larger default keep set')
    gc.add_argument('--keep', type=int, default=50)
    gc.add_argument('--apply', action='store_true')
    gc.add_argument('--label', default=None)
    gc.add_argument('--scenario', default=None)
    gc.add_argument('--allow-no-result', action='store_true',
                    help='also prune dirs without result.json (regression bundles, interrupted runs)')
    vis = sub.add_parser('visual', help='screenshot baselines and pixel diffs')
    vsub = vis.add_subparsers(dest='visual_action', required=True)
    vb = vsub.add_parser('baseline')
    vb.add_argument('run')
    vb.add_argument('member')
    vb.add_argument('name')
    vc = vsub.add_parser('compare')
    vc.add_argument('run')
    vc.add_argument('member')
    vc.add_argument('name')
    vc.add_argument('--threshold', type=float, default=0.01)
    vc.add_argument('--tolerance', type=int, default=8)
    vc.add_argument('--diff', type=Path, default=None)
    vsub.add_parser('list')
    dae = sub.add_parser('daemon', help='persistent VM: start/status/exec/console/screenshot/stop')
    dsub = dae.add_subparsers(dest='daemon_action', required=True)
    ds = dsub.add_parser('start')
    ds.add_argument('--daemon-dir', type=Path, default=VM / 'runs' / 'daemon')
    ds.add_argument('--kernel', choices=('vendor', 'compat'), default='vendor')
    ds.add_argument('--rootfs', type=Path, default=None,
                    help='base vendor rootfs image (default: vm/rootfs.img)')
    ds.add_argument('--state', type=Path, default=None)
    ds.add_argument('--reset', action='store_true')
    ds.add_argument('--tools', type=Path, default=None)
    ds.add_argument('--usb', type=Path, default=None)
    ds.add_argument('--payload', type=Path, default=None)
    ds.add_argument('--share', type=Path, default=None)
    ds.add_argument('--display', choices=('none', 'gtk', 'vnc', 'egl-headless'), default='none')
    ds.add_argument('--vnc-display', default=':1')
    ds.add_argument('--display-device', choices=('none', 'std', 'virtio-vga', 'virtio-vga-gl'), default='none')
    ds.add_argument('--network', action='store_true')
    ds.add_argument('--audio', action='store_true')
    ds.add_argument('--usb-host', action='append', default=[], metavar='VENDOR:PRODUCT')
    ds.add_argument('--smp', type=int, choices=(1, 2, 4), default=1)
    ds.add_argument('--memory', type=int, default=4096)
    ds.add_argument('--apic', action='store_true')
    ds.add_argument('--label', default='')
    ds.add_argument('--cache', choices=('writeback', 'writethrough', 'directsync',
                                       'unsafe', 'none'), default='writeback')
    ds.add_argument('--ready-timeout', type=float, default=180)
    ds.add_argument('--lock-timeout', type=float, default=180,
                    help='lock queue wait, capped at --ready-timeout')
    ds.add_argument('--command-log-max', type=int, default=1024 * 1024,
                    help='daemon command-log cap in bytes (rotates once)')
    ds.add_argument('--screenshot-keep', type=int, default=10,
                    help='keep the newest N screenshot captures in the daemon dir')
    ds.add_argument('--exec-output-max', type=int, default=1024 * 1024,
                    help='exec output cap in bytes (keeps the tail)')
    ds.add_argument('--pin-cpu', type=int, default=None, metavar='N',
                    help='pin all QEMU threads to host CPU N (performance experiment)')
    dserve = dsub.add_parser('_serve')
    dserve.add_argument('--config', type=Path, required=True)
    drestart = dsub.add_parser('restart', help='stop and start with the stored config')
    drestart.add_argument('--daemon-dir', type=Path, default=VM / 'runs' / 'daemon')
    drestart.add_argument('--reset', action='store_true',
                          help='discard persistent state overlays on restart')
    dlist = dsub.add_parser('list', help='list daemon directories and liveness')
    dlist.add_argument('--root', type=Path, default=VM / 'runs')
    dlist.add_argument('--json', action='store_true')
    dlist.add_argument('--fail-stale', action='store_true',
                       help='exit 1 when any daemon entry is stale')
    dlist.add_argument('--state', choices=('starting', 'ready', 'stopped',
                                           'error', 'stale'), default=None,
                       help='only show entries in this state')
    for name in ('status', 'stop', 'screenshot', 'console', 'exec'):
        p = dsub.add_parser(name)
        p.add_argument('--daemon-dir', type=Path, default=VM / 'runs' / 'daemon')
        if name == 'exec':
            p.add_argument('--cmd', required=True)
            p.add_argument('--timeout', type=float, default=300)
        if name == 'screenshot':
            p.add_argument('--output', type=Path, default=None)
        if name == 'console':
            p.add_argument('--lines', type=int, default=200)
            p.add_argument('--follow', action='store_true')
    rp = sub.add_parser('recovery-power-loss', help='two-phase power-loss recovery check')
    rp.add_argument('--state', type=Path, default=VM / 'states' / 'recovery-power-loss')
    rp.add_argument('--reset', action='store_true')
    rp.add_argument('--timeout', type=float, default=180)
    rp.add_argument('--no-lock', action='store_true',
                    help='do not serialize the two phases against other VM runs (unsafe)')
    rp.add_argument('--lock-timeout', type=float, default=600,
                    help='seconds to wait for the VM boot lock (default 600)')
    r = sub.add_parser("run")
    r.add_argument("--cmd", default=None)
    r.add_argument('--label', default='', help='searchable run label')
    r.add_argument('--profile', choices=('research', 'conformance'), default='research')
    r.add_argument('--scenario', choices=SCENARIO_NAMES)
    r.add_argument('--storage', choices=('flat', 'split'), default='flat',
                   help='split adds synthetic isolated update/rwdata/log filesystems, not a production disk layout')
    r.add_argument('--storage-size', action='append', default=[], metavar='ROLE=MiB',
                   help='synthetic volume size: update, rwdata or logdata; 16..8192 MiB')
    r.add_argument('--audit', action='store_true', help='collect a read-only guest environment census after the command')
    r.add_argument('--keep-overlay', action='store_true')
    r.add_argument('--graphics', choices=('patched-offscreen', 'mesa112'), default='patched-offscreen',
                   help='managed research application graphics mode; Mesa remains experimental')
    r.add_argument('--verify-images', action='store_true')
    r.add_argument("--interactive", action="store_true")
    r.add_argument("--timeout", type=float, default=300)
    r.add_argument("--usb", type=Path, default=None,
                   help="raw image to expose as a QEMU USB mass-storage stick")
    r.add_argument("--tools", type=Path, default=None,
                   help="second raw image exposed as a USB stick (research tools)")
    r.add_argument('--share', type=Path, default=None,
                   help='compat mode only: host directory mounted at /media/host via 9p')
    r.add_argument('--display', choices=('none', 'gtk', 'vnc', 'egl-headless'), default='none',
                   help='interactive display backend (gtk needs a desktop session)')
    r.add_argument('--vnc-display', default=':1', metavar=':N',
                   help='VNC display number/address for --display vnc (default :1)')
    r.add_argument('--state', type=Path, default=None,
                   help='persistent overlay directory (reuse across runs)')
    r.add_argument('--reset', action='store_true',
                   help='with --state, discard and recreate the persistent overlays')
    r.add_argument('--network', action='store_true',
                   help='compat research only: user-mode net, restrict=on, hostfwd 2222->22')
    r.add_argument('--audio', action='store_true',
                   help='compat only: intel-hda + hda-duplex with a null host backend')
    r.add_argument('--usb-host', action='append', default=[], metavar='VENDOR:PRODUCT',
                   help='compat only: passthrough a host USB device by hex IDs (repeatable)')
    r.add_argument('--cache', choices=('writeback', 'writethrough', 'directsync',
                                      'unsafe', 'none'), default='writeback',
                   help='qcow2 cache mode for non-persistent drives')
    r.add_argument('--rootfs', type=Path, default=None,
                   help='base vendor rootfs image (default: vm/rootfs.img; OEM data stays outside git)')
    r.add_argument('--root-partition', default=None, metavar='PART',
                   help='vendor GPT image active root, e.g. /dev/mmcblk0p5 (default: whole device)')
    r.add_argument('--kernel-image', type=Path, default=None,
                   help='vendor kernel image to boot (default: tools/vm/bzImage)')
    r.add_argument('--allow-stale-tools', action='store_true',
                   help='research only: boot a stale/unmanifested tools image with a warning')
    r.add_argument('--allow-kernel-mismatch', action='store_true',
                   help='research only: boot compat mode despite a kernel-pin mismatch')
    r.add_argument('--screenshot', action='store_true',
                   help='capture wayland-screenshot.png through the second serial artifact channel')
    r.add_argument('--qmp-screenshot', action='store_true',
                   help='attach a display device and capture qmp-screenshot.png via QMP')
    r.add_argument('--display-device', choices=('none', 'std', 'virtio-vga', 'virtio-vga-gl'), default='none',
                   help='QEMU display device for QMP screendump (default: auto std for --qmp-screenshot)')
    r.add_argument('--display-size', type=parse_display_size, default=(1280, 720), metavar='WxH',
                   help='virtio-vga display size for QMP screendump (default: 1280x720)')
    r.add_argument('--smp', type=int, choices=(1, 2, 4), default=1,
                   help='guest CPUs (vendor kernel NR_CPUS=4)')
    r.add_argument('--memory', type=int, default=4096, metavar='MiB',
                   help='guest memory in MiB (1024..8192)')
    r.add_argument('--apic', action='store_true',
                   help='omit the noapic kernel argument (experimental)')
    r.add_argument('--no-failure-bundle', action='store_false', dest='failure_bundle',
                   help='skip the post-FAIL guest log bundle')
    r.add_argument("--kernel", choices=("vendor", "compat", "auto", "bzimage", "vmlinux"),
                   default="vendor",
                   help="vendor (exact 4.1.27-abl) or compat (pinned/host kernel + initramfs); legacy auto/bzimage/vmlinux select vendor sub-modes")
    r.add_argument("--payload", type=Path, default=None,
                   help="directory (built to ext4) or image for a third USB stick")
    r.add_argument('--dry-run', action='store_true',
                   help='build command.json and exit without starting QEMU')
    r.add_argument('--no-lock', action='store_true',
                   help='do not serialize this boot against other VM runs (unsafe)')
    r.add_argument('--lock-timeout', type=float, default=600,
                   help='seconds to wait for the VM boot lock (default 600)')
    r.add_argument('--pin-cpu', type=int, default=None, metavar='N',
                   help='pin all QEMU threads to host CPU N (performance experiment)')
    args = ap.parse_args()
    if args.action == "prepare":
        prepare()
        return 0
    if args.action == "doctor":
        return doctor(args.verify_images, args.tools, args.storage,
                      args.graphics, args.rootfs)
    if args.action == 'list-scenarios':
        for name in SCENARIO_NAMES:
            item = load_scenario(name)
            print(f"{name}: {item['description']}")
        return 0
    if args.action == 'recovery-power-loss':
        lock = (nullcontext({'held': False}) if args.no_lock
                else run_lock(VM, args.lock_timeout))
        try:
            with lock as lock_info:
                return _recovery_power_loss(args, lock_info)
        except LockTimeout as exc:
            print(f'ERROR: {exc}', file=sys.stderr)
            return 1
    if args.action == 'daemon':
        if args.daemon_action == '_serve':
            config = json.loads(args.config.read_text())
            return daemon_mod._serve(config)
        if args.daemon_action == 'list':
            rows = daemon_mod.list_daemons(args.root)
            if args.state == 'stale':
                rows = [row for row in rows if row['stale']]
            elif args.state:
                rows = [row for row in rows if row['state'] == args.state]
            if args.json:
                print(json.dumps(rows, indent=2))
            else:
                for row in rows:
                    marker = ' STALE' if row['stale'] else ''
                    print(f"{row['dir']} {row['state'] or 'unknown':8} "
                          f"daemon={'alive' if row['daemon_alive'] else 'dead':5} "
                          f"qemu={'alive' if row['qemu_alive'] else 'dead':5} "
                          f"kernel={row['kernel'] or '?'} "
                          f"log={row['command_log_bytes']}B "
                          f"shots={row['screenshot_count']}{marker}")
            if args.fail_stale and any(row['stale'] for row in rows):
                return 1
            return 0
        daemon_dir = args.daemon_dir.resolve()
        if args.daemon_action == 'start':
            if args.reset and args.state is None:
                ap.error('--reset requires --state')
            if args.pin_cpu is not None:
                try:
                    validate_pin_cpu(args.pin_cpu)
                except ValueError as exc:
                    ap.error(str(exc))
            if args.command_log_max <= 0:
                ap.error('--command-log-max must be positive')
            if args.screenshot_keep <= 0:
                ap.error('--screenshot-keep must be positive')
            if args.exec_output_max <= 0:
                ap.error('--exec-output-max must be positive')
            if args.kernel == 'compat':
                pin = verify_kernel_pin()
                if not pin['ok']:
                    ap.error('compat kernel pin mismatch: ' + '; '.join(pin.get('problems', [])))
                if not COMPAT_INITRAMFS.is_file():
                    ap.error('compat initramfs missing; run sh compat/build-initramfs.sh')
            if args.share is not None and args.kernel != 'compat':
                ap.error('--share requires --kernel compat')
            if args.network and args.kernel != 'compat':
                ap.error('--network requires --kernel compat')
            if args.audio and args.kernel != 'compat':
                ap.error('--audio requires --kernel compat')
            if args.usb_host and args.kernel != 'compat':
                ap.error('--usb-host requires --kernel compat')
            config = {
                'daemon_dir': str(daemon_dir),
                'kernel_target': args.kernel,
                'rootfs': str(args.rootfs.resolve()) if args.rootfs else None,
                'state': str(args.state.resolve()) if args.state else None,
                'reset': args.reset,
                'tools': str(args.tools.resolve()) if args.tools else None,
                'usb': str(args.usb.resolve()) if args.usb else None,
                'payload': str(args.payload.resolve()) if args.payload else None,
                'share': str(args.share.resolve()) if args.share else None,
                'display': args.display,
                'vnc_display': args.vnc_display,
                'display_device': args.display_device,
                'network': args.network,
                'audio': args.audio,
                'usb_host': args.usb_host,
                'smp': args.smp,
                'memory_mb': args.memory,
                'apic': args.apic,
                'label': args.label,
                'cache': args.cache,
                'ready_timeout': args.ready_timeout,
                'lock_timeout': args.lock_timeout,
                'command_log_max': args.command_log_max,
                'screenshot_keep': args.screenshot_keep,
                'exec_output_max': args.exec_output_max,
                'pin_cpu': args.pin_cpu,
            }
            try:
                status = daemon_mod.start(config, VM / 'launch.py', args.ready_timeout + 30)
            except (RuntimeError, TimeoutError, OSError) as exc:
                ap.error(str(exc))
            print(json.dumps(status, indent=2))
            return 0
        if args.daemon_action == 'restart':
            config_file = daemon_mod.config_path(daemon_dir)
            if not config_file.is_file():
                print('ERROR: daemon config missing; start it first',
                      file=sys.stderr)
                return 1
            try:
                config = json.loads(config_file.read_text())
            except (OSError, json.JSONDecodeError) as exc:
                print(f'ERROR: cannot read daemon config: {exc}', file=sys.stderr)
                return 1
            problem = restart_config_problem(config)
            if problem:
                print(f'ERROR: cannot restart: {problem}', file=sys.stderr)
                return 1
            try:
                validate_pin_cpu(config.get('pin_cpu'))
            except ValueError as exc:
                print(f'ERROR: cannot restart: {exc}', file=sys.stderr)
                return 1
            if args.reset and not config.get('state'):
                print('ERROR: --reset requires a daemon started with --state',
                      file=sys.stderr)
                return 1
            daemon_mod.stop(daemon_dir)
            argv = daemon_restart_argv(config, daemon_dir, reset=args.reset)
            return subprocess.run(argv, cwd=str(VM)).returncode
        if args.daemon_action == 'status':
            status = daemon_mod.read_status(daemon_dir)
            try:
                response = daemon_mod.request(daemon_dir, {'action': 'status'}, timeout=5)
                if response.get('ok'):
                    status = response['status']
                else:
                    status['reachable'] = False
                    status['error'] = response.get('error')
            except (OSError, RuntimeError, TimeoutError) as exc:
                status['reachable'] = False
                status['reachable_error'] = str(exc)
            print(json.dumps(status, indent=2))
            return 0 if status.get('state') == 'ready' else 1
        if args.daemon_action == 'stop':
            status = daemon_mod.stop(daemon_dir)
            print(json.dumps(status, indent=2))
            return 0 if status.get('state') == 'stopped' else 1
        if args.daemon_action == 'exec':
            if not math.isfinite(args.timeout) or args.timeout <= 0:
                ap.error('daemon exec timeout must be finite and positive')
            try:
                response = daemon_mod.request(
                    daemon_dir, {'action': 'exec', 'cmd': args.cmd,
                                 'timeout': args.timeout},
                    timeout=args.timeout + 30)
            except (OSError, RuntimeError, TimeoutError) as exc:
                print(f'ERROR: {exc}', file=sys.stderr)
                return 1
            if not response.get('ok'):
                print(f"ERROR: {response.get('error', 'daemon exec failed')}",
                      file=sys.stderr)
                return 1
            if response.get('output_truncated'):
                print(f"WARNING: output truncated to "
                      f"{len(response.get('output', '').encode())} bytes",
                      file=sys.stderr)
            print(response.get('output', ''))
            return int(response.get('rc', 1))
        if args.daemon_action == 'screenshot':
            requested = args.output.resolve() if args.output else None
            try:
                response = daemon_screenshot(daemon_dir, requested)
            except (OSError, RuntimeError, TimeoutError) as exc:
                if str(exc).startswith('cannot copy screenshot'):
                    ap.error(str(exc))
                print(f'ERROR: {exc}', file=sys.stderr)
                return 1
            print(json.dumps(response, indent=2))
            return 0
        if args.daemon_action == 'console':
            try:
                return daemon_mod.console(daemon_dir, args.lines, args.follow)
            except (OSError, RuntimeError) as exc:
                ap.error(str(exc))
    if args.action == 'input':
        modes = sum(1 for value in (args.click, args.drag, args.key) if value)
        if modes != 1:
            ap.error('input requires exactly one of --click X,Y, --drag X1,Y1,X2,Y2 or --key QCODE')
        try:
            if args.click:
                x, y = parse_click(args.click)
                result = qmp_click(args.qmp, x, y, args.width, args.height,
                                   args.button)
            elif args.drag:
                x1, y1, x2, y2 = parse_drag(args.drag)
                result = qmp_drag(args.qmp, x1, y1, x2, y2, args.width,
                                  args.height, args.button)
            else:
                result = qmp_key(args.qmp, args.key)
        except (ValueError, OSError, QmpError) as exc:
            ap.error(str(exc))
        print(json.dumps(result, indent=2))
        return 0
    if args.action == 'screenshot':
        if args.shots < 1:
            ap.error('--shots must be positive')
        if args.shots > 1000:
            ap.error('--shots must be at most 1000')
        if not math.isfinite(args.timeout) or args.timeout <= 0:
            ap.error('--timeout must be finite and positive')
        interval = (1.0 if args.shots > 1 else 0.0) if args.interval is None \
            else args.interval
        if not math.isfinite(interval) or interval < 0:
            ap.error('--interval must be a finite non-negative number')
        try:
            if args.qmp:
                kind = 'qmp'
                qmp_path = args.qmp
                owner = qmp_path.resolve().parent
            elif args.run:
                kind = 'qmp'
                qmp_path = run_qmp_socket(VM, args.run)
                owner = qmp_path.parent
            elif args.daemon_dir:
                kind = 'daemon'
                qmp_path = None
                owner = args.daemon_dir.resolve()
            else:
                target = latest_live(VM)
                kind = target['kind']
                owner = Path(target['directory'])
                qmp_path = Path(target['qmp']) if kind == 'qmp' else None
        except (OSError, ValueError) as exc:
            print(json.dumps({'ok': False, 'error': str(exc)}, indent=2))
            return 1

        stamp = time.time_ns()
        captures = []
        for index in range(args.shots):
            output = None
            if kind != 'daemon' or args.output is not None:
                try:
                    output = screenshot_output(args.output, owner, kind, stamp,
                                               index, args.shots)
                except (OSError, ValueError) as exc:
                    print(json.dumps({'ok': False, 'error': str(exc),
                                      'captures': captures}, indent=2))
                    return 1
                if not output.parent.is_dir():
                    print(json.dumps({
                        'ok': False,
                        'error': f'output directory does not exist: {output.parent}',
                        'captures': captures}, indent=2))
                    return 1
            try:
                if kind == 'daemon':
                    daemon_dir = (args.daemon_dir.resolve()
                                  if args.daemon_dir else owner)
                    response = daemon_screenshot(daemon_dir, output)
                    metadata = dict(response.get('screenshot') or {})
                    if response.get('copied_to'):
                        metadata['path'] = response['copied_to']
                    if response.get('pruned'):
                        metadata['pruned'] = response['pruned']
                else:
                    metadata = qmp_screendump(qmp_path, output,
                                              timeout=args.timeout)
                if args.pixels:
                    try:
                        metadata['pixels'] = nonblack_bbox(
                            Path(metadata['path']))
                    except Exception as exc:  # noqa: BLE001
                        metadata['pixel_error'] = f'{type(exc).__name__}: {exc}'
            except (OSError, RuntimeError, ValueError) as exc:
                print(json.dumps({'ok': False, 'error': str(exc),
                                  'captures': captures}, indent=2))
                return 1
            captures.append(metadata)
            if index + 1 < args.shots and interval:
                time.sleep(interval)
        if len(captures) == 1:
            print(json.dumps({'ok': True, **captures[0]}, indent=2))
        else:
            print(json.dumps({'ok': True, 'captures': captures}, indent=2))
        return 0
    if args.action == 'list':
        if args.limit < 0:
            ap.error('--limit must be non-negative')
        runs = filter_runs(collect_runs(VM), args.label, args.scenario,
                           args.verdict)
        if args.schema:
            runs = [item for item in runs if item['schema_state'] == args.schema]
        runs = runs[:args.limit]
        if args.json:
            print(json.dumps(runs, indent=2))
        else:
            for item in runs:
                label = f" [{item['label']}]" if item['label'] else ''
                marker = ' !schema' if item['schema_state'] == 'invalid' else ''
                print(f"{item['run']} {item['verdict']:8} {item['mode']:6} "
                      f"{item['scenario'] or 'custom':20} {label}{marker}")
        return 0
    if args.action == 'check-run':
        if args.all and args.run:
            ap.error('check-run accepts a run id or --all, not both')
        if args.all:
            report = check_all_results(VM)
            print(json.dumps(report, indent=2))
            return 0 if report['ok'] else 1
        if not args.run:
            ap.error('check-run requires a run id or --all')
        run_path = VM / 'runs' / args.run / 'result.json'
        data, problems = validate_file(run_path)
        print(json.dumps({
            'run': args.run,
            'ok': not problems,
            'schema_state': schema_state(data, problems),
            'schema_version': (data or {}).get('schema_version'),
            'problems': problems,
        }, indent=2))
        return 0 if not problems else 1
    if args.action == 'check-scenario':
        if args.all and args.scenario:
            ap.error('check-scenario accepts a scenario or --all, not both')
        if args.all:
            report = scenario_state(VM)
            print(json.dumps(report, indent=2))
            return 0 if report['ok'] else 1
        if not args.scenario:
            ap.error('check-scenario requires a scenario or --all')
        value = args.scenario
        path = Path(value)
        if path.is_file():
            name = path.stem
        elif value in SCENARIO_NAMES:
            name = value
            path = VM / 'scenarios' / f'{name}.json'
        else:
            print(json.dumps({'scenario': value, 'ok': False,
                              'problems': ['unknown scenario or missing file']},
                             indent=2))
            return 1
        try:
            data = json.loads(path.read_text())
        except (OSError, json.JSONDecodeError) as exc:
            print(json.dumps({'scenario': name, 'path': str(path), 'ok': False,
                              'problems': [f'cannot read: {exc}']}, indent=2))
            return 1
        problems = validate_scenario(name, data, VM)
        print(json.dumps({'scenario': name, 'path': str(path),
                          'ok': not problems, 'problems': problems}, indent=2))
        return 0 if not problems else 1
    if args.action == 'check-profile':
        if args.all and args.profile:
            ap.error('check-profile accepts a profile or --all, not both')
        if args.all:
            report = profile_state(VM)
            print(json.dumps(report, indent=2))
            return 0 if report['ok'] else 1
        if not args.profile:
            ap.error('check-profile requires a profile or --all')
        value = args.profile
        path = Path(value)
        if path.is_file():
            name = path.stem
        elif value in PROFILE_NAMES:
            name = value
            path = VM / 'profiles' / f'{name}.json'
        else:
            print(json.dumps({'profile': value, 'ok': False,
                              'problems': ['unknown profile or missing file']},
                             indent=2))
            return 1
        try:
            data = json.loads(path.read_text())
        except (OSError, json.JSONDecodeError) as exc:
            print(json.dumps({'profile': name, 'path': str(path), 'ok': False,
                              'problems': [f'cannot read: {exc}']}, indent=2))
            return 1
        problems = validate_profile(name, data)
        print(json.dumps({'profile': name, 'path': str(path),
                          'ok': not problems, 'problems': problems}, indent=2))
        return 0 if not problems else 1
    if args.action == 'check-capture':
        report = check_capture(args.path, verify_hashes=args.verify_hashes,
                               reject_maps=args.reject_maps)
        print(json.dumps(report, indent=2))
        return 0 if report['ok'] else 1
    if args.action == 'check-update':
        report = check_update_media(args.path, verify_hashes=args.verify_hashes,
                                    verify_files=args.verify_files)
        print(json.dumps(report, indent=2))
        return 0 if report['ok'] else 1
    if args.action == 'check-dp':
        report = check_dp(args.path,
                          args.key.encode() if args.key else None)
        print(json.dumps(report, indent=2))
        return 0 if report['ok'] else 1
    if args.action == 'check-dm-tree':
        if args.fail_on_diff and args.compare is None:
            ap.error('--fail-on-diff requires --compare')
        report = (diff_trees(args.path, args.compare) if args.compare is not None
                  else check_dm_tree(args.path))
        print(json.dumps(report, indent=2))
        ok = report['ok']
        if args.compare is not None and args.fail_on_diff:
            ok = ok and report['identical']
        return 0 if ok else 1
    if args.action == 'fumo-exchange':
        if args.script is not None:
            steps = json.loads(args.script.read_text())
            report = run_script(steps, installed=args.installed,
                                chunk_size=args.chunk_size)
        else:
            report = run_exchange(installed=args.installed,
                                  package_version=args.package_version,
                                  fail_stage=args.fail,
                                  chunk_size=args.chunk_size)
        print(json.dumps(report, indent=2))
        return 0 if report['ok'] else 1
    if args.action == 'make-update-media':
        try:
            report = build_update_image(args.output, args.size_mb,
                                        args.payload_size)
        except (ValueError, OSError, RuntimeError) as exc:
            print(json.dumps({'ok': False, 'error': str(exc)}, indent=2))
            return 1
        print(json.dumps({'ok': True, **report}, indent=2))
        return 0
    if args.action == 'dmengine-queue':
        try:
            if args.queue_action == 'trace':
                if args.file is None:
                    ap.error('dmengine-queue trace requires --file')
                messages = parse_strace(args.file.read_text(errors='replace'))
                report = {'ok': True, 'count': len(messages),
                          'messages': messages}
            elif args.queue_action == 'decode':
                if not args.hex:
                    ap.error('dmengine-queue decode requires --hex')
                data = bytes.fromhex(args.hex)
                report = {'ok': True, **decode_message(args.mtype, data)}
            else:
                if args.mtype == OEM_COMMAND_TYPE:
                    mtype, data = encode_command(args.code, args.field1,
                                                 args.field2, args.text)
                elif args.mtype == OEM_EVENT_TYPE:
                    mtype, data = encode_event(args.code, args.field1,
                                               args.field2, args.text)
                else:
                    raise ValueError(f'unknown mtype: {args.mtype:#x}')
                report = {'ok': True, 'mtype': mtype, 'hex': data.hex()}
        except (ValueError, QueueError) as exc:
            print(json.dumps({'ok': False, 'error': str(exc)}, indent=2))
            return 1
        print(json.dumps(report, indent=2))
        return 0
    if args.action == 'mof-notify':
        try:
            if args.encode:
                uri = build_notification(args.vin, args.previous,
                                         args.next_version, args.update_id,
                                         args.host)
                report = {'ok': True, 'uri': uri}
            else:
                if not args.uri:
                    ap.error('mof-notify requires a URI or --encode')
                report = {'ok': True, **decode_notification(args.uri)}
        except MofError as exc:
            print(json.dumps({'ok': False, 'error': str(exc)}, indent=2))
            return 1
        print(json.dumps(report, indent=2))
        return 0
    if args.action == 'check-update-state':
        report = check_update_state(args.path)
        print(json.dumps(report, indent=2))
        return 0 if report['ok'] else 1
    if args.action == 'check-bench':
        if args.all and args.path:
            ap.error('check-bench accepts a path or --all, not both')
        if args.all:
            root = args.root or (VM / 'runs')
            report = check_all_bench_dir(root)
            print(json.dumps(report, indent=2))
            return 0 if report['ok'] else 1
        if not args.path:
            ap.error('check-bench requires a path or --all')
        path = args.path
        if path.is_dir():
            path = path / 'bench.json'
        try:
            data = json.loads(path.read_text())
        except (OSError, json.JSONDecodeError) as exc:
            print(json.dumps({'path': str(path), 'ok': False,
                              'problems': [f'cannot read: {exc}']}, indent=2))
            return 1
        problems = validate_bench(data)
        print(json.dumps({'path': str(path), 'ok': not problems,
                          'problems': problems}, indent=2))
        return 0 if not problems else 1
    if args.action in ('show', 'extract'):
        run_path = VM / 'runs' / args.run / 'result.json'
        if args.action == 'show':
            if not run_path.is_file():
                ap.error(f'run result not found: {run_path}')
            raw = run_path.read_text()
            print(raw, end='' if raw.endswith('\n') else '\n')
            data, problems = validate_file(run_path)
            state = schema_state(data, problems)
            print(f"schema: {state}"
                  + (f" ({len(problems)} problem(s))" if problems else ''),
                  file=sys.stderr)
            if args.strict and problems:
                return 1
            return 0
        try:
            print(json.dumps(extract_run(VM, args.run, args.member,
                                         args.destination), indent=2))
        except (ValueError, OSError) as exc:
            ap.error(str(exc))
        return 0
    if args.action in ('prune', 'gc'):
        try:
            print(json.dumps(prune_runs(VM, args.keep, args.apply,
                                        args.label, args.scenario,
                                        args.allow_no_result), indent=2))
        except (ValueError, OSError) as exc:
            ap.error(str(exc))
        return 0
    if args.action == 'visual':
        baselines = VM / 'baselines'
        if args.visual_action == 'list':
            print(json.dumps(list_baselines(baselines), indent=2))
            return 0
        root = (VM / 'runs').resolve()
        source = (root / args.run / args.member).resolve()
        if root not in source.parents or not source.is_file():
            ap.error(f'run member not found or unsafe: {args.run}/{args.member}')
        try:
            if args.visual_action == 'baseline':
                print(json.dumps(visual_baseline(source, args.name, baselines,
                                                 args.run), indent=2))
                return 0
            status = visual_compare(source, args.name, baselines,
                                    args.threshold, args.tolerance, args.diff)
        except (ValueError, OSError, RuntimeError) as exc:
            ap.error(str(exc))
        print(json.dumps(status, indent=2))
        return 0 if status.get('ok') else 1
    if args.scenario and (args.cmd is not None or args.interactive):
        ap.error('--scenario cannot be combined with --cmd or --interactive')
    if args.kernel == 'compat':
        kernel_target, vendor_mode = 'compat', 'auto'
    elif args.kernel == 'vendor':
        kernel_target, vendor_mode = 'vendor', 'auto'
    else:
        kernel_target, vendor_mode = 'vendor', args.kernel
    if args.pin_cpu is not None:
        validate_pin_cpu(args.pin_cpu)
    lock = (nullcontext({'held': False}) if args.no_lock or args.dry_run
            else run_lock(VM, args.lock_timeout))
    try:
        with lock as lock_info:
            return run(args.cmd, args.interactive, args.timeout, args.usb, args.tools,
                       vendor_mode, args.payload, args.profile, args.scenario,
                       args.keep_overlay, args.verify_images, args.graphics,
                       args.storage, parse_sizes(args.storage_size), args.audit,
                       args.allow_stale_tools, args.screenshot, args.qmp_screenshot,
                       args.display_device, args.display_size,
                       args.smp, args.memory, args.apic,
                       args.failure_bundle, kernel_target, args.allow_kernel_mismatch,
                       args.share, args.display, args.vnc_display, args.label,
                       args.state, args.reset, args.network, args.audio, args.usb_host,
                       args.cache, pin_cpu=args.pin_cpu,
                       dry_run=args.dry_run, lock_info=lock_info,
                       rootfs=args.rootfs, root_partition=args.root_partition,
                       kernel_image=args.kernel_image)
    except LockTimeout as exc:
        print(f'ERROR: {exc}', file=sys.stderr)
        return 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, OSError) as exc:
        sys.exit(f'ERROR: {exc}')
