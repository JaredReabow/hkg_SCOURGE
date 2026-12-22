# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Configuration for the SCOURGE agent MCP server.

The server is configured from a local, gitignored ``config/mcp.local.env``
file (``*.local.env`` is ignored by the repository).  Values can also be
supplied through the environment; the file is read first and the environment
wins where both are set.  No credentials belong in this file: SSH keys stay in
the agent/known_hosts, and the car profile stays in the stock-init checkout.
"""

from __future__ import annotations

import os
import re
from dataclasses import dataclass, field
from pathlib import Path

from mcp_transport import jump_spec, parse_host_port

REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_CONFIG = REPO_ROOT / "config" / "mcp.local.env"

_TRUE = {"1", "true", "yes", "on"}
_FALSE = {"0", "false", "no", "off"}
_ENV_LINE = re.compile(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.*)$")
_JUMP_RE = re.compile(r"^[A-Za-z0-9._@:,\[\]%-]+$")


class ConfigError(RuntimeError):
    """Raised when the local MCP configuration is unusable."""


def _unquote(value: str) -> str:
    value = value.strip()
    if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
        return value[1:-1]
    # Strip an unquoted trailing comment only when it is clearly separated.
    if " #" in value:
        value = value.split(" #", 1)[0].rstrip()
    return value


def _expand(value: str) -> str:
    return os.path.expanduser(os.path.expandvars(value))


def parse_env_file(path: Path) -> dict[str, str]:
    """Parse a small shell-style KEY=VALUE file without running it."""
    values: dict[str, str] = {}
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ConfigError(f"cannot read {path}: {exc}") from exc
    for line in text.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        match = _ENV_LINE.match(line)
        if not match:
            continue
        values[match.group(1)] = _unquote(match.group(2))
    return values


def _as_int(values: dict[str, str], key: str, default: int, low: int, high: int) -> int:
    raw = values.get(key, "").strip()
    if not raw:
        return default
    try:
        number = int(raw)
    except ValueError as exc:
        raise ConfigError(f"{key} must be an integer, got {raw!r}") from exc
    if not low <= number <= high:
        raise ConfigError(f"{key} must be between {low} and {high}, got {number}")
    return number


def _as_bool(values: dict[str, str], key: str, default: bool) -> bool:
    raw = values.get(key, "").strip().lower()
    if not raw:
        return default
    if raw in _TRUE:
        return True
    if raw in _FALSE:
        return False
    raise ConfigError(f"{key} must be a boolean, got {raw!r}")


def _jump_spec(value: str, label: str) -> str:
    """Validate one OpenSSH ``-J`` jump spec (optionally comma-chained)."""
    spec = value.strip()
    if not spec:
        return ""
    if not _JUMP_RE.fullmatch(spec):
        raise ConfigError(f"{label} contains unsupported characters")
    for hop in spec.split(","):
        if not hop or hop.startswith("-") or "@-" in hop:
            raise ConfigError(f"{label} has an invalid jump hop: {hop!r}")
    return spec


def _car_routes(
    raw_routes: str,
    car_jump: str,
    pi_host: str,
    pi_port: int,
    pi_user: str,
    pi_fallback: str,
) -> tuple[str | None, ...]:
    """Resolve ordered car SSH routes: None is direct, a string is ``-J``."""
    if raw_routes.strip():
        routes: list[str | None] = []
        for token in raw_routes.split(";"):
            token = token.strip()
            if not token:
                continue
            route: str | None = None if token.lower() == "direct" else _jump_spec(
                token, "SCOURGE_CAR_SSH_ROUTES")
            if route not in routes:
                routes.append(route)
        if not routes:
            raise ConfigError(
                "SCOURGE_CAR_SSH_ROUTES must name at least one route")
        return tuple(routes)
    if car_jump:
        return (_jump_spec(car_jump, "SCOURGE_CAR_JUMP"),)
    if pi_host:
        routes = [_jump_spec(
            jump_spec(pi_user, pi_host, pi_port), "SCOURGE_PI_HOST")]
        fallback_host, fallback_port = parse_host_port(pi_fallback, pi_port)
        if fallback_host:
            fallback = _jump_spec(
                jump_spec(pi_user, fallback_host, fallback_port),
                "SCOURGE_PI_FALLBACK")
            if fallback not in routes:
                routes.append(fallback)
        return tuple(routes)
    return (None,)


@dataclass
class Config:
    """Resolved local configuration."""

    path: Path | None = None
    exists: bool = False
    raw: dict[str, str] = field(default_factory=dict)

    repo_dir: Path = REPO_ROOT
    bench_dir: Path = Path.home() / "gen5w-vm-bench"
    controller: Path = Path("/usr/local/sbin/gen5w-vm-ctl")

    pi_host: str = ""
    pi_port: int = 2222
    pi_user: str = ""
    pi_fallback: str = "127.0.0.1:2222"
    car_jump: str = ""
    car_ssh_routes: tuple[str | None, ...] = ()

    car_host: str = "10.55.0.2"
    car_port: int = 2224
    car_user: str = "wifi1b"
    car_hostkey: str = ""
    car_key: str = ""
    car_pkg: str = "/app/share/scourge/bin/scourge-pkg"
    car_apps: tuple[str, ...] = ("AppHomeScreen",)
    car_mode: str = "read-only"
    car_min_free_mb: int = 256
    bundle_dir: Path = Path.home() / "ioniq" / "bundles"

    evidence_dir: Path = Path.home() / "ioniq" / "evidence"
    max_pull_mb: int = 64
    max_text_kb: int = 256

    ssh_known_hosts: Path = Path.home() / ".ssh" / "known_hosts"
    ssh_timeout: int = 30

    @property
    def writes_enabled(self) -> bool:
        return self.car_mode in ("apply", "recovery")

    @property
    def recovery_enabled(self) -> bool:
        return self.car_mode == "recovery"

    def car_routes(self) -> tuple[str | None, ...]:
        """Ordered SSH routes; None is direct, a string is an OpenSSH ``-J``."""
        if self.car_ssh_routes:
            return self.car_ssh_routes
        if self.car_jump:
            return (_jump_spec(self.car_jump, "SCOURGE_CAR_JUMP"),)
        if self.pi_host:
            routes: list[str | None] = [_jump_spec(
                jump_spec(self.pi_user, self.pi_host, self.pi_port),
                "SCOURGE_PI_HOST")]
            fallback_host, fallback_port = parse_host_port(
                self.pi_fallback, self.pi_port)
            if fallback_host:
                fallback = _jump_spec(
                    jump_spec(self.pi_user, fallback_host, fallback_port),
                    "SCOURGE_PI_FALLBACK")
                if fallback not in routes:
                    routes.append(fallback)
            return tuple(routes)
        return (None,)

    def public(self) -> dict:
        """Configuration safe to show in a tool result (no key material)."""
        return {
            "config_path": str(self.path) if self.path else None,
            "config_exists": self.exists,
            "repo_dir": str(self.repo_dir),
            "bench_dir": str(self.bench_dir),
            "controller": str(self.controller),
            "pi_host": self.pi_host or None,
            "pi_port": self.pi_port,
            "pi_user": self.pi_user or None,
            "pi_fallback": self.pi_fallback or None,
            "car_jump": self.car_jump or None,
            "car_ssh_routes": [
                "direct" if route is None else route
                for route in self.car_routes()
            ],
            "car_host": self.car_host,
            "car_port": self.car_port,
            "car_user": self.car_user,
            "car_hostkey": self.car_hostkey or None,
            "car_pkg": self.car_pkg,
            "car_apps": list(self.car_apps),
            "car_mode": self.car_mode,
            "writes_enabled": self.writes_enabled,
            "recovery_enabled": self.recovery_enabled,
            "evidence_dir": str(self.evidence_dir),
            "max_pull_mb": self.max_pull_mb,
            "max_text_kb": self.max_text_kb,
        }


def load_config(path: str | Path | None = None, environ: dict | None = None) -> Config:
    """Load and validate the local MCP configuration.

    ``SCOURGE_MCP_CONFIG`` selects the file.  Environment variables override
    file values.  The server remains usable with an empty configuration for
    read-only VM work; car tools use a direct SSH route unless a Pi or jump
    host is configured.
    """
    env = dict(os.environ if environ is None else environ)
    selected = path or env.get("SCOURGE_MCP_CONFIG") or DEFAULT_CONFIG
    config_path = Path(_expand(str(selected))).resolve()
    values: dict[str, str] = {}
    exists = config_path.is_file()
    if exists:
        values.update(parse_env_file(config_path))

    # Environment wins over the file.
    for key, value in env.items():
        if key.startswith("SCOURGE_"):
            values[key] = value

    def value(key: str, default: str = "") -> str:
        return values.get(key, default).strip()

    car_mode = value("SCOURGE_CAR_MODE", "read-only") or "read-only"
    if car_mode not in ("read-only", "apply", "recovery"):
        raise ConfigError(
            "SCOURGE_CAR_MODE must be read-only, apply or recovery; "
            f"got {car_mode!r}"
        )

    pi_host = value("SCOURGE_PI_HOST")
    pi_port = _as_int(values, "SCOURGE_PI_PORT", 2222, 1, 65535)
    pi_user = value("SCOURGE_PI_USER")
    pi_fallback = value("SCOURGE_PI_FALLBACK", "127.0.0.1:2222")
    car_jump = _jump_spec(value("SCOURGE_CAR_JUMP"), "SCOURGE_CAR_JUMP")
    car_ssh_routes = _car_routes(
        value("SCOURGE_CAR_SSH_ROUTES"), car_jump,
        pi_host, pi_port, pi_user, pi_fallback)

    config = Config(
        path=config_path,
        exists=exists,
        raw=values,
        repo_dir=Path(_expand(value("SCOURGE_REPO_DIR", str(REPO_ROOT)))).resolve(),
        bench_dir=Path(_expand(value("SCOURGE_BENCH_DIR", "~/gen5w-vm-bench"))).resolve(),
        controller=Path(_expand(value(
            "SCOURGE_VM_CONTROLLER", "/usr/local/sbin/gen5w-vm-ctl"))),
        pi_host=pi_host,
        pi_port=pi_port,
        pi_user=pi_user,
        pi_fallback=pi_fallback,
        car_jump=car_jump,
        car_ssh_routes=car_ssh_routes,
        car_host=value("SCOURGE_CAR_HOST", "10.55.0.2") or "10.55.0.2",
        car_port=_as_int(values, "SCOURGE_CAR_PORT", 2224, 1, 65535),
        car_user=value("SCOURGE_CAR_USER", "wifi1b") or "wifi1b",
        car_hostkey=value("SCOURGE_CAR_HOSTKEY"),
        car_key=_expand(value("SCOURGE_CAR_KEY")),
        car_pkg=value(
            "SCOURGE_CAR_PKG", "/app/share/scourge/bin/scourge-pkg")
        or "/app/share/scourge/bin/scourge-pkg",
        car_apps=tuple(
            part.strip()
            for part in value("SCOURGE_CAR_APPS", "AppHomeScreen").split(",")
            if part.strip()
        ),
        car_mode=car_mode,
        car_min_free_mb=_as_int(
            values, "SCOURGE_CAR_MIN_FREE_MB", 256, 0, 65536),
        bundle_dir=Path(_expand(value(
            "SCOURGE_CAR_BUNDLE_DIR", "~/ioniq/bundles"))).resolve(),
        evidence_dir=Path(_expand(value(
            "SCOURGE_EVIDENCE_DIR", "~/ioniq/evidence"))).resolve(),
        max_pull_mb=_as_int(values, "SCOURGE_MCP_MAX_PULL_MB", 64, 1, 4096),
        max_text_kb=_as_int(values, "SCOURGE_MCP_MAX_TEXT_KB", 256, 4, 8192),
        ssh_known_hosts=Path(_expand(value(
            "SCOURGE_SSH_KNOWN_HOSTS", "~/.ssh/known_hosts"))).resolve(),
        ssh_timeout=_as_int(values, "SCOURGE_SSH_TIMEOUT", 30, 5, 300),
    )
    if not re.fullmatch(r"[A-Za-z0-9.:][A-Za-z0-9.:_-]*", config.car_host):
        raise ConfigError("SCOURGE_CAR_HOST contains unsupported characters")
    for label, user in (("SCOURGE_PI_USER", config.pi_user),
                        ("SCOURGE_CAR_USER", config.car_user)):
        if user and not re.fullmatch(r"[A-Za-z0-9._][A-Za-z0-9._-]*", user):
            raise ConfigError(f"{label} contains unsupported characters")
    if config.pi_host and not re.fullmatch(
            r"[A-Za-z0-9.:][A-Za-z0-9.:_-]*", config.pi_host):
        raise ConfigError("SCOURGE_PI_HOST contains unsupported characters")
    if config.car_key and not config.car_key.startswith("/"):
        raise ConfigError("SCOURGE_CAR_KEY must be an absolute path")
    evidence = config.evidence_dir.resolve()
    if evidence == config.repo_dir or config.repo_dir in evidence.parents:
        raise ConfigError(
            "SCOURGE_EVIDENCE_DIR must be outside the repository checkout")
    return config
