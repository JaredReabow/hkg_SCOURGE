# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Local evidence and audit records for the SCOURGE agent MCP server.

Nothing here writes into the repository.  Screenshots, pulls, plans and
receipts stay under the owner's local evidence directory (default
``~/ioniq/evidence``), which is not tracked by any repository.
"""

from __future__ import annotations

import json
import os
import time
from datetime import datetime, timezone
from pathlib import Path

MAX_AUDIT_BYTES = 4 * 1024 * 1024


def _utc_stamp() -> str:
    return datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")


def _write_private(path: Path, data: bytes) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    with open(tmp, "wb") as handle:
        handle.write(data)
        handle.flush()
        os.fsync(handle.fileno())
    os.chmod(tmp, 0o600)
    os.replace(tmp, path)
    return path


class Evidence:
    """Owner-local evidence directory and MCP audit trail."""

    def __init__(self, root: Path):
        self.root = Path(root)
        self.base = self.root / "mcp"
        self.audit_path = self.base / "audit.jsonl"

    def ensure(self) -> None:
        self.base.mkdir(parents=True, exist_ok=True)
        os.chmod(self.base, 0o700)
        self.root.mkdir(parents=True, exist_ok=True)

    def session(self, target: str, tool: str) -> Path:
        self.ensure()
        safe = "".join(c if c.isalnum() or c in "-_." else "_" for c in tool)
        path = self.base / f"{_utc_stamp()}-{target}-{safe}"
        suffix = 1
        while path.exists():
            path = self.base / f"{_utc_stamp()}-{target}-{safe}-{suffix}"
            suffix += 1
        path.mkdir(mode=0o700)
        return path

    def save_bytes(self, session: Path, name: str, data: bytes) -> Path:
        safe = Path(name).name or "artifact"
        return _write_private(session / safe, data)

    def save_text(self, session: Path, name: str, text: str) -> Path:
        return self.save_bytes(session, name, text.encode("utf-8", "replace"))

    def save_json(self, session: Path, name: str, data) -> Path:
        return self.save_text(
            session, name, json.dumps(data, indent=2, sort_keys=True) + "\n")

    def audit(self, event: dict) -> None:
        record = {
            "schema": 1,
            "time": int(time.time()),
            "time_iso": datetime.now(timezone.utc).isoformat(),
            **event,
        }
        line = json.dumps(record, sort_keys=True, ensure_ascii=True) + "\n"
        try:
            self.ensure()
            if self.audit_path.is_file() and self.audit_path.stat().st_size > MAX_AUDIT_BYTES:
                os.replace(self.audit_path, self.audit_path.with_suffix(".jsonl.1"))
            with open(self.audit_path, "a", encoding="utf-8") as handle:
                handle.write(line)
                handle.flush()
                os.fsync(handle.fileno())
            os.chmod(self.audit_path, 0o600)
        except OSError:
            # The audit trail must not break a read-only tool call.
            pass

    def tail_audit(self, limit: int = 20) -> list[dict]:
        try:
            lines = self.audit_path.read_text(encoding="utf-8").splitlines()
        except OSError:
            return []
        out = []
        for line in lines[-limit:]:
            try:
                out.append(json.loads(line))
            except json.JSONDecodeError:
                continue
        return out


class ToolError(RuntimeError):
    """A tool failure with a short, safe message for the agent."""

    def __init__(self, message: str, hint: str = ""):
        super().__init__(message)
        self.hint = hint
