# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Car backend for the SCOURGE agent MCP server.

Default owner-local topology (configurable, never committed):

    desktop -> Pi tailscale:2222 (key auth)
            -> Pi usb0 10.55.0.1/24
            -> head unit 10.55.0.2:2224 (root user)

The car can also be reached directly or through any OpenSSH ``-J`` jump
spec (``SCOURGE_CAR_JUMP`` or ordered ``SCOURGE_CAR_SSH_ROUTES``).  On the
owner's Pi the port 22 Tailscale identity-auth path is deliberately not used.
The car's SSH stack is old: it has no sftp-server, so pulls use ``ssh cat``
and a tar stream rather than ``scp``.  It also has no ``timeout``; the SSH
subprocess deadline is therefore the only local guard.

Read-only commands are allowlisted.  Writes are prepared as an exact
operation, then redeemed with a short-lived single-use token; the agent must
ask the owner between ``prepare`` and ``apply``.
"""

from __future__ import annotations

import io
import json
import posixpath
import re
import shlex
import tarfile
import time
from pathlib import Path

from mcp_config import Config
from mcp_evidence import Evidence, ToolError
from mcp_safety import (
    ConfirmStore,
    SAFE_PATH,
    check_path,
    check_read_command,
    payload_digest,
    redact,
    redact_json,
    sha256_bytes,
    sha256_text,
)
from mcp_transport import (
    CommandResult,
    Transport,
    jump_spec,
    parse_host_port,
    quote_remote,
)

PACKAGE_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")
APP_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$")

class _BoundedBuffer(io.BytesIO):
    """A BytesIO that refuses to grow past a byte cap."""

    def __init__(self, limit: int):
        super().__init__()
        self.limit = limit

    def write(self, data) -> int:
        if self.tell() + len(data) > self.limit:
            raise ToolError(
                f"payload exceeds the {self.limit // (1024 * 1024)} MiB cap",
                "raise SCOURGE_MCP_MAX_PULL_MB or use a smaller path")
        return super().write(data)


class Car:
    """Read-only car control plus prepared, token-gated writes."""

    def __init__(self, config: Config, transport: Transport, evidence: Evidence):
        self.config = config
        self.transport = transport
        self.evidence = evidence
        self.confirm = ConfirmStore(ttl=120)
        self._pi_active: tuple[str, int] | None = None
        self._active_route: str | None = None
        self._active_route_known = False

    # -- endpoints -----------------------------------------------------
    def pi_endpoints(self) -> list[tuple[str, int]]:
        out: list[tuple[str, int]] = []
        if self.config.pi_host:
            out.append((self.config.pi_host, self.config.pi_port))
        fallback = parse_host_port(self.config.pi_fallback, self.config.pi_port)
        if fallback[0] and fallback not in out:
            out.append(fallback)
        return out

    @staticmethod
    def route_label(route: str | None) -> str:
        return "direct" if route is None else f"jump {route}"

    def routes(self) -> list[str | None]:
        routes = list(self.config.car_routes())
        if self._active_route_known and self._active_route in routes:
            routes.remove(self._active_route)
            routes.insert(0, self._active_route)
        return routes

    def _pi_route_specs(self) -> dict[str, tuple[str, int]]:
        mapping: dict[str, tuple[str, int]] = {}
        for host, port in self.pi_endpoints():
            spec = jump_spec(self.config.pi_user, host, port)
            mapping.setdefault(spec, (host, port))
        return mapping

    def _pi(self, command: str, timeout: int = 10,
            endpoints: list[tuple[str, int]] | None = None
            ) -> tuple[str, int, str]:
        errors = []
        targets = self.pi_endpoints() if endpoints is None else endpoints
        for host, port in targets:
            result = self.transport.ssh(
                host, port, self.config.pi_user, command, timeout=timeout)
            if result.ok:
                self._pi_active = (host, port)
                return host, port, result.out
            errors.append(
                f"{host}:{port}: {(result.err or result.out).strip()[-300:]}")
        raise ToolError(
            "Pi jumpbox unreachable: " + " | ".join(errors),
            "check the configured jump host and its car network/USB link",
        )

    @staticmethod
    def _ssh_connection_failed(result: CommandResult) -> bool:
        if result.rc != 255 or result.timed_out or result.out:
            return False
        low = (result.err or "").lower()
        return any(marker in low for marker in (
            "ssh: connect to host", "connection refused",
            "connection timed out", "operation timed out",
            "no route to host", "could not resolve hostname",
            "no such host", "network is unreachable",
            "kex_exchange_identification", "connection closed",
            "connection reset", "permission denied",
        ))

    def _car(
        self,
        command: str,
        timeout: int | None = None,
        input_bytes: bytes | None = None,
        binary: bool = False,
        limit: int | None = None,
        allow_failover: bool = True,
        routes: list[str | None] | None = None,
    ):
        self.verify_host_key(require=False)
        if not allow_failover and not self._active_route_known:
            probe = self._car(
                "printf '@@ROUTE_OK\\n'",
                timeout=min(15, timeout or self.config.ssh_timeout),
                allow_failover=True,
            )
            if not probe.ok:
                raise ToolError(
                    "cannot select a car SSH route: "
                    + (probe.err or probe.out).strip()[-1000:],
                    "check the configured route(s) and the car link",
                )
        candidates = list(routes) if routes is not None else self.routes()
        if not allow_failover:
            candidates = candidates[:1]
        errors = []
        for route in candidates:
            result = self.transport.ssh(
                self.config.car_host,
                self.config.car_port,
                self.config.car_user,
                command,
                jump=route,
                key=self.config.car_key or None,
                timeout=timeout or self.config.ssh_timeout,
                input_bytes=input_bytes,
                binary=binary,
                limit=limit,
            )
            if not allow_failover:
                if self._ssh_connection_failed(result):
                    detail = (result.err or "").strip()[-300:]
                    raise ToolError(
                        "car SSH connection failed on "
                        f"{self.route_label(route)}; refusing to retry a "
                        "state-changing command",
                        "check the route/car and prepare a fresh operation "
                        f"if state is unknown: {detail or 'ssh rc=255'}",
                    )
                self._active_route = route
                self._active_route_known = True
                return result
            if not self._ssh_connection_failed(result):
                self._active_route = route
                self._active_route_known = True
                return result
            detail = (result.err or "").strip()[-300:]
            errors.append(f"{self.route_label(route)}: {detail or 'ssh rc=255'}")
        raise ToolError(
            "car SSH unreachable on all configured routes: " + " | ".join(errors),
            "check the configured route(s) and the car link; run scourge_doctor",
        )

    def verify_host_key(self, require: bool = True) -> dict:
        expected = self.config.car_hostkey.strip()
        listed = self.transport.host_key_fingerprints(
            self.config.car_host, self.config.car_port, self.config.ssh_known_hosts)
        actual = listed[0] if listed else None
        if expected and len(listed) > 1:
            raise ToolError(
                "multiple host keys are pinned for the car: " + ", ".join(listed),
                "use a dedicated single-key known_hosts file so the pin names "
                "the key SSH actually negotiates",
            )
        if expected and actual != expected:
            raise ToolError(
                "car host key mismatch"
                + (f": expected {expected}, got {actual}" if actual else
                   f": no entry for {self.config.car_host}:{self.config.car_port}"),
                "do not delete known_hosts or disable checking; verify on the Pi",
            )
        if require and not expected:
            raise ToolError(
                "car writes require a pinned SCOURGE_CAR_HOSTKEY",
                "pin the SHA256 for SCOURGE_CAR_HOST:SCOURGE_CAR_PORT in "
                "known_hosts (ssh-keygen -F)",
            )
        return {"expected": expected or None, "actual": actual,
                "pinned": bool(expected and listed == [expected])}

    # -- preflight and status -----------------------------------------
    def _pi_preflight(self, endpoints: list[tuple[str, int]]) -> dict:
        host = self.config.car_host
        port = self.config.car_port
        command = (
            "echo @@HOST; hostname; "
            "echo @@USB; ip -br addr show usb0 2>/dev/null || true; "
            "echo @@UDC; cat /sys/class/udc/*/state 2>/dev/null || true; "
            "echo @@NEIGH; ip neigh show dev usb0 2>/dev/null || true; "
            f"echo @@PORT; timeout 2 bash -c '</dev/tcp/{host}/{port}' "
            "2>/dev/null && echo CAR_PORT_OPEN || echo CAR_PORT_CLOSED"
        )
        pi_host, pi_port, out = self._pi(
            command, timeout=20, endpoints=endpoints)
        sections: dict[str, str] = {}
        current = ""
        for line in out.splitlines():
            if line.startswith("@@"):
                current = line[2:].strip().lower()
                sections[current] = ""
            elif current:
                sections[current] += line + "\n"
        usb = sections.get("usb", "").strip()
        udc = sections.get("udc", "").strip()
        neigh = sections.get("neigh", "").strip()
        car_port_open = "CAR_PORT_OPEN" in sections.get("port", "")
        spec = jump_spec(self.config.pi_user, pi_host, pi_port)
        if car_port_open and spec in self.config.car_routes():
            self._active_route = spec
            self._active_route_known = True
        return {
            "route": "jump",
            "route_label": self.route_label(spec),
            "jump": spec,
            "pi": f"{pi_host}:{pi_port}",
            "hostname": sections.get("host", "").strip(),
            "usb0": usb,
            "usb0_up": " UP " in f" {usb} " or usb.split()[1:2] == ["UP"],
            "udc": udc,
            "udc_configured": "configured" in udc,
            "neighbor": neigh,
            "neighbor_reachable": "REACHABLE" in neigh,
            "car_port_open": car_port_open,
        }

    def _route_preflight(self, routes: list[str | None] | None = None) -> dict:
        probe = self._car(
            "printf '@@ROUTE_OK\\n'; hostname", timeout=20, routes=routes)
        if not probe.ok:
            raise ToolError(
                "car route probe failed: "
                + (probe.err or probe.out).strip()[-1000:],
                "check the configured SSH route and the car link",
            )
        lines = [line.strip() for line in probe.out.splitlines() if line.strip()]
        hostname = next((line for line in lines if line != "@@ROUTE_OK"), "")
        route = self._active_route if self._active_route_known else None
        return {
            "route": "direct" if route is None else "jump",
            "route_label": self.route_label(route),
            "jump": route,
            "pi": None,
            "hostname": hostname,
            "usb0": "",
            "usb0_up": None,
            "udc": "",
            "udc_configured": None,
            "neighbor": "",
            "neighbor_reachable": None,
            "car_port_open": True,
        }

    def preflight(self) -> dict:
        routes = self.routes()
        pi_routes = self._pi_route_specs()
        if routes and routes[0] in pi_routes:
            endpoints = [pi_routes[routes[0]]]
            for route in routes[1:]:
                endpoint = pi_routes.get(route)
                if endpoint and endpoint not in endpoints:
                    endpoints.append(endpoint)
            try:
                pre = self._pi_preflight(endpoints)
            except ToolError as pi_exc:
                try:
                    return self._route_preflight()
                except ToolError as route_exc:
                    raise ToolError(
                        f"{pi_exc}\n{route_exc}",
                        route_exc.hint,
                    ) from route_exc
            if pre["car_port_open"]:
                return pre
            remaining = [route for route in routes if route not in pi_routes]
            if remaining:
                try:
                    return self._route_preflight(remaining)
                except ToolError as route_exc:
                    pre["fallback_error"] = redact(str(route_exc))
            return pre
        return self._route_preflight()

    def _car_probe(self) -> dict:
        pkg = shlex.quote(self.config.car_pkg)
        command = f"""
printf '@@ID\\n'; id 2>&1
printf '@@UNAME\\n'; uname -a 2>&1
printf '@@VERSION\\n'; cat /etc/version.txt 2>/dev/null || true
printf '@@UPTIME\\n'; uptime 2>&1
printf '@@FAILED\\n'; systemctl --failed --no-pager 2>&1 | head -40
printf '@@DISK\\n'; df -Pk / /rw_data /log_data 2>&1
printf '@@MEM\\n'; free -m 2>&1
printf '@@PROCS\\n'; pidof AppHomeScreen AppLauncher 2>/dev/null
printf '@@PKGPATH\\n'; command -v scourge-pkg 2>/dev/null || echo {pkg}
"""
        result = self._car(command, timeout=30)
        if not result.ok:
            raise ToolError(
                f"car probe failed: {(result.err or result.out).strip()[-3000:]}",
                "wait 30-60 s after boot and retry; check the configured SSH route and the car link",
            )
        sections: dict[str, str] = {}
        current = ""
        for line in result.out.splitlines():
            if line.startswith("@@"):
                current = line[2:].strip().lower()
                sections[current] = ""
            elif current:
                sections[current] += line + "\n"
        return sections

    def status(self) -> dict:
        status: dict = {
            "ok": False,
            "writes_enabled": self.config.writes_enabled,
            "mode": self.config.car_mode,
        }
        try:
            status["hostkey"] = self.verify_host_key(require=False)
        except ToolError as exc:
            status["hostkey"] = {"error": redact(str(exc)),
                                 "hint": redact(exc.hint)}
        try:
            pre = self.preflight()
        except ToolError as exc:
            status["error"] = redact(str(exc))
            status["hint"] = redact(exc.hint)
            return status
        status["preflight"] = pre
        if not pre["car_port_open"]:
            status["error"] = "car SSH port is closed"
            return status
        try:
            sections = self._car_probe()
        except ToolError as exc:
            status["error"] = redact(str(exc))
            status["hint"] = redact(exc.hint)
            return status

        failed = []
        for line in sections.get("failed", "").splitlines():
            if "●" in line or "loaded" in line and "failed" in line:
                failed.append(line.strip("● ").strip())

        disks = {}
        for line in sections.get("disk", "").splitlines()[1:]:
            parts = line.split()
            if len(parts) >= 6 and parts[0].startswith("/dev/"):
                disks[parts[-1]] = {
                    "size_kb": int(parts[1]) if parts[1].isdigit() else None,
                    "used_kb": int(parts[2]) if parts[2].isdigit() else None,
                    "avail_kb": int(parts[3]) if parts[3].isdigit() else None,
                    "use_pct": parts[4],
                }
        rw = disks.get("/rw_data", {})
        rw_free_mb = (int(rw["avail_kb"] / 1024)
                      if rw.get("avail_kb") is not None else None)

        manager = self.pkg("self", timeout=20)
        package_count = None
        try:
            listing = self.pkg("list", timeout=20)
            if isinstance(listing.get("data"), list):
                package_count = len(listing["data"])
        except ToolError:
            pass

        def section(name: str) -> str:
            return redact(sections.get(name, "").strip())

        status.update({
            "ok": True,
            "route": pre.get("route_label") or pre.get("route"),
            "car": {
                "host": self.config.car_host,
                "port": self.config.car_port,
                "user": self.config.car_user,
                "route": pre.get("route_label") or pre.get("route"),
                "id": section("id"),
                "uname": section("uname"),
                "version": section("version"),
                "uptime": section("uptime"),
                "processes": section("procs"),
                "pkg_path": section("pkgpath"),
            },
            "failed_units": [redact(line) for line in failed],
            "disks": disks,
            "rw_free_mb": rw_free_mb,
            "disk_pressure": bool(rw_free_mb is not None
                                  and rw_free_mb < self.config.car_min_free_mb),
            "memory": section("mem"),
            "manager": manager.get("data") if manager.get("json") else manager.get("text"),
            "package_count": package_count,
        })
        return status

    # -- read-only tools ----------------------------------------------
    def exec_readonly(self, command: str, timeout: int = 30) -> dict:
        ok, reason = check_read_command(command)
        if not ok:
            raise ToolError(f"read-only policy rejected the command: {reason}")
        rewritten = []
        for token in shlex.split(command):
            if token.startswith("/"):
                rewritten.append(self._resolve_path(token))
            elif token.startswith("--") and "=" in token:
                key, value = token.split("=", 1)
                if value.startswith("/"):
                    value = self._resolve_path(value)
                rewritten.append(f"{key}={value}")
            elif token.startswith("-f") and len(token) > 2 and token[2:].startswith("/"):
                rewritten.append("-f" + self._resolve_path(token[2:]))
            else:
                rewritten.append(token)
        command = f"PATH={SAFE_PATH} {shlex.join(rewritten)}"
        result = self._car(command, timeout=timeout)
        limit = self.config.max_text_kb * 1024
        raw = result.out
        if len(raw.encode("utf-8", "replace")) > limit:
            raw = raw[-limit:]
        text = redact(raw)
        if not result.ok:
            detail = redact("\n".join(
                part for part in (result.out.strip(), result.err.strip()) if part))
            raise ToolError(
                f"car command failed (rc={result.rc}): {detail[-3000:] or '(no output)'}")
        return {"command": command, "output": text, "rc": result.rc}

    def _resolve_remote(self, path: str) -> str:
        result = self._car(
            f"readlink -f {quote_remote(path)} 2>/dev/null", timeout=15)
        lines = result.text(500).splitlines() if result.ok else []
        resolved = lines[-1].strip() if lines else ""
        if not resolved.startswith("/"):
            raise ToolError(f"cannot resolve {path}; refusing a symlink target")
        return resolved

    def _resolve_path(self, path: str) -> str:
        ok, reason = check_path(path)
        if not ok:
            raise ToolError(reason)
        resolved = self._resolve_remote(path)
        ok, reason = check_path(resolved)
        if not ok:
            raise ToolError(f"{path} resolves outside the allowlist: {reason}")
        return resolved

    def read(self, path: str, max_bytes: int = 0) -> dict:
        path = self._resolve_path(path)
        cap = max_bytes or self.config.max_text_kb * 1024
        cap = max(1, min(cap, self.config.max_text_kb * 1024))
        result = self._car(
            f"head -c {cap} {quote_remote(path)}", timeout=20, binary=True)
        if not result.ok:
            raise ToolError(f"car read failed: {redact(result.err)[-2000:]}")
        data = result.out if isinstance(result.out, bytes) else b""
        text = data.decode("utf-8", "replace")
        if "\x00" in text:
            import base64
            return {"path": path, "binary": True,
                    "base64": base64.b64encode(data).decode("ascii"),
                    "bytes": len(data), "redacted": False,
                    "warning": "binary output is not text-redacted"}
        return {"path": path, "binary": False, "text": redact(text),
                "bytes": len(data)}

    def list_dir(self, path: str) -> dict:
        path = self._resolve_path(path)
        result = self._car(f"ls -la {quote_remote(path)}", timeout=20)
        if not result.ok:
            raise ToolError(f"car list failed: {redact(result.err)[-2000:]}")
        return {"path": path, "listing": redact(result.text(self.config.max_text_kb * 1024))}

    def pull(self, path: str) -> dict:
        path = self._resolve_path(path)
        session = self.evidence.session("car", "pull")
        kind = self._car(
            f"test -d {quote_remote(path)} && echo DIR || echo FILE", timeout=15)
        if not kind.ok:
            raise ToolError(f"cannot stat {path}: {redact(kind.err)[-2000:]}")
        max_bytes = self.config.max_pull_mb * 1024 * 1024
        if "DIR" in kind.out:
            size_result = self._car(f"du -sk {quote_remote(path)} 2>/dev/null", timeout=30)
            try:
                size_kb = int(size_result.text(200).split()[0])
            except (ValueError, IndexError):
                raise ToolError("cannot determine directory size; refusing the pull")
            if size_kb * 1024 > max_bytes:
                raise ToolError(
                    f"directory is ~{size_kb // 1024} MiB, above the "
                    f"{self.config.max_pull_mb} MiB cap")
            parent = str(Path(path).parent)
            name = Path(path).name
            tar_result = self._car(
                f"tar -cf - -C {quote_remote(parent)} -- {quote_remote(name)}",
                timeout=90, binary=True, limit=max_bytes + 1024 * 1024)
            if not tar_result.ok:
                raise ToolError(
                    f"car tar failed: {redact(tar_result.err)[-2000:]}")
            data = tar_result.out if isinstance(tar_result.out, bytes) else b""
            if len(data) > max_bytes:
                raise ToolError(
                    f"directory exceeds the {self.config.max_pull_mb} MiB pull cap",
                    "pull a narrower path or raise SCOURGE_MCP_MAX_PULL_MB",
                )
            self._validate_pull_members(path, data)
            target = self.evidence.save_bytes(session, f"{name}.tar", data)
            try:
                version = self.status().get("car", {}).get("version")
            except ToolError:
                version = None
            self.evidence.save_json(session, "meta.json", {
                "target": "car", "path": path, "kind": "dir",
                "bytes": len(data), "sha256": sha256_bytes(data),
                "version": version,
            })
            return {"path": path, "kind": "dir", "evidence": str(session),
                    "tar": str(target), "bytes": len(data)}
        size_result = self._car(f"stat -c %s {quote_remote(path)} 2>/dev/null", timeout=15)
        try:
            size_bytes = int(size_result.text(200).split()[0])
        except (ValueError, IndexError):
            raise ToolError("cannot determine file size; refusing the pull")
        if size_bytes > max_bytes:
            raise ToolError(
                f"file is {size_bytes} bytes, above the "
                f"{self.config.max_pull_mb} MiB cap")
        data_result = self._car(
            f"cat {quote_remote(path)}", timeout=90, binary=True,
            limit=max_bytes + 1024 * 1024)
        if not data_result.ok:
            raise ToolError(f"car pull failed: {redact(data_result.err)[-2000:]}")
        data = data_result.out if isinstance(data_result.out, bytes) else b""
        if len(data) > max_bytes:
            raise ToolError(f"file exceeds the {self.config.max_pull_mb} MiB pull cap")
        target = self.evidence.save_bytes(session, Path(path).name, data)
        self.evidence.save_json(session, "meta.json", {
            "target": "car", "path": path, "kind": "file",
            "bytes": len(data), "sha256": sha256_bytes(data),
        })
        return {"path": path, "kind": "file", "evidence": str(session),
                "file": str(target), "bytes": len(data)}

    def screenshot(self, wait: int = 0) -> dict:
        shot_dir = self._mktemp_stage()
        quoted = quote_remote(shot_dir)
        remote = (
            f"cd {quoted} && "
            "XDG_RUNTIME_DIR=/var/run/user/root WAYLAND_DISPLAY=wayland-0 "
            f"/usr/libexec/weston-screenshooter; echo rc=$?; ls -l {quoted}"
        )
        deadline = time.time() + max(0, min(int(wait), 120))
        data = b""
        last_error = ""
        while True:
            result = self._car(
                remote, timeout=40, allow_failover=False)
            if not result.ok or "rc=0" not in result.out:
                last_error = redact(result.err or result.out)
            else:
                image = self._car(
                    f"cat {quoted}/wayland-screenshot.png",
                    timeout=40, binary=True)
                data = image.out if isinstance(image.out, bytes) else b""
                if data.startswith(b"\x89PNG") and len(data) >= 20_000:
                    break
            if time.time() >= deadline:
                break
            time.sleep(3)
        if not data.startswith(b"\x89PNG"):
            raise ToolError(
                f"car screenshot failed: {last_error[-2000:]}",
                "check AppHomeScreen/Weston and /usr/libexec/weston-screenshooter",
            )
        self._car(f"rm -rf {quoted}", timeout=15, allow_failover=False)
        session = self.evidence.session("car", "screenshot")
        target = self.evidence.save_bytes(session, "car-screen.png", data)
        blank = len(data) < 20_000
        self.evidence.save_json(session, "meta.json", {
            "target": "car", "kind": "screenshot", "bytes": len(data),
            "sha256": sha256_bytes(data), "blank_suspected": blank,
        })
        import base64
        return {"mimeType": "image/png",
                "data": base64.b64encode(data).decode("ascii"),
                "bytes": len(data), "evidence": str(target),
                "blank_suspected": blank,
                "warning": ("frame is small/uniform; the unit may be asleep, "
                            "dimmed or still booting" if blank else "")}

    def logs(self, source: str = "system", lines: int = 120, unit: str = "") -> dict:
        lines = max(1, min(int(lines), 500))
        if source == "system":
            command = f"journalctl -n {lines} --no-pager 2>&1"
        elif source == "dmesg":
            command = f"dmesg 2>&1 | tail -n {lines}"
        elif source == "scourged":
            command = f"journalctl -u scourged -n {lines} --no-pager 2>&1"
        elif source == "audit":
            return self.pkg("audit", limit=lines)
        elif source == "manager":
            return self.pkg("self")
        else:
            raise ToolError("source must be system, dmesg, scourged, audit or manager")
        result = self._car(command, timeout=45)
        if not result.ok and not result.out:
            raise ToolError(
                f"car logs failed: {redact(result.err)[-2000:]}")
        limit = self.config.max_text_kb * 1024
        raw = result.out
        if len(raw.encode("utf-8", "replace")) > limit:
            raw = raw[-limit:]
        return {"source": source, "ok": result.ok, "output": redact(raw)}

    def inventory(self, confirm: bool = False) -> dict:
        if not confirm:
            raise ToolError(
                "car_inventory requires explicit owner approval",
                "ask the owner, then call with confirm='CAR'",
            )
        script_path = self.config.repo_dir / "tools" / "car-assets" / "capture_inventory.sh"
        if not script_path.is_file():
            raise ToolError(f"inventory script not found: {script_path}")
        script = script_path.read_text(encoding="utf-8")
        result = self._car(
            "SCOURGE_CAR_CONFIRM=1 bash -s", timeout=120,
            input_bytes=script.encode("utf-8"))
        if not result.ok and not result.out:
            raise ToolError(f"car inventory failed: {redact(result.err)[-2000:]}")
        session = self.evidence.session("car", "inventory")
        target = self.evidence.save_text(session, "inventory.txt", redact(result.out))
        self.evidence.save_json(session, "meta.json", {
            "target": "car", "kind": "inventory",
            "bytes": len(result.out.encode("utf-8")),
            "rc": result.rc, "complete": result.rc == 0,
        })
        return {"evidence": str(target), "bytes": len(result.out.encode("utf-8")),
                "rc": result.rc, "complete": result.rc == 0}

    # -- package manager (read-only) ----------------------------------
    def _pkg_path(self) -> str:
        path = self.config.car_pkg.strip()
        if not path.startswith("/"):
            raise ToolError(
                "SCOURGE_CAR_PKG must be an absolute path",
                "do not resolve the manager through PATH",
            )
        return path

    def pkg(self, action: str, package: str = "", limit: int = 20,
            host: str = "", timeout: int = 30) -> dict:
        path = self._pkg_path()
        q = quote_remote(path)
        if action == "list":
            command = f"{q} list --json 2>&1"
        elif action in ("status", "verify"):
            if not PACKAGE_RE.match(package or ""):
                raise ToolError(f"invalid package id: {package!r}")
            command = f"{q} {action} {shlex.quote(package)} --json 2>&1"
        elif action == "audit":
            command = f"{q} audit --json --limit {max(1, min(int(limit), 500))} 2>&1"
        elif action == "self":
            command = f"{q} self status --json 2>&1"
        elif action == "registry":
            extra = f" --host {shlex.quote(host)}" if host else ""
            command = f"{q} registry{extra} --json 2>&1"
        else:
            raise ToolError(
                "action must be list, status, verify, audit, self or registry")
        result = self._car(command, timeout=timeout)
        text = result.out.strip()
        try:
            data = json.loads(text)
            return {"action": action, "json": True, "ok": result.ok,
                    "data": redact_json(data)}
        except json.JSONDecodeError:
            return {"action": action, "json": False, "ok": result.ok,
                    "text": redact(result.out + result.err)[-self.config.max_text_kb * 1024:]}

    # -- disk ----------------------------------------------------------
    def free_mb(self, path: str) -> int | None:
        result = self._car(f"df -Pk {quote_remote(path)} 2>/dev/null | tail -1", timeout=15)
        parts = result.text(500).split()
        if len(parts) >= 4 and parts[3].isdigit():
            return int(int(parts[3]) / 1024)
        return None

    # -- prepared writes ----------------------------------------------
    def _make_tar(self, paths: list[Path], contents: bool = False) -> bytes:
        limit = self.config.max_pull_mb * 1024 * 1024
        buffer = _BoundedBuffer(limit)
        with tarfile.open(fileobj=buffer, mode="w") as archive:
            for path in paths:
                if contents and path.is_dir():
                    for child in sorted(path.iterdir()):
                        archive.add(child, arcname=child.name, recursive=True)
                else:
                    archive.add(path, arcname=path.name, recursive=True)
        return buffer.getvalue()

    def _tar_members(self, data: bytes) -> list[str]:
        names = []
        with tarfile.open(fileobj=io.BytesIO(data), mode="r") as archive:
            for member in archive.getmembers():
                if (member.issym() or member.islnk() or member.isdev()
                        or member.isfifo()):
                    raise ToolError(
                        "symlink/hardlink/device members are not allowed in a car transfer")
                if member.name not in ("", "."):
                    names.append(member.name)
        return names

    def _mktemp_stage(self) -> str:
        """Create and verify a real private car /tmp stage directory."""
        result = self._car(
            "mktemp -d /tmp/scourge-mcp-XXXXXX", timeout=15,
            allow_failover=False)
        lines = [line.strip() for line in result.text(200).splitlines()
                 if line.strip()] if result.ok else []
        stage = lines[0] if len(lines) == 1 else ""
        if not re.fullmatch(r"/tmp/scourge-mcp-[A-Za-z0-9]{6,}", stage):
            raise ToolError("cannot create a private car stage directory")
        quoted = quote_remote(stage)
        check = self._car(
            f"test -d {quoted} && test ! -L {quoted} && "
            f"[ \"$(readlink -f {quoted})\" = {quoted} ] && echo STAGE_OK",
            timeout=15)
        if not check.ok or "STAGE_OK" not in check.out:
            raise ToolError(
                "car stage is not a real private directory; refusing",
                "mktemp returned a link, an alias or an unexpected path")
        self._check_destination_links(stage)
        return stage

    def _check_destination_links(self, dest: str) -> None:
        quoted = quote_remote(dest)
        # BusyBox find has no -quit; cap with head under pipefail so a failed
        # find is a stop, not an empty "clean" scan.  A SIGPIPE from a large
        # tree still counts as "links exist" because output is checked first.
        inner = f"find {quoted} -type l -print | head -n 1"
        result = self._car(
            f"if [ -e {quoted} ]; then "
            f"bash -o pipefail -c {shlex.quote(inner)}; fi",
            timeout=20)
        if result.out.strip():
            raise ToolError(
                "destination contains a symlink; refusing to extract through it")
        if not result.ok:
            raise ToolError(
                "cannot scan the destination for symlinks; refusing the write")

    def _validate_push_members(self, dest: str, members: list[str]) -> None:
        for member in members:
            normalized = posixpath.normpath(member)
            if normalized.startswith("/") or normalized == ".." or normalized.startswith("../"):
                raise ToolError(f"tar member escapes the destination: {member!r}")
            target = posixpath.normpath(posixpath.join(dest, normalized))
            ok, reason = check_path(target, write=True)
            if not ok:
                raise ToolError(f"tar member {member!r} -> {target}: {reason}")

    def _validate_pull_members(self, root: str, data: bytes) -> None:
        for member in self._tar_members(data):
            normalized = posixpath.normpath(member)
            if normalized.startswith("/") or normalized == ".." or normalized.startswith("../"):
                raise ToolError(f"tar member escapes the pull root: {member!r}")
            target = posixpath.normpath(posixpath.join(root, normalized))
            ok, reason = check_path(target)
            if not ok:
                raise ToolError(f"pull member {member!r} -> {target}: {reason}")

    def _remote_ok(self, command: str, timeout: int = 60) -> str:
        result = self._car(command, timeout=timeout, allow_failover=False)
        if not result.ok:
            raise ToolError(
                f"car write failed: {redact(result.err or result.out)[-3000:]}")
        return result.out

    def _stage_digest(self, stage: str) -> str:
        script = f"tar -cf - -C {quote_remote(stage)} . | sha256sum"
        result = self._car(
            f"bash -o pipefail -c {shlex.quote(script)}", timeout=60)
        if not result.ok:
            raise ToolError(
                f"cannot hash staged bundle: {redact(result.err or result.out)[-2000:]}")
        parts = result.text(200).split()
        if not parts:
            raise ToolError("cannot hash staged bundle: empty digest")
        return parts[0]

    @staticmethod
    def _bool_param(params: dict, key: str, default: bool = False) -> bool:
        value = params.get(key, default)
        if isinstance(value, bool):
            return value
        raise ToolError(f"{key} must be a JSON boolean")

    def _warning_values(self, plan_data: dict) -> tuple[list[list[str]], list[str]]:
        warnings = plan_data.get("warnings") if isinstance(plan_data, dict) else None
        if warnings is not None and not isinstance(warnings, list):
            raise ToolError("plan warnings are not a list; refusing the plan")
        if not isinstance(warnings, list):
            return [], []
        required: list[list[str]] = []
        all_values: list[str] = []
        for warning in warnings:
            if not isinstance(warning, dict):
                raise ToolError(
                    "plan warning is not a JSON object; refusing the plan",
                    "fix the package plan output before applying")
            code = str(warning.get("code") or "")
            wid = str(warning.get("id") or "")
            values = [v for v in (code, wid) if v]
            if not values:
                raise ToolError(
                    "plan warning has no code/id; refusing the plan",
                    "fix the package plan output before applying")
            all_values.extend(values)
            if warning.get("accept_required") or warning.get("severity") == "hard":
                required.append(values)
        return required, all_values

    def prepare(self, operation: str, params: dict) -> dict:
        if not self.config.writes_enabled:
            raise ToolError(
                "car writes are disabled",
                "set SCOURGE_CAR_MODE=apply (or recovery) for this session",
            )
        if not isinstance(params, dict):
            raise ToolError("params must be a JSON object")
        self.verify_host_key(require=True)
        self._purge_expired_stages()
        params = params or {}
        if operation == "push":
            local = [Path(p).expanduser() for p in params.get("local_paths") or []]
            if not local or not all(p.exists() for p in local):
                raise ToolError("push requires existing local_paths")
            dest = str(params.get("dest") or "").strip()
            ok, reason = check_path(dest, write=True)
            if not ok:
                raise ToolError(reason)
            dest = self._resolve_remote(dest)
            ok, reason = check_path(dest, write=True)
            if not ok:
                raise ToolError(f"destination resolves outside the write allowlist: {reason}")
            self._check_destination_links(dest)
            free = self.free_mb(dest)
            if free is None:
                parent = str(Path(dest).parent)
                if parent != dest:
                    free = self.free_mb(parent)
            tar = self._make_tar(local)
            if free is None:
                raise ToolError(
                    "cannot determine free space for the destination; refusing the write",
                    "verify df on the car and retry",
                )
            if free < self.config.car_min_free_mb:
                raise ToolError(
                    f"destination has only {free} MiB free; "
                    f"minimum is {self.config.car_min_free_mb} MiB",
                    "use /tmp or /log_data, or free space first",
                )
            members = self._tar_members(tar)
            self._validate_push_members(dest, members)
            top = sorted({m.split("/", 1)[0] for m in members if m})
            payload = {"operation": "push", "dest": dest, "tar": tar,
                       "members": top,
                       "label_smack": self._bool_param(params, "label_smack", True),
                       "bytes": len(tar)}
            sources = ", ".join(str(p) for p in local)
            summary = (
                f"push [{sources}] -> {dest}; members={top}; bytes={len(tar)} "
                f"sha256={sha256_bytes(tar)[:16]} "
                f"label_smack={payload['label_smack']}; free={free} MiB")
            return self._prepare_token(operation, payload, summary)
        if operation == "app_restart":
            app = str(params.get("app") or "AppHomeScreen")
            if not APP_RE.match(app):
                raise ToolError(f"invalid app name: {app!r}")
            if app not in self.config.car_apps:
                raise ToolError(
                    f"{app} is not in the allowed car apps: "
                    + ", ".join(self.config.car_apps),
                    "set SCOURGE_CAR_APPS only for apps you intend to restart",
                )
            pid = self._car(f"pidof {shlex.quote(app)} 2>/dev/null", timeout=15)
            pid_text = pid.text(200)
            if not pid_text:
                raise ToolError(f"{app} is not running; refusing a blind restart")
            payload = {"operation": "app_restart", "app": app, "pid": pid_text}
            return self._prepare_token(
                operation, payload,
                f"restart {app} (pid {pid_text}; TERM, supervisor restarts)")
        if operation == "pkg_apply":
            allow_unsigned = self._bool_param(params, "allow_unsigned", False)
            confirm_h1 = self._bool_param(params, "confirm_h1", False)
            raw_bundle = str(params.get("bundle") or "").strip()
            if not raw_bundle or raw_bundle in (".", "..", "/"):
                raise ToolError("bundle must be an explicit bundle directory")
            if not Path(raw_bundle).is_absolute():
                raise ToolError("bundle path must be absolute")
            bundle = Path(raw_bundle).expanduser().resolve()
            if bundle in (Path("/"), Path("/home"), Path("/root"), Path.home()):
                raise ToolError("bundle must be a specific package directory")
            if not bundle.is_dir():
                raise ToolError(f"bundle is not a directory: {bundle}")
            allowed_bundle = (
                self.config.bundle_dir.resolve(),
                (self.config.repo_dir / "work").resolve(),
                Path("/tmp"),
            )
            if not any(bundle == root or root in bundle.parents
                       for root in allowed_bundle):
                raise ToolError(
                    "bundle must be under the configured bundle dir, work/ or /tmp",
                    "set SCOURGE_CAR_BUNDLE_DIR for another staging root")
            rw_free = self.free_mb("/rw_data")
            if rw_free is None:
                raise ToolError(
                    "cannot determine /rw_data free space; refusing package write",
                    "verify df on the car and retry",
                )
            if rw_free < self.config.car_min_free_mb:
                raise ToolError(
                    f"/rw_data has only {rw_free} MiB free; "
                    f"minimum is {self.config.car_min_free_mb} MiB",
                    "clean up /rw_data before applying a package",
                )
            tar_data = self._make_tar([bundle], contents=True)
            # Validate the bundle before mktemp: a bad member must not leave a
            # car /tmp stage behind, and an unexpected mktemp answer must never
            # reach a cleanup rm.
            bundle_members = self._tar_members(tar_data)
            stage = self._mktemp_stage()
            try:
                self._validate_push_members(stage, bundle_members)
            except ToolError:
                self._remove_stage(stage)
                raise
            result = self._car(
                f"tar -xf - -C {quote_remote(stage)}",
                timeout=120, input_bytes=tar_data, allow_failover=False)
            if not result.ok:
                self._remove_stage(stage)
                raise ToolError(
                    f"staging bundle failed: {redact(result.err or result.out)[-3000:]}")
            plan_result = self._car(
                f"{quote_remote(self._pkg_path())} plan {quote_remote(stage)} --json"
                + (" --allow-unsigned" if allow_unsigned else ""),
                timeout=90, allow_failover=False)
            if not plan_result.ok:
                self._remove_stage(stage)
                raise ToolError(
                    f"package plan failed: {redact(plan_result.err or plan_result.out)[-3000:]}")
            try:
                plan_data = json.loads(plan_result.out.strip())
            except json.JSONDecodeError:
                plan_data = {"raw": plan_result.out.strip()}
            if isinstance(plan_data, dict) and plan_data.get("ok") is False:
                self._remove_stage(stage)
                raise ToolError(
                    "package plan reports a blocker: "
                    + json.dumps(redact_json(plan_data), sort_keys=True)[-3000:])
            plan_consent = plan_data.get("consent_fp") if isinstance(plan_data, dict) else None
            if (not isinstance(plan_consent, str)
                    or not re.fullmatch(r"[0-9a-f]{64}", plan_consent)):
                self._remove_stage(stage)
                raise ToolError(
                    "package plan did not return a 64-hex consent fingerprint; "
                    "refusing an unbound apply",
                    "use a manager that reports plan_id/consent_fp (docs/25)",
                )
            supplied_consent = str(params.get("consent_fp") or "")
            if supplied_consent and supplied_consent != plan_consent:
                self._remove_stage(stage)
                raise ToolError("supplied consent_fp does not match the prepared plan")
            accepts = params.get("accept_warnings") or []
            if not isinstance(accepts, list) or not all(isinstance(w, str) for w in accepts):
                self._remove_stage(stage)
                raise ToolError("accept_warnings must be an array of strings")
            try:
                required, all_warning_values = self._warning_values(plan_data)
            except ToolError:
                self._remove_stage(stage)
                raise
            warnings = plan_data.get("warnings") if isinstance(plan_data, dict) else []
            needs_h1 = any(
                isinstance(w, dict) and w.get("h1")
                for w in (warnings or [])
            )
            if needs_h1 and not confirm_h1:
                self._remove_stage(stage)
                raise ToolError(
                    "plan requires the H1 typed confirmation; prepare again with confirm_h1=true")
            unknown = [w for w in accepts if w not in all_warning_values]
            if unknown:
                self._remove_stage(stage)
                raise ToolError(
                    "unknown warning acceptance(s): " + ", ".join(unknown),
                    "use only codes/ids printed in the plan warnings",
                )
            missing = [w for w in required if not any(v in accepts for v in w)]
            if missing:
                self._remove_stage(stage)
                raise ToolError(
                    "plan requires explicit acceptance of: "
                    + ", ".join(w[0] for w in missing),
                    "inspect the plan warnings and prepare again with accept_warnings",
                )
            try:
                stage_sha256 = self._stage_digest(stage)
            except ToolError:
                self._remove_stage(stage)
                raise
            payload = {
                "operation": "pkg_apply", "stage": stage, "tar": tar_data,
                "stage_sha256": stage_sha256,
                "plan_id": str(plan_data.get("plan_id") or ""),
                "plan_consent_fp": plan_consent,
                "allow_unsigned": allow_unsigned,
                "accept_warnings": accepts,
                "confirm_h1": confirm_h1,
                "plan": plan_data, "rw_free_mb": rw_free,
            }
            summary = (f"apply bundle {bundle} from {stage}; "
                       f"plan={payload['plan_id']} consent={plan_consent[:12]}…; "
                       f"allow_unsigned={payload['allow_unsigned']} "
                       f"confirm_h1={payload['confirm_h1']}; "
                       f"/rw_data free={rw_free} MiB; accepted warnings="
                       f"{len(payload['accept_warnings'])}")
            return self._prepare_token(
                operation, payload, summary, plan=plan_data,
                car_writes=[
                    f"stage {stage} on car /tmp (tmpfs, private); "
                    "removed after a successful apply, on expiry, or kept for "
                    "recovery after a failed apply",
                ])
        if operation in ("pkg_healthcheck", "pkg_recover", "pkg_rollback"):
            if not self.config.recovery_enabled and operation != "pkg_healthcheck":
                raise ToolError(
                    f"{operation} requires SCOURGE_CAR_MODE=recovery")
            free = self.free_mb("/rw_data")
            if free is None:
                raise ToolError(
                    "cannot determine /rw_data free space; refusing recovery write")
            if free < self.config.car_min_free_mb:
                raise ToolError(
                    f"/rw_data has only {free} MiB free; refusing recovery write")
            payload = {"operation": operation, "reason": str(params.get("reason") or "")}
            return self._prepare_token(
                operation, payload, f"{operation}: {payload['reason'] or 'no reason'}")
        raise ToolError(
            "operation must be push, app_restart, pkg_apply, pkg_healthcheck, "
            "pkg_recover or pkg_rollback")

    def _remove_stage(self, stage: str) -> None:
        if not re.fullmatch(r"/tmp/scourge-mcp-[A-Za-z0-9]{6,}", stage):
            return
        try:
            self._car(
                f"rm -rf {quote_remote(stage)}", timeout=15,
                allow_failover=False)
        except ToolError:
            pass

    def _purge_expired_stages(self) -> None:
        """Remove car /tmp stages left by prepare calls that were never applied."""
        for item in self.confirm.purge_expired():
            stage = (item.payload or {}).get("stage")
            if isinstance(stage, str) and stage.startswith("/tmp/scourge-mcp-"):
                self._remove_stage(stage)

    def _prepare_token(self, operation: str, payload: dict,
                       summary: str, plan: dict | None = None,
                       car_writes: list[str] | None = None) -> dict:
        item = self.confirm.prepare(operation, payload, summary)
        self.evidence.audit({
            "event": "car.prepare", "operation": operation,
            "token_fp": sha256_text(item.token)[:12], "summary": summary,
            "payload_sha256": payload_digest(
                {k: v for k, v in payload.items() if k != "tar"}),
        })
        out = {
            "ok": True,
            "operation": operation,
            "confirm_token": item.token,
            "expires_in": int(item.expires - time.time()),
            "summary": summary,
            "warnings": ("show this summary to the owner and get explicit approval "
                         "before calling car_apply"),
        }
        if plan is not None:
            out["plan"] = redact_json(plan)
        if car_writes:
            out["car_writes"] = car_writes
        return out

    def apply(self, token: str) -> dict:
        token_fp = sha256_text(token)[:12]
        if not self.config.writes_enabled:
            self.evidence.audit({
                "event": "car.apply.denied", "reason": "writes disabled",
                "token_fp": token_fp})
            raise ToolError("car writes are disabled")
        try:
            item = self.confirm.redeem(token)
        except ValueError as exc:
            self.evidence.audit({
                "event": "car.apply.denied", "reason": redact(str(exc)),
                "token_fp": token_fp})
            raise ToolError(str(exc))
        self.evidence.audit({
            "event": "car.apply", "operation": item.operation,
            "token_fp": token_fp, "summary": item.summary,
        })
        try:
            result = self._execute(item)
        except Exception as exc:
            self.evidence.audit({
                "event": "car.apply.result", "operation": item.operation,
                "ok": False, "error": redact(str(exc))[:500],
            })
            raise
        finally:
            self.confirm.discard(token)
        self.evidence.audit({
            "event": "car.apply.result", "operation": item.operation,
            "ok": result.get("ok", False),
        })
        return result

    def _execute(self, item) -> dict:
        payload = item.payload
        op = payload["operation"]
        if op == "push":
            dest = payload["dest"]
            if self._resolve_remote(dest) != dest:
                raise ToolError(
                    "push destination changed after preparation; refusing",
                    "prepare again and re-approve the destination")
            self._check_destination_links(dest)
            command = (
                f"mkdir -p {quote_remote(dest)} && "
                f"tar -xf - -C {quote_remote(dest)}")
            if payload.get("label_smack") and payload.get("members"):
                targets = " ".join(
                    quote_remote(posixpath.join(dest, member))
                    for member in payload["members"])
                command += f" && chsmack -r -a _ {targets}"
            result = self._car(
                command, timeout=180, input_bytes=payload["tar"],
                allow_failover=False)
            if not result.ok:
                raise ToolError(
                    f"push failed: {redact(result.err or result.out)[-3000:]}")
            listing = self.list_dir(dest) if check_path(dest)[0] else {"listing": "ok"}
            return {"ok": True, "operation": op, "dest": dest,
                    "bytes": payload["bytes"], "listing": listing.get("listing", "")}
        if op == "app_restart":
            app = payload["app"]
            before = self._car(f"pidof {shlex.quote(app)} 2>/dev/null", timeout=15)
            if not before.text(200):
                raise ToolError(f"{app} is not running; refusing a blind restart")
            self._remote_ok(f"kill -TERM $(pidof {shlex.quote(app)}) 2>/dev/null || true",
                            timeout=20)
            time.sleep(2)
            check = self._car(f"pidof {shlex.quote(app)} 2>/dev/null", timeout=15)
            if not check.text(200):
                raise ToolError(f"{app} did not come back after TERM")
            session = self.evidence.session("car", "app_restart")
            shot = None
            try:
                shot = self.screenshot()
                self.evidence.save_bytes(
                    session, "after-restart.png",
                    __import__("base64").b64decode(shot["data"]))
            except ToolError:
                pass
            self.evidence.save_json(session, "meta.json", {
                "target": "car", "kind": "app_restart", "app": app,
                "pid_before": before.text(200), "pid_after": check.text(200),
                "screenshot": bool(shot),
            })
            return {"ok": True, "operation": op, "app": app,
                    "pid": check.text(200), "screenshot": bool(shot),
                    "evidence": str(session)}
        if op == "pkg_apply":
            stage = payload["stage"]
            current = self._stage_digest(stage)
            if current != payload.get("stage_sha256"):
                raise ToolError(
                    "staged bundle changed after preparation; refusing to apply",
                    "prepare again and re-approve the new plan")
            pkg = self._pkg_path()
            flags = ["--approve", "--consent-fp", payload["plan_consent_fp"]]
            if payload.get("allow_unsigned"):
                flags.append("--allow-unsigned")
            for warning in payload.get("accept_warnings") or []:
                flags += ["--accept-warning", str(warning)]
            if payload.get("confirm_h1"):
                flags.append("--confirm-h1")
            result = self._car(
                f"{quote_remote(pkg)} apply {quote_remote(stage)} "
                + " ".join(shlex.quote(flag) for flag in flags),
                timeout=300, allow_failover=False)
            if not result.ok:
                if result.timed_out:
                    raise ToolError(
                        "package apply timed out; the stage is retained for recovery",
                        f"stage: {stage}")
                journal = self.logs("scourged", 100)
                raise ToolError(
                    "package apply failed; the stage is retained for recovery: "
                    + redact(result.err or result.out)[-3000:]
                    + "\n" + journal.get("output", "")[-3000:]
                    + f"\nstage: {stage}")
            self._remove_stage(stage)
            try:
                post = self.pkg("self", timeout=30)
            except ToolError as exc:
                post = {"json": False, "ok": False,
                        "text": redact(str(exc))[-1000:]}
            return {"ok": True, "operation": op,
                    "output": redact(result.out)[-6000:],
                    "self_status": post.get("data") if post.get("json") else post}
        if op == "pkg_healthcheck":
            result = self._remote_ok(
                f"{quote_remote(self._pkg_path())} self healthcheck", timeout=120)
            return {"ok": True, "operation": op, "output": redact(result)[-4000:],
                    "self_status": self.pkg("self", timeout=30)}
        if op == "pkg_recover":
            result = self._remote_ok(
                f"{quote_remote(self._pkg_path())} recover", timeout=180)
            return {"ok": True, "operation": op, "output": redact(result)[-4000:],
                    "self_status": self.pkg("self", timeout=30)}
        if op == "pkg_rollback":
            result = self._remote_ok(
                f"{quote_remote(self._pkg_path())} self rollback --approve",
                timeout=180)
            return {"ok": True, "operation": op, "output": redact(result)[-4000:],
                    "self_status": self.pkg("self", timeout=30)}
        raise ToolError(f"unknown prepared operation: {op}")
