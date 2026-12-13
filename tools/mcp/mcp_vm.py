# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""VM backends for the SCOURGE agent MCP server.

Two lanes share one target:

* ``bench`` — the authentic-userland stock-init VM checkout.  The MCP calls the
  checkout's own CLI helpers; it does not vendor their code.
* ``policy`` — the first-party ``tools/vm`` harness (Mode V / Mode C), which
  owns the policy, update and schema-validated evidence claims.

The MCP never runs both at once by accident: the bench controller refuses a
second unit in the same run directory, and ``tools/vm`` has its own boot lock.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import shutil
import sys
import uuid
from pathlib import Path

from mcp_config import Config
from mcp_evidence import Evidence, ToolError
from mcp_safety import redact
from mcp_transport import Transport

MCP_HELPER = "tools/mcp_helper.py"
RUN_LINE = re.compile(r"^run:\s*(.+)$", re.MULTILINE)
SEQ_OPS = ("tap", "swipe", "hwkey", "qcode", "wait", "shot", "exec")
BINARY_KEYS = frozenset({"data"})


def _redact_fields(value):
    """Redact credential-shaped text everywhere except base64 image data."""
    if isinstance(value, dict):
        return {
            key: (item if key in BINARY_KEYS else _redact_fields(item))
            for key, item in value.items()
        }
    if isinstance(value, list):
        return [_redact_fields(item) for item in value]
    if isinstance(value, str):
        return redact(value)
    return value


class VM:
    """Bench + policy VM control through the checkouts' own CLIs."""

    def __init__(self, config: Config, transport: Transport, evidence: Evidence):
        self.config = config
        self.transport = transport
        self.evidence = evidence

    # -- bench ---------------------------------------------------------
    def _helper(
        self,
        args: list[str],
        timeout: int = 60,
        input_text: str | None = None,
    ) -> dict | str:
        helper = self.config.bench_dir / MCP_HELPER
        if not helper.is_file():
            raise ToolError(
                f"bench helper not found: {helper}",
                "install the bench checkout (docs/34, Lane C) or set "
                "SCOURGE_BENCH_DIR",
            )
        result = self.transport.local(
            [sys.executable, str(helper), *args],
            cwd=self.config.bench_dir,
            timeout=timeout,
            input_text=input_text,
        )
        if result.timed_out:
            raise ToolError(
                f"bench helper timed out after {timeout}s",
                "check the VM state and the bench run/ logs",
            )
        if result.rc != 0:
            detail = (result.err or result.out).strip()
            if "Traceback (most recent call last)" in detail:
                lines = [line.strip() for line in detail.splitlines() if line.strip()]
                detail = lines[-1] if lines else detail
                if detail.startswith("KeyError"):
                    detail += " (the bench helper rejected the step fields)"
            raise ToolError(
                f"bench helper failed (rc={result.rc}): {redact(detail)[-2000:]}")
        text = result.out.strip()
        if not text:
            return ""
        try:
            return json.loads(text.splitlines()[-1])
        except json.JSONDecodeError:
            return text

    def status(self) -> dict:
        info = self._helper(["status"], timeout=30)
        if not isinstance(info, dict):
            raise ToolError("bench status did not return JSON")
        profile = self.config.bench_dir / "config" / "profiles" / "car.conf"
        info.update({
            "backend": "bench",
            "bench_dir": str(self.config.bench_dir),
            "controller": str(self.config.controller),
            "controller_installed": self.config.controller.is_file(),
            "car_profile": profile.is_file(),
            "running": bool(info.get("qemu_pids")),
        })
        return info

    def power(
        self,
        action: str,
        fresh: bool = False,
        navi: bool = True,
        unece: int = 0,
        profile: str = "car",
        mods: str = "",
        wait_ready: bool = True,
        wait_timeout: int = 60,
        screenshot: bool = False,
    ) -> dict:
        args = ["power", action]
        if fresh:
            args.append("--fresh")
        if not navi:
            args.append("--no-navi")
        if unece not in (0, 1):
            raise ToolError(
                "unece must be 0 or 1",
                "the owner's car is UNECE=0; UNECE=1 is a different vehicle")
        args += ["--unece", str(unece)]
        if profile:
            args += ["--profile", profile]
        if mods:
            args += ["--mods", mods]
        if wait_ready and action in ("start", "restart"):
            args += ["--wait-ready", "--wait-timeout", str(wait_timeout)]
        if screenshot and action in ("start", "restart"):
            args.append("--screenshot")
        result = self._helper(args, timeout=max(wait_timeout + 45, 60))
        if not isinstance(result, dict):
            raise ToolError("bench power did not return JSON")
        if not result.get("ok", False):
            raise ToolError(
                f"bench {action} failed: {result.get('error', 'unknown error')}",
                "if the controller is missing, run host/install-host.sh once",
            )
        return result

    def screenshot(
        self,
        fmt: str = "jpeg",
        quality: int = 88,
        grid: bool = False,
        grid_step: int = 100,
        crop: list[int] | None = None,
        max_width: int = 0,
    ) -> dict:
        args = [
            "shot", "--format", fmt, "--quality", str(quality),
            "--max-width", str(max_width),
        ]
        if grid:
            args += ["--grid", "--grid-step", str(grid_step)]
        if crop and len(crop) == 4:
            args += ["--crop", ",".join(str(int(v)) for v in crop)]
        image = self._helper(args, timeout=25)
        if not isinstance(image, dict) or not image.get("data"):
            raise ToolError("bench screenshot did not return an image")
        return image

    def _guard_exec(self, command: str) -> None:
        if any(ch in command for ch in "$*?[`{}"):
            raise ToolError(
                "shell expansion/globs are not allowed in vm_exec; use a script file",
                "pass a literal command without $, *, ?, [ or backticks",
            )
        normalized = command
        while "/./" in normalized:
            normalized = normalized.replace("/./", "/")
        normalized = re.sub(r"/+", "/", normalized)
        low = normalized.replace("'", "").replace('"', "").replace("\\", "").lower()
        if "kmsg" in low or "/dev/k" in low:
            raise ToolError(
                "refusing kmsg/kernel-device access: it blocks vmsh until reboot",
                "use vm_logs(source='dmesg') instead",
            )
        if "layermanagercontrol" in low:
            raise ToolError(
                "refusing LayerManagerControl: the scene query crashes Weston",
                "use vm_logs or a screenshot instead",
            )

    def _normalize_step(self, step: dict) -> dict:
        if not isinstance(step, dict) or "op" not in step:
            raise ToolError("each step must be an object with an op")
        step = dict(step)
        op = str(step["op"])
        if op not in SEQ_OPS:
            raise ToolError(
                f"unknown sequence op: {op}",
                "ops: tap, swipe, hwkey, qcode, wait, shot, exec")
        if op == "hwkey":
            if "name" not in step and "key" in step:
                step["name"] = step.pop("key")
            if not step.get("name"):
                raise ToolError("hwkey step requires name (alias: key)")
            if "long" in step and not isinstance(step["long"], bool):
                raise ToolError("hwkey long must be a JSON boolean")
        elif op == "qcode":
            if not step.get("key"):
                raise ToolError("qcode step requires key")
        elif op == "tap":
            for field in ("x", "y"):
                if field not in step:
                    raise ToolError(f"tap step requires {field}")
        elif op == "swipe":
            for field in ("x1", "y1", "x2", "y2"):
                if field not in step:
                    raise ToolError(f"swipe step requires {field}")
        elif op == "shot":
            if "grid" in step and not isinstance(step["grid"], bool):
                raise ToolError("shot grid must be a JSON boolean")
        elif op == "wait":
            if "ms" not in step:
                if "seconds" in step:
                    step["ms"] = int(float(step["seconds"]) * 1000)
                elif "wait_ms" in step:
                    step["ms"] = int(step["wait_ms"])
            step.setdefault("ms", 500)
            step.pop("seconds", None)
            step.pop("wait_ms", None)
        elif op == "exec":
            if not step.get("cmd"):
                raise ToolError("exec step requires cmd")
            self._guard_exec(str(step["cmd"]))
        return step

    def sequence(self, steps: list[dict]) -> dict:
        if not isinstance(steps, list) or not steps:
            raise ToolError("steps must be a non-empty array")
        normalized = [self._normalize_step(step) for step in steps]
        result = self._helper(
            ["seq", "-"], timeout=180, input_text=json.dumps(normalized))
        if not isinstance(result, dict):
            raise ToolError("bench sequence did not return JSON")
        return _redact_fields(result)

    def exec(self, command: str, timeout: int = 40) -> dict:
        self._guard_exec(command)
        result = self.sequence([{
            "op": "exec", "cmd": command, "timeout": max(5, min(int(timeout), 120)),
        }])
        items = result.get("results") or []
        if not items:
            raise ToolError("bench exec returned no result")
        return items[0]

    def logs(
        self, source: str = "smack", tail: int = 60, grep: str = "", unit: str = ""
    ) -> str:
        args = ["logs", source, "--tail", str(max(1, min(int(tail), 500)))]
        if grep:
            args += ["--grep", grep]
        if unit:
            args += ["--unit", unit]
        result = self._helper(args, timeout=50)
        text = result if isinstance(result, str) else json.dumps(result)
        return redact(text)

    def _guest_resolve(self, path: str) -> str:
        result = self.sequence([{
            "op": "exec", "cmd": f"readlink -f {shlex.quote(path)}", "timeout": 15,
        }])
        items = result.get("results") or []
        if not items or not items[0].get("ok"):
            detail = ""
            if items:
                detail = (items[0].get("stderr")
                          or items[0].get("stdout") or "").strip()
            raise ToolError(
                f"cannot resolve guest path {path}; refusing the push",
                detail[-500:] or "check the guest shell with vm_status")
        lines = (items[0].get("stdout") or "").strip().splitlines()
        resolved = lines[-1].strip() if lines else ""
        if not resolved.startswith("/"):
            raise ToolError(f"cannot resolve guest path {path}; refusing the push")
        return resolved

    def push(self, local_paths: list[str], guest_dir: str, post_exec: str = "") -> dict:
        if not local_paths:
            raise ToolError("local_paths must not be empty")
        guest = Path(guest_dir.strip())
        if not guest.is_absolute() or ".." in guest.parts:
            raise ToolError("guest_dir must be an absolute path without '..'")
        guest_dir = str(guest)
        if not any(
            guest_dir == root or guest_dir.startswith(root + "/")
            for root in ("/rw_data", "/tmp", "/log_data", "/run")
        ):
            raise ToolError(
                "guest_dir must be under /rw_data, /tmp, /log_data or /run",
                "never deploy onto the read-only rootfs",
            )
        local_paths = [str(Path(p).expanduser().resolve()) for p in local_paths]
        missing = [p for p in local_paths if not Path(p).exists()]
        if missing:
            raise ToolError(f"local paths missing: {', '.join(missing)}")
        resolved = self._guest_resolve(guest_dir)
        if resolved != guest_dir:
            raise ToolError(
                f"guest_dir resolves to {resolved}; refusing to push through a link",
                "push to the real path under /rw_data, /tmp, /log_data or /run")
        result = self.transport.local(
            ["bash", "tools/push.sh", guest_dir, *local_paths],
            cwd=self.config.bench_dir,
            timeout=180,
        )
        if result.rc != 0:
            raise ToolError(f"vm push failed: {(result.err or result.out).strip()[-3000:]}")
        outcome = {"ok": True, "guest_dir": guest_dir, "output": result.text(4000)}
        if post_exec:
            outcome["post_exec"] = self.exec(post_exec)
        return outcome

    def pull(self, paths: list[str], dest_dir: str) -> dict:
        if not paths:
            raise ToolError("paths must not be empty")
        raw_dest = dest_dir.strip()
        if not raw_dest:
            raise ToolError("dest_dir is required")
        dest = Path(raw_dest).expanduser()
        if not dest.is_absolute():
            raise ToolError("dest_dir must be an absolute host path")
        dest = dest.resolve()
        repo = self.config.repo_dir.resolve()
        if dest == repo or repo in dest.parents:
            raise ToolError(
                "refusing to pull into the repository",
                "use an evidence or scratch directory outside the checkout",
            )
        allowed_dest = (self.config.evidence_dir.resolve(), Path("/tmp"))
        if not any(dest == root or root in dest.parents for root in allowed_dest):
            raise ToolError(
                "dest_dir must be under the MCP evidence directory or /tmp",
                "guest files are unpacked into a fresh private directory",
            )
        dest.mkdir(parents=True, exist_ok=True)
        target = dest / f"pull-{uuid.uuid4().hex[:12]}"
        target.mkdir(mode=0o700)
        result = self.transport.local(
            ["bash", "tools/pull.sh", *paths, str(target)],
            cwd=self.config.bench_dir,
            timeout=180,
        )
        if result.rc != 0:
            shutil.rmtree(target, ignore_errors=True)
            raise ToolError(f"vm pull failed: {(result.err or result.out).strip()[-3000:]}")
        unsafe = self._scan_pulled(target)
        if unsafe:
            shutil.rmtree(target, ignore_errors=True)
            raise ToolError(
                "pulled tree contains links that escape the pull directory: "
                + ", ".join(unsafe[:10]),
                "refused; name the files you need instead of a directory")
        return {"ok": True, "dest": str(target), "output": result.text(4000)}

    @staticmethod
    def _scan_pulled(root: Path) -> list[str]:
        root = root.resolve()
        unsafe: list[str] = []
        for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
            for name in dirnames + filenames:
                path = Path(dirpath) / name
                if not path.is_symlink():
                    continue
                try:
                    target = path.resolve()
                except (OSError, RuntimeError):
                    unsafe.append(str(path.relative_to(root)))
                    continue
                if target != root and root not in target.parents:
                    unsafe.append(str(path.relative_to(root)))
        return unsafe

    def checkpoint(self, action: str, tag: str = "") -> str:
        if action not in ("save", "load", "list", "delete"):
            raise ToolError("action must be save, load, list or delete")
        if action in ("save", "load", "delete") and not tag:
            raise ToolError(f"checkpoint {action} requires a tag")
        args = ["bash", "tools/checkpoint.sh", action]
        if tag:
            args.append(tag)
        result = self.transport.local(args, cwd=self.config.bench_dir, timeout=90)
        if result.rc != 0:
            raise ToolError(
                "checkpoint failed: "
                + redact((result.err or result.out).strip()[-3000:]))
        return redact(result.text(4000))

    # -- first-party policy lane --------------------------------------
    def policy_doctor(self) -> str:
        result = self.transport.local(
            [sys.executable, "-B", "launch.py", "doctor", "--graphics"],
            cwd=self.config.repo_dir / "tools" / "vm",
            timeout=120,
        )
        return redact(
            (result.out + ("\n" + result.err if result.err else "")).strip())

    def policy_runs(self, limit: int = 10) -> str:
        result = self.transport.local(
            [sys.executable, "-B", "launch.py", "list", "--limit", str(max(1, min(limit, 50)))],
            cwd=self.config.repo_dir / "tools" / "vm",
            timeout=60,
        )
        return redact(
            (result.out + ("\n" + result.err if result.err else "")).strip())

    def policy_check_run(self, run: str) -> str:
        raw = run.strip()
        runs_root = (self.config.repo_dir / "tools" / "vm" / "runs").resolve()
        if "/" in raw:
            candidate = Path(raw).expanduser()
            if not candidate.is_absolute():
                raise ToolError("run path must be absolute")
            candidate = candidate.resolve()
            if candidate != runs_root and runs_root not in candidate.parents:
                raise ToolError("run path must be under tools/vm/runs")
            run = str(candidate)
        else:
            if not re.fullmatch(r"[0-9]+", raw):
                raise ToolError("run must be a numeric run id or a path under tools/vm/runs")
        result = self.transport.local(
            [sys.executable, "-B", "launch.py", "check-run", run],
            cwd=self.config.repo_dir / "tools" / "vm",
            timeout=90,
        )
        text = redact(
            (result.out + ("\n" + result.err if result.err else "")).strip())
        if result.rc != 0:
            raise ToolError(f"check-run failed: {text[-3000:]}")
        return text

    def policy_run(
        self,
        scenario: str = "",
        profile: str = "conformance",
        command: str = "",
        timeout: int = 300,
        storage: str = "flat",
        state: str = "",
        screenshot: bool = False,
        rootfs: str = "",
        kernel: str = "auto",
        tools: str = "",
        usb: str = "",
        audit: bool = False,
    ) -> dict:
        if not scenario and not command:
            raise ToolError("either scenario or cmd is required")
        if scenario and command:
            raise ToolError("use scenario or cmd, not both")
        if command:
            self._guard_exec(command)
        label = f"mcp-{uuid.uuid4().hex[:12]}"
        args = [sys.executable, "-B", "launch.py", "run", "--label", label]
        if profile:
            args += ["--profile", profile]
        if scenario:
            args += ["--scenario", scenario]
        if command:
            args += ["--cmd", command]
        args += ["--timeout", str(max(30, min(int(timeout), 900)))]
        if storage != "flat":
            args += ["--storage", storage]
        if state:
            state_path = Path(state).expanduser()
            if not state_path.is_absolute():
                state_path = (self.config.repo_dir / "tools" / "vm" / state_path).resolve()
            else:
                state_path = state_path.resolve()
            allowed_state = (
                self.config.repo_dir / "work",
                self.config.repo_dir / "tools" / "vm" / "states",
                Path("/tmp"),
            )
            if not any(state_path == root or root in state_path.parents
                       for root in allowed_state):
                raise ToolError(
                    "state path must be under work/, tools/vm/states/ or /tmp")
            state = str(state_path)
            args += ["--state", state]
        if screenshot:
            args.append("--screenshot")
        if rootfs:
            args += ["--rootfs", rootfs]
        if kernel:
            args += ["--kernel", kernel]
        if tools:
            args += ["--tools", tools]
        if usb:
            args += ["--usb", usb]
        if audit:
            args.append("--audit")

        result = self.transport.local(
            args, cwd=self.config.repo_dir / "tools" / "vm", timeout=max(60, int(timeout) + 60))
        combined = redact((result.out + "\n" + result.err).strip())
        match = RUN_LINE.search(result.out or "")
        run_dir = match.group(1).strip() if match else ""
        summary: dict = {
            "label": label,
            "scenario": scenario or None,
            "run_dir": run_dir or None,
            "rc": result.rc,
            "timed_out": result.timed_out,
            "output": combined[-6000:],
        }
        if run_dir:
            runs_root = (self.config.repo_dir / "tools" / "vm" / "runs").resolve()
            candidate = Path(run_dir).expanduser()
            if not candidate.is_absolute():
                candidate = (self.config.repo_dir / "tools" / "vm" / candidate)
            candidate = candidate.resolve()
            if candidate != runs_root and runs_root not in candidate.parents:
                summary["run_dir_error"] = (
                    "launch.py reported a run directory outside tools/vm/runs; "
                    "not read")
                summary["run_dir"] = None
                run_dir = ""
            else:
                run_dir = str(candidate)
                summary["run_dir"] = run_dir
        if run_dir:
            result_path = Path(run_dir) / "result.json"
            if result_path.is_file():
                try:
                    data = json.loads(result_path.read_text())
                except (OSError, json.JSONDecodeError) as exc:
                    data = {"unreadable": str(exc)}
                summary.update({
                    "verdict": data.get("verdict"),
                    "checks": data.get("checks"),
                    "profile": data.get("profile") or profile,
                    "mode": data.get("mode"),
                    "fidelity": data.get("fidelity"),
                    "result_path": str(result_path),
                })
                session = self.evidence.session("vm", "policy_run")
                self.evidence.save_json(session, "result.json", data)
                summary["evidence_dir"] = str(session)
            else:
                summary["result_path"] = None
        if result.timed_out:
            raise ToolError(
                f"scenario exceeded {timeout}s; run continues outside the MCP",
                f"run dir: {run_dir or 'unknown'}",
            )
        return summary
