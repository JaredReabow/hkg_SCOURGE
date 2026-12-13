# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Safety policy for the SCOURGE agent MCP server.

The car is a live root system.  The MCP therefore has three layers:

* read-only commands are allowlisted and parsed, with path checks;
* writes are prepared as an exact operation and redeemed with a short-lived,
  single-use token (the agent must ask the owner between the two calls);
* evidence and audit records keep the decision trail local.

This module holds the policy only; it never runs a command.
"""

from __future__ import annotations

import hashlib
import json
import posixpath
import re
import secrets
import shlex
import time
from dataclasses import dataclass, field
from pathlib import Path

# Commands that are safe to run on the car as read-only operations.  The
# allowlist is deliberately small; structured tools cover the rest.
READ_COMMANDS = {
    "cat", "dmesg", "df", "find", "free", "grep", "head", "id", "ip",
    "journalctl", "ls", "mount", "pidof", "ps", "readlink", "sha256sum",
    "stat", "systemctl", "tail", "uname", "uptime",
}

SAFE_PATH = "/bin:/usr/bin:/sbin:/usr/sbin"

PATH_ALLOW_PREFIXES = (
    "/etc/version.txt",
    "/proc/",
    "/sys/",
    "/rw_data/scourge/audit/",
    "/log_data/",
    "/app/share/",
    "/tmp/",
)

PATH_DENY_MARKERS = (
    "/etc/shadow",
    "/etc/passwd",
    "/etc/ssh",
    "/.ssh",
    "id_rsa",
    "id_ed25519",
    "authorized_keys",
    "known_hosts",
    "/rw_data/wifi",
    "/rw_data/scourge/config.json",
    "/rw_data/scourge/trust",
    "/trust",
    "/Data",
    "/voicememo",
    "/mnt/cmstore",
    "/proc/kcore",
    "/proc/kmsg",
    "/proc/1/mem",
    "/mem",
    "/environ",
    "/sys/kernel/debug",
    "/fd",
    "fd/",
    ".pem",
    ".key",
    "password",
    "passwd",
    "secret",
    "token",
    "credential",
    "psk",
)

WRITE_ALLOW_PREFIXES = ("/tmp/", "/log_data/", "/rw_data/")
WRITE_PROTECTED = ("/rw_data/scourge",)
WRITE_DENY_PREFIXES = (
    "/", "/app/", "/usr/", "/etc/", "/lib/", "/lib64/", "/boot/", "/bin/",
    "/sbin/", "/dev/", "/proc/", "/sys/", "/run/",
)

_SHELL_META = re.compile(r"[;&|<>`\n\r${}*?\[\]]|\$\(")
_REDACT_RULES = (
    (re.compile(r"(?i)(Authorization:\s*(?:Bearer|Basic)\s+)\S+"), "prefix"),
    (re.compile(
        r"(?i)([A-Za-z0-9_.-]{0,64}(?:password|passwd|passphrase|pwd|psk|secret|"
        r"token|api[_-]?key|apikey|wifi[_-]?key|wifi[_-]?pass\w{0,32}|"
        r"access[_-]?token|accesstoken|private[_-]?key|privatekey|"
        r"credential|pass)[A-Za-z0-9_.-]{0,64})"
        r"(\s*[:=]\s*)(\"[^\"]*\"|'[^']*'|\S+)"), "kv"),
    (re.compile(
        r'(?i)("[^"]*(?:password|passwd|passphrase|pwd|psk|secret|token|'
        r'authorization|api[_-]?key|wifi[_-]?key|wifi[_-]?pass\w*|'
        r'access[_-]?token|private[_-]?key|credential)[^"]*"\s*:\s*)'
        r'("[^"]*")'), "json"),
    (re.compile(
        r"(?i)('[^']*(?:password|passwd|passphrase|pwd|psk|secret|token|"
        r"passphrase|access[_-]?token|private[_-]?key)[^']*'\s*:\s*)"
        r"('[^']*')"), "json"),
    (re.compile(
        r"(?i)(['\"][^'\"]*(?:password|passwd|passphrase|pwd|psk|secret|"
        r"token|apikey|api[_-]?key|privatekey|private[_-]?key|"
        r"accesstoken|access[_-]?token|credential|pass)[^'\"]*['\"]"
        r"\s*:\s*)(['\"][^'\"]*['\"])"), "json"),
    (re.compile(
        r"(?i)(--(?:password|passwd|passphrase|pwd|psk|secret|token|"
        r"secret|api[-_]?key|wifi[-_]?key)\s+)"
        r"(\"[^\"]*\"|'[^']*'|\S+)"), "flag"),
    (re.compile(
        r"-----BEGIN PGP PRIVATE KEY BLOCK-----.*?-----END PGP PRIVATE KEY BLOCK-----",
        re.DOTALL), "whole"),
)
_PRIVATE_KEY = re.compile(
    r"-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----",
    re.DOTALL,
)


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_text(text: str) -> str:
    return sha256_bytes(text.encode("utf-8", "replace"))


def redact(text: str) -> str:
    """Remove obvious credentials from text returned by a remote command."""
    if not text:
        return text
    text = _PRIVATE_KEY.sub("<redacted private key>", text)
    for pattern, kind in _REDACT_RULES:
        if kind == "prefix":
            text = pattern.sub(lambda m: m.group(1) + "<redacted>", text)
        elif kind == "kv":
            text = pattern.sub(
                lambda m: m.group(1) + m.group(2) + "<redacted>", text)
        elif kind == "json":
            text = pattern.sub(
                lambda m: m.group(1) + "<redacted>", text)
        elif kind == "flag":
            text = pattern.sub(lambda m: m.group(1) + "<redacted>", text)
        else:
            text = pattern.sub("<redacted private key>", text)
    return text


SENSITIVE_FRAGMENTS = (
    "password", "passwd", "passphrase", "psk", "secret", "token",
    "authorization", "api_key", "api-key", "wifi_key", "wifi-key",
    "wifi_pass", "credential", "private_key", "private-key", "pwd",
    "apikey", "privatekey", "accesstoken", "pass",
)


def redact_json(value):
    """Recursively redact sensitive keys/strings while preserving JSON shape."""
    if isinstance(value, dict):
        out = {}
        for key, item in value.items():
            if any(fragment in str(key).lower() for fragment in SENSITIVE_FRAGMENTS):
                out[key] = "<redacted>"
            else:
                out[key] = redact_json(item)
        return out
    if isinstance(value, list):
        return [redact_json(item) for item in value]
    if isinstance(value, str):
        return redact(value)
    return value


def check_path(path: str, write: bool = False) -> tuple[bool, str]:
    """Validate one absolute car path against the read/write policy."""
    if not path or not path.startswith("/"):
        return False, "path must be absolute"
    path = posixpath.normpath(path)
    if not path.startswith("/"):
        return False, "path must be absolute"
    if ".." in Path(path).parts:
        return False, "path traversal is not allowed"
    if any(ch in path for ch in "*?["):
        return False, "glob characters are not allowed in paths"
    lowered = path.lower()
    for marker in PATH_DENY_MARKERS:
        marker = marker.rstrip("/").lower()
        if marker and marker in lowered:
            return False, f"path contains denied marker: {marker}"
    if re.search(
            r"/proc/(?:\d+|self|thread-self)/(?:root|cwd|exe|map_files)(?:/|$)",
            path,
    ):
        return False, "proc alias paths are not readable"
    if write:
        if any(path == root or path.startswith(root + "/") for root in WRITE_PROTECTED):
            return False, "writes to manager state are not allowed"
        if not any(path == prefix.rstrip("/") or path.startswith(prefix)
                   for prefix in WRITE_ALLOW_PREFIXES):
            return False, "writes are limited to /tmp, /log_data and /rw_data"
        if any(path == prefix.rstrip("/") for prefix in WRITE_DENY_PREFIXES):
            return False, "refusing to write a protected root"
        return True, ""
    allowed = False
    for prefix in PATH_ALLOW_PREFIXES:
        if prefix.endswith("/"):
            if path.startswith(prefix) or path == prefix.rstrip("/"):
                allowed = True
                break
        elif path == prefix:
            allowed = True
            break
    if not allowed:
        return False, "path is outside the read-only allowlist"
    return True, ""


def _path_tokens(tokens: list[str]) -> list[str]:
    return [t for t in tokens[1:] if t.startswith("/")]


def check_read_command(command: str) -> tuple[bool, str]:
    """Validate a read-only car command without executing it."""
    raw = command.strip()
    if not raw:
        return False, "empty command"
    if _SHELL_META.search(raw):
        return False, "shell metacharacters are not allowed"
    try:
        tokens = shlex.split(raw)
    except ValueError as exc:
        return False, f"cannot parse command: {exc}"
    if not tokens:
        return False, "empty command"
    if tokens[0] != Path(tokens[0]).name:
        return False, "commands must be bare names from the allowlist, not paths"
    name = tokens[0]
    if name not in READ_COMMANDS:
        return False, f"{name} is not in the read-only allowlist"

    for token in tokens[1:]:
        if token.startswith("--") and "=" in token:
            value = token.split("=", 1)[1]
            if "/" in value:
                if not value.startswith("/"):
                    return False, "relative paths are not allowed in car commands"
                ok, reason = check_path(value)
                if not ok:
                    return False, reason
        if "/" in token and not token.startswith("/") and not token.startswith("-"):
            return False, "relative paths are not allowed in car commands"
    for path in _path_tokens(tokens):
        if any(ch in path for ch in "*?["):
            return False, "glob characters are not allowed in command paths"
        ok, reason = check_path(path)
        if not ok:
            return False, reason

    # Relative paths resolve against the remote shell's CWD; require absolute
    # paths for the commands that take files.
    value_options = {
        "head": {"-n", "-c", "--lines", "--bytes"},
        "tail": {"-n", "-c", "--lines", "--bytes"},
        "stat": {"-c", "--format", "--printf"},
        "ls": {"-I", "--ignore", "-w", "--width", "-T", "--tabsize"},
    }
    file_commands = {"cat", "head", "tail", "ls", "stat", "sha256sum", "readlink"}
    if name in file_commands:
        expected_value = False
        for token in tokens[1:]:
            if expected_value:
                expected_value = False
                continue
            if token in value_options.get(name, set()):
                if name in ("head", "tail") and token in ("-n", "--lines"):
                    try:
                        if int(tokens[tokens.index(token) + 1]) > 500:
                            return False, f"{name} line count must be <= 500"
                    except (ValueError, IndexError):
                        return False, f"invalid {name} line count"
                if name in ("head", "tail") and token in ("-c", "--bytes"):
                    try:
                        if int(tokens[tokens.index(token) + 1]) > 262144:
                            return False, f"{name} byte count must be <= 262144"
                    except (ValueError, IndexError):
                        return False, f"invalid {name} byte count"
                expected_value = True
                continue
            if name in ("head", "tail") and token.startswith("-") and token[1:].isdigit():
                return False, f"{name} legacy -N syntax is not allowed"
            if name in ("head", "tail") and token.startswith("-n") and len(token) > 2:
                if not token[2:].isdigit():
                    return False, f"{name} line count must be a positive integer"
                value = int(token[2:])
                if value < 1 or value > 500:
                    return False, f"{name} line count must be 1..500"
            if name in ("head", "tail") and token.startswith("-c") and len(token) > 2:
                if not token[2:].isdigit():
                    return False, f"{name} byte count must be a positive integer"
                value = int(token[2:])
                if value < 1 or value > 262144:
                    return False, f"{name} byte count must be 1..262144"
            if name in ("head", "tail") and (token.startswith("--lines=") or token.startswith("--bytes=")):
                value_text = token.split("=", 1)[1]
                if not value_text.isdigit():
                    return False, f"{name} output limit must be a positive integer"
                value = int(value_text)
                cap = 500 if token.startswith("--lines=") else 262144
                if value < 1 or value > cap:
                    return False, f"{name} output limit is out of range"
            if token.startswith("-"):
                continue
            if not token.startswith("/"):
                return False, f"{name} requires absolute file paths"
        if name == "ls":
            boolean = set("aAlh1ognFpqrStucdiskUXvxCmbf")
            operands: list[str] = []
            options_done = False
            for token in tokens[1:]:
                if options_done:
                    operands.append(token)
                    continue
                if token == "--":
                    options_done = True
                    continue
                if token.startswith("--"):
                    return False, "ls long options are not allowed in car_exec"
                if token.startswith("-") and token != "-":
                    if any(ch not in boolean for ch in token[1:]):
                        return False, f"ls option is not allowed: {token}"
                    continue
                operands.append(token)
            if not operands:
                return False, "ls requires an absolute path"
            for path in operands:
                if not path.startswith("/"):
                    return False, "ls path arguments must be absolute"
                ok, reason = check_path(path)
                if not ok:
                    return False, reason
        if name in ("head", "tail"):
            for i, token in enumerate(tokens[1:], 1):
                if token in ("-n", "--lines", "-c", "--bytes"):
                    if i + 1 >= len(tokens) or not tokens[i + 1].isdigit():
                        return False, f"{name} output limit must be a positive integer"
                    value = int(tokens[i + 1])
                    cap = 500 if token in ("-n", "--lines") else 262144
                    if value < 1 or value > cap:
                        return False, f"{name} output limit is out of range"
    if name == "find":
        first = next((t for t in tokens[1:] if not t.startswith("-")), "")
        if first and not first.startswith("/"):
            return False, "find requires an absolute starting path"
    if name == "sha256sum":
        allowed = {"-b", "--binary", "-t", "--text", "-z", "--zero", "--tag"}
        options_done = False
        for token in tokens[1:]:
            if options_done:
                continue
            if token == "--":
                options_done = True
                continue
            if token.startswith("-") and token not in allowed:
                return False, "sha256sum option is not allowed"

    if name == "df":
        for token in tokens[1:]:
            if token.startswith("-"):
                continue
            if not token.startswith("/"):
                return False, "df path arguments must be absolute"

    if name == "find":
        if any(flag in tokens for flag in ("-L", "-H", "-follow", "--dereference")):
            return False, "find dereference mode is not allowed"
        if "-maxdepth" not in tokens:
            return False, "find requires -maxdepth"
        for i, token in enumerate(tokens):
            if token == "-maxdepth":
                if i + 1 >= len(tokens) or not tokens[i + 1].isdigit():
                    return False, "invalid -maxdepth"
                if not 1 <= int(tokens[i + 1]) <= 4:
                    return False, "-maxdepth must be 1..4"
        if any(flag in tokens for flag in (
                "-delete", "-exec", "-execdir", "-ok", "-okdir",
                "-fprint", "-fprint0", "-fprintf", "-fls",
                "-files0-from", "--files0-from")):
            return False, "find may not delete, execute or write files"
    if name == "grep":
        # Boolean flags only: an attached -e/-f/--regexp/--file can hide a
        # bare file operand from the path checks.
        boolean = set("ivnHhSFEGPwxclLoqaIbTZz")
        operands: list[str] = []
        options_done = False
        for token in tokens[1:]:
            if options_done:
                operands.append(token)
                continue
            if token == "--":
                options_done = True
                continue
            if token == "-":
                operands.append(token)
                continue
            if token.startswith("--"):
                return False, "grep long options are not allowed in car_exec"
            if token.startswith("-"):
                if any(ch not in boolean for ch in token[1:]):
                    return False, f"grep option is not allowed: {token}"
                continue
            operands.append(token)
        for path in operands[1:]:
            if not path.startswith("/"):
                return False, "grep file operands must be absolute"
            ok, reason = check_path(path)
            if not ok:
                return False, reason
    if name == "tail":
        for token in tokens[1:]:
            if token.startswith("--f"):
                return False, "follow mode is not allowed"
            if token.startswith("-") and not token.startswith("--"):
                if "f" in token[1:] or "F" in token[1:]:
                    return False, "follow mode is not allowed"
        if "-n" in tokens:
            try:
                if int(tokens[tokens.index("-n") + 1]) > 500:
                    return False, "tail -n must be <= 500"
            except (ValueError, IndexError):
                return False, "invalid tail -n"
    if name == "journalctl":
        boolean = {
            "--no-pager", "--utc", "--reverse", "-r", "--no-hostname",
            "--quiet", "-q", "--system", "--user", "--merge", "--dmesg",
            "-k", "--case-sensitive", "--no-full", "--full", "--show-cursor",
            "--list-boots", "--disk-usage", "--list-catalog", "--dump-catalog",
            "--catalog", "-x",
        }
        valued = {
            "-n", "--lines", "-u", "--unit", "--since", "--until",
            "--priority", "-p", "-o", "--output", "--grep", "--identifier",
            "-t", "--boot", "-b", "--cursor", "--after-cursor", "--machine",
            "-M", "--namespace", "--file", "--directory", "-D", "--root",
            "--image",
        }
        rest = tokens[1:]
        i = 0
        while i < len(rest):
            token = rest[i]
            if token in boolean:
                i += 1
                continue
            if token in valued:
                if i + 1 >= len(rest):
                    return False, f"{token} needs a value"
                value = rest[i + 1]
                if token in ("--file", "--directory", "-D", "--root", "--image"):
                    if not value.startswith("/"):
                        return False, "journalctl path options require absolute paths"
                    ok, reason = check_path(value)
                    if not ok:
                        return False, reason
                if token in ("-n", "--lines"):
                    try:
                        if int(value) > 500:
                            return False, "journalctl lines must be <= 500"
                    except ValueError:
                        return False, "invalid journalctl lines value"
                i += 2
                continue
            if token.startswith("--") and "=" in token:
                key, value = token.split("=", 1)
                if key in boolean:
                    i += 1
                    continue
                if key in valued:
                    if key in ("--file", "--directory", "--root", "--image"):
                        if not value.startswith("/"):
                            return False, "journalctl path options require absolute paths"
                        ok, reason = check_path(value)
                        if not ok:
                            return False, reason
                    if key == "--lines":
                        try:
                            if int(value) > 500:
                                return False, "journalctl lines must be <= 500"
                        except ValueError:
                            return False, "invalid journalctl lines value"
                    i += 1
                    continue
            return False, f"journalctl option/filter is not read-only: {token}"
    if name == "mount" and len(tokens) > 1:
        return False, "mount is list-only in car_exec"
    if name == "ps":
        allowed_ps = {"", "-e", "-f", "-ef", "-ax", "-aux", "aux", "ax", "x", "-A"}
        for token in tokens[1:]:
            if token not in allowed_ps:
                return False, f"ps option is not allowed: {token}"
    if name == "systemctl":
        rest = tokens[1:]
        sub = next((t for t in rest if not t.startswith("-")), "")
        allowed = {
            "status", "show", "list-units", "list-unit-files", "is-active",
            "is-failed", "is-enabled", "cat",
        }
        if sub:
            if sub not in allowed:
                return False, f"systemctl {sub} is not read-only"
        elif not any(flag in rest for flag in (
                "--failed", "--no-pager", "--system", "--user", "--all")):
            return False, "systemctl requires a read-only subcommand or --failed"
        if "--now" in rest:
            return False, "systemctl --now is not read-only"
        if any(
            (token.startswith("-") and not token.startswith("--") and "H" in token[1:])
            or (token.startswith("--h") and token != "--help")
            for token in rest
        ):
            return False, "systemctl remote host is not allowed"
    if name == "ip":
        rest = tokens[1:]
        for token in rest:
            if token in ("-batch", "-b", "--batch"):
                return False, "ip batch mode is not allowed"
            if token.startswith(("-batch=", "--batch=", "-b=")):
                return False, "ip batch mode is not allowed"
            if token.startswith("-b") and not token.startswith("-br") and token != "-brief":
                return False, "ip batch mode is not allowed"
            if token.startswith("--b") and not token.startswith(("--br", "--brief")):
                return False, "ip batch mode is not allowed"
        objects = ("addr", "link", "route", "neigh")
        first = next((token for token in rest if not token.startswith("-")), "")
        if first not in objects:
            return False, "only ip addr/link/route/neigh queries are allowed"
        index = rest.index(first)
        after = [t for t in rest[index + 1:] if not t.startswith("-")]
        if after and after[0] not in ("show", "get"):
            return False, "ip supports only the show/get query verbs"
        if any(word in rest for word in (
                "add", "del", "delete", "set", "flush", "replace",
                "change", "append", "a", "s", "f", "d")):
            return False, "ip mutation is not allowed"
    if name == "dmesg":
        # Positive allowlist: printing/filtering only.  Long-option
        # abbreviations make a deny list unsafe (--buf == --buffer-size).
        allowed = {"-T", "--ctime", "-t", "--notime", "-H", "--human",
                   "-k", "--kernel", "-r", "--raw", "-x", "--decode",
                   "-e", "--reltime"}
        value_opts = {"-l", "--level", "-f", "--facility"}
        value_re = re.compile(r"[A-Za-z0-9,]+")
        index = 1
        while index < len(tokens):
            token = tokens[index]
            if token in allowed:
                index += 1
                continue
            if token in value_opts:
                if (index + 1 >= len(tokens)
                        or not value_re.fullmatch(tokens[index + 1])):
                    return False, "dmesg filter value is invalid"
                index += 2
                continue
            if token.startswith(("--level=", "--facility=")):
                if not value_re.fullmatch(token.split("=", 1)[1]):
                    return False, "dmesg filter value is invalid"
                index += 1
                continue
            return False, "dmesg option is not allowed"
    return True, ""


@dataclass
class PendingOperation:
    token: str
    operation: str
    payload: dict
    summary: str
    created: float
    expires: float
    uses: int = 0
    cleaned: bool = False


@dataclass
class ConfirmStore:
    """Short-lived, single-use tokens for prepared car writes."""

    ttl: int = 120
    _items: dict[str, PendingOperation] = field(default_factory=dict)

    def prepare(self, operation: str, payload: dict, summary: str) -> PendingOperation:
        token = secrets.token_hex(16)
        now = time.time()
        item = PendingOperation(
            token=token,
            operation=operation,
            payload=payload,
            summary=summary,
            created=now,
            expires=now + self.ttl,
        )
        self._items[token] = item
        return item

    def get(self, token: str) -> PendingOperation | None:
        return self._items.get(token)

    def redeem(self, token: str) -> PendingOperation:
        item = self._items.get(token)
        if item is None:
            raise ValueError("unknown or already-used confirmation token")
        if item.uses:
            raise ValueError("confirmation token has already been used")
        if time.time() > item.expires:
            raise ValueError("confirmation token has expired")
        item.uses = 1
        return item

    def discard(self, token: str) -> None:
        self._items.pop(token, None)

    def purge_expired(self) -> list[PendingOperation]:
        now = time.time()
        expired = [item for item in self._items.values() if item.expires < now]
        for item in expired:
            self._items.pop(item.token, None)
        return expired


def canonical_json(payload: dict) -> str:
    return json.dumps(payload, sort_keys=True, separators=(",", ":"), ensure_ascii=True)


def payload_digest(payload: dict) -> str:
    return sha256_text(canonical_json(payload))
