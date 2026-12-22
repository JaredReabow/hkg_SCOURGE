# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Local and SSH command transport for the SCOURGE agent MCP server.

No shell is used for local commands.  Remote commands are passed as a single
argument to ``ssh``; callers construct them from validated, structured input.
SSH always runs in batch mode with host-key checking enabled.  The car's old
OpenSSH prints a post-quantum warning on every connection; that known warning
is removed from the captured stderr, never treated as success or failure.
"""

from __future__ import annotations

import os
import selectors
import shlex
import signal
import subprocess
import threading
import time
from dataclasses import dataclass
from pathlib import Path

DEFAULT_MAX_OUTPUT = 8 * 1024 * 1024

PQ_WARNING_MARKERS = (
    "post-quantum",
    "store now, decrypt later",
    "openssh.com/pq.html",
    "may need to be upgraded",
)


@dataclass
class CommandResult:
    rc: int
    out: str = ""
    err: str = ""
    duration: float = 0.0
    timed_out: bool = False
    argv: list[str] | None = None

    @property
    def ok(self) -> bool:
        return self.rc == 0 and not self.timed_out

    def text(self, limit: int = 0) -> str:
        body = (self.out or "").strip()
        if limit and len(body) > limit:
            body = body[-limit:]
        return body


def clean_ssh_stderr(text: str) -> str:
    """Drop the known PQ warning, keep every other diagnostic."""
    kept = []
    for line in (text or "").splitlines():
        low = line.lower()
        if any(marker in low for marker in PQ_WARNING_MARKERS):
            continue
        kept.append(line)
    return "\n".join(kept).strip()


class Transport:
    """Run local commands and SSH commands through a jump host."""

    def __init__(self, known_hosts: Path | None = None,
                 max_output_bytes: int = DEFAULT_MAX_OUTPUT):
        self.known_hosts = known_hosts
        self.max_output_bytes = max_output_bytes

    @staticmethod
    def _kill_tree(proc: subprocess.Popen, pgid: int | None = None) -> None:
        try:
            os.killpg(pgid or proc.pid, signal.SIGKILL)
        except OSError:
            try:
                proc.kill()
            except OSError:
                pass

    def _run_limited(
        self,
        argv: list[str],
        timeout: int,
        limit: int,
        binary: bool = False,
        cwd: Path | None = None,
        env: dict | None = None,
        input_bytes: bytes | None = None,
    ) -> CommandResult:
        """Run a process, keep at most ``limit`` bytes per stream, keep draining."""
        start = time.monotonic()
        try:
            proc = subprocess.Popen(
                argv,
                cwd=str(cwd) if cwd else None,
                env=env,
                stdin=(subprocess.PIPE if input_bytes is not None
                       else subprocess.DEVNULL),
                stdout=subprocess.PIPE,
                stderr=subprocess.PIPE,
                start_new_session=True,
            )
        except OSError as exc:
            return CommandResult(rc=127, err=str(exc),
                                 duration=round(time.monotonic() - start, 3),
                                 argv=argv)
        try:
            pgid = os.getpgid(proc.pid)
        except OSError:
            pgid = proc.pid
        writer = None
        if input_bytes is not None and proc.stdin is not None:
            def feed(data: bytes, stream) -> None:
                try:
                    stream.write(data)
                    stream.close()
                except (BrokenPipeError, OSError, ValueError):
                    pass
            writer = threading.Thread(
                target=feed, args=(input_bytes, proc.stdin), daemon=True)
            writer.start()
        buffers = [bytearray(), bytearray()]
        selector = selectors.DefaultSelector()
        selector.register(proc.stdout, selectors.EVENT_READ, 0)
        selector.register(proc.stderr, selectors.EVENT_READ, 1)
        deadline = start + timeout
        timed_out = False
        try:
            while selector.get_map():
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    timed_out = True
                    self._kill_tree(proc, pgid)
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        pass
                    break
                for key, _ in selector.select(min(remaining, 0.5)):
                    try:
                        chunk = os.read(key.fileobj.fileno(), 65536)
                    except OSError:
                        chunk = b""
                    if not chunk:
                        selector.unregister(key.fileobj)
                        continue
                    buffer = buffers[key.data]
                    if len(buffer) < limit:
                        buffer.extend(chunk[:limit - len(buffer)])
            if not timed_out:
                remaining = max(0.0, deadline - time.monotonic())
                try:
                    proc.wait(timeout=remaining)
                except subprocess.TimeoutExpired:
                    timed_out = True
                    self._kill_tree(proc, pgid)
                    try:
                        proc.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        pass
        finally:
            selector.close()
            for stream in (proc.stdout, proc.stderr):
                if stream:
                    stream.close()
            if writer is not None:
                writer.join(timeout=2)
                if writer.is_alive():
                    self._kill_tree(proc, pgid)
                    writer.join(timeout=2)
                if not writer.is_alive() and proc.stdin is not None and not proc.stdin.closed:
                    try:
                        proc.stdin.close()
                    except OSError:
                        pass
            elif proc.stdin is not None and not proc.stdin.closed:
                try:
                    proc.stdin.close()
                except OSError:
                    pass
        out = bytes(buffers[0])
        err = bytes(buffers[1])
        return CommandResult(
            rc=124 if timed_out else proc.returncode,
            out=(out if binary else out.decode("utf-8", "replace")),
            err=err.decode("utf-8", "replace"),
            duration=round(time.monotonic() - start, 3),
            timed_out=timed_out,
            argv=argv,
        )

    # -- local ---------------------------------------------------------
    def local(
        self,
        argv: list[str],
        timeout: int = 60,
        cwd: Path | None = None,
        env: dict | None = None,
        input_text: str | None = None,
        limit: int | None = None,
    ) -> CommandResult:
        return self._run_limited(
            argv, timeout, limit or self.max_output_bytes,
            cwd=cwd, env=env,
            input_bytes=(None if input_text is None
                         else input_text.encode("utf-8")),
        )

    # -- ssh -----------------------------------------------------------
    def ssh_argv(
        self,
        host: str,
        port: int,
        user: str,
        command: str,
        jump: str | None = None,
        key: str | None = None,
    ) -> list[str]:
        argv = [
            "ssh", "-T",
            "-p", str(port),
            "-o", "BatchMode=yes",
            "-o", "ConnectTimeout=10",
            "-o", "StrictHostKeyChecking=yes",
            "-o", "IdentitiesOnly=yes",
            "-o", "PreferredAuthentications=publickey",
            "-o", "ForwardAgent=no",
            "-o", "ForwardX11=no",
            "-o", "ClearAllForwardings=yes",
            "-o", "PermitLocalCommand=no",
            "-o", "LogLevel=ERROR",
        ]
        if self.known_hosts:
            argv += ["-o", f"UserKnownHostsFile={self.known_hosts}"]
        if jump:
            argv += ["-J", jump]
        if key:
            argv += ["-i", key]
        argv += [f"{user}@{host}", command]
        return argv

    def ssh(
        self,
        host: str,
        port: int,
        user: str,
        command: str,
        jump: str | None = None,
        key: str | None = None,
        timeout: int = 30,
        input_bytes: bytes | None = None,
        binary: bool = False,
        limit: int | None = None,
    ) -> CommandResult:
        argv = self.ssh_argv(host, port, user, command, jump=jump, key=key)
        if input_bytes is None:
            argv.insert(1, "-n")
        result = self._run_limited(
            argv, timeout, limit or self.max_output_bytes,
            binary=binary, input_bytes=input_bytes)
        result.err = clean_ssh_stderr(result.err)
        return result

    # -- host keys -----------------------------------------------------
    def host_key_fingerprints(
        self, host: str, port: int, known_hosts: Path | None = None
    ) -> list[str]:
        """Every distinct fingerprint pinned for this host:port."""
        known = known_hosts or self.known_hosts
        if not known or not Path(known).is_file():
            return []
        names = [f"[{host}]:{port}"]
        if port == 22:
            names.append(host)
        seen: list[str] = []
        for name in names:
            proc = subprocess.run(
                ["ssh-keygen", "-F", name, "-l", "-f", str(known)],
                capture_output=True,
                text=True,
                timeout=10,
            )
            for line in proc.stdout.splitlines():
                if line.startswith("#") or not line.strip():
                    continue
                parts = line.split()
                if parts and parts[-1].startswith("SHA256:"):
                    if parts[-1] not in seen:
                        seen.append(parts[-1])
        return seen

    def host_key_fingerprint(
        self, host: str, port: int, known_hosts: Path | None = None
    ) -> str | None:
        fingerprints = self.host_key_fingerprints(host, port, known_hosts)
        return fingerprints[0] if fingerprints else None


def parse_host_port(text: str, default_port: int) -> tuple[str, int]:
    """Parse ``host`` or ``host:port`` (with optional IPv6 brackets)."""
    text = (text or "").strip()
    if not text:
        return "", default_port
    if text.startswith("["):
        host, _, rest = text[1:].partition("]")
        port = rest.lstrip(":") or str(default_port)
        return host, int(port)
    if ":" in text:
        host, _, port = text.rpartition(":")
        if port.isdigit():
            return host, int(port)
    return text, default_port


def jump_spec(user: str, host: str, port: int) -> str:
    """Return an OpenSSH ``-J`` value with an explicit port."""
    host = (host or "").strip()
    if host.startswith("[") and host.endswith("]"):
        host = host[1:-1]
    if ":" in host:
        host = f"[{host}]"
    target = f"{host}:{port}" if port != 22 else host
    return f"{user}@{target}" if user else target


def quote_remote(path: str) -> str:
    """Quote one path for the remote POSIX shell (no local expansion)."""
    return shlex.quote(path)
