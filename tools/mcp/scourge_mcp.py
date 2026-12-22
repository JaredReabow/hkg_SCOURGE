#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""SCOURGE agent MCP server: one control plane for the VM and the car.

Transport is newline-delimited JSON-RPC 2.0 over stdio.  The server is
deliberately dependency-free (Python standard library only) so it can run from
an OpenCode local MCP entry without installing anything.

Targets:

* ``vm_*``      — the authentic-userland stock-init VM (bench checkout).
* ``scourge_*`` — the first-party ``tools/vm`` policy harness.
* ``car_*``     — the head unit through the configured SSH route (default
  owner setup: the Pi USB-SSH jumpbox; direct or any OpenSSH ``-J`` jump
  host is also supported).

Read-only car operations are allowlisted.  Car writes are prepared as an exact
operation and redeemed with a short-lived, single-use token; see
``docs/37-vm-iteration.md`` and ``tools/mcp/README.md``.
"""

from __future__ import annotations

import base64
import json
import sys
import time

from mcp_car import Car
from mcp_config import Config, ConfigError, load_config
from mcp_evidence import Evidence, ToolError
from mcp_safety import redact
from mcp_transport import Transport
from mcp_vm import VM

PROTOCOL_VERSION = "2024-11-05"


def build_runtime(config: Config) -> dict:
    evidence = Evidence(config.evidence_dir)
    transport = Transport(known_hosts=config.ssh_known_hosts)
    return {
        "config": config,
        "evidence": evidence,
        "vm": VM(config, transport, evidence),
        "car": Car(config, transport, evidence),
    }


# ---------------------------------------------------------------------------
# MCP result helpers
# ---------------------------------------------------------------------------

def text_result(text: str) -> dict:
    return {"content": [{"type": "text", "text": text}]}


def json_result(data) -> dict:
    return text_result(json.dumps(data, indent=2, sort_keys=True, default=str))


def _bool_arg(args: dict, key: str, default: bool = False) -> bool:
    value = args.get(key, default)
    if isinstance(value, bool):
        return value
    raise ToolError(f"{key} must be a JSON boolean")


def error_result(message: str, hint: str = "") -> dict:
    body = message
    if hint:
        body += f"\n\nHint: {hint}"
    return {"content": [{"type": "text", "text": body}], "isError": True}


def image_result(meta: str, data_b64: str, mime: str) -> dict:
    return {
        "content": [
            {"type": "text", "text": meta},
            {"type": "image", "data": data_b64, "mimeType": mime},
        ]
    }


def _save_vm_image(evidence: Evidence, image: dict, label: str) -> str:
    try:
        session = evidence.session("vm", label)
        data = base64.b64decode(image["data"])
        mime = image.get("mimeType", "image/jpeg")
        ext = "png" if "png" in mime else "jpg"
        target = evidence.save_bytes(session, f"{label}.{ext}", data)
        evidence.save_json(session, "meta.json", {
            "target": "vm", "kind": "screenshot", "bytes": len(data),
            "mime": image.get("mimeType"), "width": image.get("width"),
            "height": image.get("height"),
        })
        return str(target)
    except Exception:
        return ""


def _sequence_images(result: dict) -> list[dict]:
    images = []
    for item in result.get("results") or []:
        if isinstance(item, dict) and item.get("data") and item.get("mimeType"):
            images.append({
                "type": "image",
                "data": item["data"],
                "mimeType": item["mimeType"],
            })
    return images


# ---------------------------------------------------------------------------
# Tool handlers
# ---------------------------------------------------------------------------

def h_status(rt: dict, args: dict) -> dict:
    out: dict = {"config": rt["config"].public()}
    try:
        out["vm"] = rt["vm"].status()
    except Exception as exc:
        out["vm"] = {"error": redact(str(exc)),
                     "hint": redact(getattr(exc, "hint", ""))}
    try:
        out["car"] = rt["car"].status()
    except Exception as exc:
        out["car"] = {"error": redact(str(exc)),
                      "hint": redact(getattr(exc, "hint", ""))}
    out["recent_audit"] = rt["evidence"].tail_audit(5)
    return json_result(out)


def h_doctor(rt: dict, args: dict) -> dict:
    config: Config = rt["config"]
    checks = []

    def add(name: str, ok: bool, detail: str = "", hint: str = "") -> None:
        checks.append({"name": name, "ok": bool(ok), "detail": detail, "hint": hint})

    add("config file", config.exists, str(config.path),
        "copy config/mcp.local.env.example to config/mcp.local.env")
    add("repo dir", config.repo_dir.is_dir(), str(config.repo_dir))
    add("bench dir", config.bench_dir.is_dir(), str(config.bench_dir),
        "install the stock-init bench (docs/37, Lane C)")
    add("bench helper", (config.bench_dir / "tools" / "mcp_helper.py").is_file(),
        str(config.bench_dir / "tools" / "mcp_helper.py"))
    add("VM controller", config.controller.is_file(), str(config.controller),
        "run host/install-host.sh once in the bench checkout")
    add("policy harness", (config.repo_dir / "tools" / "vm" / "launch.py").is_file(),
        str(config.repo_dir / "tools" / "vm" / "launch.py"))
    add("evidence dir parent", config.evidence_dir.parent.is_dir(),
        str(config.evidence_dir))
    add("car mode", config.car_mode in ("read-only", "apply", "recovery"),
        config.car_mode)
    routes = config.car_routes()
    add("car SSH routes", bool(routes),
        ", ".join("direct" if route is None else route for route in routes),
        "set SCOURGE_CAR_SSH_ROUTES / SCOURGE_CAR_JUMP / SCOURGE_PI_HOST or "
        "connect directly with SCOURGE_CAR_HOST")
    try:
        pre = rt["car"].preflight()
        add("car SSH route", True, pre.get("route_label") or pre.get("route") or "ok")
        if pre.get("pi"):
            add("Pi jumpbox", True, pre["pi"])
            add("usb0", bool(pre.get("usb0_up")), pre.get("usb0") or "")
            add("UDC", bool(pre.get("udc_configured")), pre.get("udc") or "")
            add("car neighbour",
                bool(pre.get("neighbor_reachable") or pre.get("car_port_open")),
                pre.get("neighbor") or "ARP entry absent; port answers")
        add("car SSH port", bool(pre.get("car_port_open")),
            f"{config.car_host}:{config.car_port}")
    except Exception as exc:
        add("car SSH route", False, redact(str(exc)),
            redact(getattr(exc, "hint", "")))
    if config.car_hostkey:
        try:
            hk = rt["car"].verify_host_key(require=False)
            add("car host key", hk.get("pinned", False),
                hk.get("actual") or "not in known_hosts",
                "pin the SHA256 for SCOURGE_CAR_HOST:SCOURGE_CAR_PORT from known_hosts (ssh-keygen -F)")
        except Exception as exc:
            add("car host key", False, redact(str(exc)))
    else:
        add("car host key", False, "SCOURGE_CAR_HOSTKEY is empty",
            "writes require a pinned key; reads warn")
    return json_result({"ok": all(c["ok"] for c in checks), "checks": checks})


def h_vm_start(rt: dict, args: dict) -> dict:
    result = rt["vm"].power(
        "start",
        fresh=_bool_arg(args, "fresh"),
        navi=_bool_arg(args, "navi", True),
        unece=int(args.get("unece", 0)),
        profile=str(args.get("profile", "car")),
        wait_ready=_bool_arg(args, "wait_ready", True),
        wait_timeout=int(args.get("wait_timeout", 60)),
        screenshot=_bool_arg(args, "screenshot"),
    )
    return json_result(result)


def h_vm_stop(rt: dict, args: dict) -> dict:
    return json_result(rt["vm"].power("stop", wait_ready=False))


def h_vm_status(rt: dict, args: dict) -> dict:
    return json_result(rt["vm"].status())


def h_vm_screenshot(rt: dict, args: dict) -> dict:
    image = rt["vm"].screenshot(
        fmt=str(args.get("format", "jpeg")),
        quality=int(args.get("quality", 88)),
        grid=_bool_arg(args, "grid"),
        grid_step=int(args.get("grid_step", 100)),
        crop=args.get("crop"),
        max_width=int(args.get("max_width", 0)),
    )
    saved = _save_vm_image(rt["evidence"], image, "screenshot")
    meta = (f"VM {image.get('width')}x{image.get('height')} "
            f"{image.get('mimeType')}, {image.get('bytes')} bytes")
    if saved:
        meta += f"; evidence={saved}"
    return image_result(meta, image["data"], image.get("mimeType", "image/jpeg"))


def _ui_sequence(rt: dict, steps: list[dict], label: str) -> dict:
    result = rt["vm"].sequence(steps)
    text = json.dumps(result, indent=2, default=str)
    images = _sequence_images(result)
    if not images:
        return text_result(text)
    content = [{"type": "text", "text": text[:12000]}]
    content.extend(images)
    return {"content": content}


def h_vm_tap(rt: dict, args: dict) -> dict:
    steps = [{
        "op": "tap", "x": int(args["x"]), "y": int(args["y"]),
        "hold_ms": int(args.get("hold_ms", 110)),
    }]
    wait_ms = int(args.get("wait_ms", 800))
    if wait_ms:
        steps.append({"op": "wait", "ms": wait_ms})
    if _bool_arg(args, "screenshot", True):
        steps.append({"op": "shot", "label": "after_tap", "format": "jpeg", "quality": 88})
    return _ui_sequence(rt, steps, "tap")


def h_vm_swipe(rt: dict, args: dict) -> dict:
    steps = [{
        "op": "swipe",
        "x1": int(args["x1"]), "y1": int(args["y1"]),
        "x2": int(args["x2"]), "y2": int(args["y2"]),
        "duration_ms": int(args.get("duration_ms", 350)),
    }]
    wait_ms = int(args.get("wait_ms", 600))
    if wait_ms:
        steps.append({"op": "wait", "ms": wait_ms})
    if _bool_arg(args, "screenshot", True):
        steps.append({"op": "shot", "label": "after_swipe", "format": "jpeg", "quality": 88})
    return _ui_sequence(rt, steps, "swipe")


def h_vm_hwkey(rt: dict, args: dict) -> dict:
    steps = [{
        "op": "hwkey", "name": str(args["key"]),
        "long": _bool_arg(args, "long"),
    }]
    wait_ms = int(args.get("wait_ms", 800))
    if wait_ms:
        steps.append({"op": "wait", "ms": wait_ms})
    if _bool_arg(args, "screenshot", True):
        steps.append({"op": "shot", "label": "after_hwkey", "format": "jpeg", "quality": 88})
    return _ui_sequence(rt, steps, "hwkey")


def h_vm_sequence(rt: dict, args: dict) -> dict:
    return _ui_sequence(rt, args.get("steps") or [], "sequence")


def h_vm_exec(rt: dict, args: dict) -> dict:
    result = rt["vm"].exec(
        str(args["command"]), timeout=int(args.get("timeout", 40)))
    return json_result(result)


def h_vm_push(rt: dict, args: dict) -> dict:
    return json_result(rt["vm"].push(
        [str(p) for p in args.get("local_paths") or []],
        str(args.get("guest_dir") or ""),
        str(args.get("post_exec") or ""),
    ))


def h_vm_pull(rt: dict, args: dict) -> dict:
    return json_result(rt["vm"].pull(
        [str(p) for p in args.get("paths") or []],
        str(args.get("dest_dir") or ""),
    ))


def h_vm_logs(rt: dict, args: dict) -> dict:
    text = rt["vm"].logs(
        source=str(args.get("source", "smack")),
        tail=int(args.get("tail", 60)),
        grep=str(args.get("grep") or ""),
        unit=str(args.get("unit") or ""),
    )
    return text_result(text)


def h_vm_checkpoint(rt: dict, args: dict) -> dict:
    return text_result(rt["vm"].checkpoint(
        str(args["action"]), str(args.get("tag") or "")))


def h_policy_run(rt: dict, args: dict) -> dict:
    return json_result(rt["vm"].policy_run(
        scenario=str(args.get("scenario") or ""),
        profile=str(args.get("profile", "conformance")),
        command=str(args.get("cmd") or ""),
        timeout=int(args.get("timeout", 300)),
        storage=str(args.get("storage", "flat")),
        state=str(args.get("state") or ""),
        screenshot=_bool_arg(args, "screenshot"),
        rootfs=str(args.get("rootfs") or ""),
        kernel=str(args.get("kernel", "auto")),
        tools=str(args.get("tools") or ""),
        usb=str(args.get("usb") or ""),
        audit=_bool_arg(args, "audit"),
    ))


def h_policy_check(rt: dict, args: dict) -> dict:
    return text_result(rt["vm"].policy_check_run(str(args["run"])))


def h_policy_runs(rt: dict, args: dict) -> dict:
    return text_result(rt["vm"].policy_runs(limit=int(args.get("limit", 10))))


def h_policy_doctor(rt: dict, args: dict) -> dict:
    return text_result(rt["vm"].policy_doctor())


def h_car_status(rt: dict, args: dict) -> dict:
    wait = int(args.get("wait", 0))
    deadline = time.time() + max(0, min(wait, 120))
    while True:
        status = rt["car"].status()
        if status.get("ok") or time.time() >= deadline:
            return json_result(status)
        time.sleep(3)


def h_car_screenshot(rt: dict, args: dict) -> dict:
    image = rt["car"].screenshot(wait=int(args.get("wait", 0)))
    meta = (f"car {image['bytes']} bytes PNG; evidence={image.get('evidence')}")
    if image.get("warning"):
        meta += f"\nWARNING: {image['warning']}"
    return image_result(meta, image["data"], image.get("mimeType", "image/png"))


def h_car_logs(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].logs(
        source=str(args.get("source", "system")),
        lines=int(args.get("lines", 120)),
    ))


def h_car_read(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].read(
        str(args["path"]), max_bytes=int(args.get("max_bytes", 0))))


def h_car_list(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].list_dir(str(args["path"])))


def h_car_pull(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].pull(str(args["path"])))


def h_car_inventory(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].inventory(
        confirm=str(args.get("confirm") or "") == "CAR"))


def h_car_exec(rt: dict, args: dict) -> dict:
    timeout = max(5, min(int(args.get("timeout", 30)), 120))
    return json_result(rt["car"].exec_readonly(
        str(args["command"]), timeout=timeout))


def h_car_pkg(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].pkg(
        action=str(args["action"]),
        package=str(args.get("package") or ""),
        limit=int(args.get("limit", 20)),
        host=str(args.get("host") or ""),
    ))


def h_car_prepare(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].prepare(
        str(args["operation"]), args.get("params") or {}))


def h_car_apply(rt: dict, args: dict) -> dict:
    return json_result(rt["car"].apply(str(args["token"])))


# ---------------------------------------------------------------------------
# Tool schemas
# ---------------------------------------------------------------------------

def _obj(properties: dict, required: list[str] | None = None) -> dict:
    return {
        "type": "object",
        "properties": properties,
        "required": required or [],
        "additionalProperties": False,
    }


TOOLS = [
    {
        "name": "scourge_status",
        "description": ("First call. Reports the configured VM bench, the "
                        "tools/vm policy lane and the car/configured SSH route reachability, "
                        "plus recent MCP audit entries."),
        "inputSchema": _obj({}),
        "handler": h_status,
    },
    {
        "name": "scourge_doctor",
        "description": ("Capability checklist: config, bench, controller, "
                        "policy harness, configured car SSH route, car port and host key."),
        "inputSchema": _obj({}),
        "handler": h_doctor,
    },
    {
        "name": "vm_start",
        "description": ("Start the stock-init VM. Defaults match the owner's "
                        "car: UNECE=0, profile 'car'. Requires the one-time "
                        "bench host controller install."),
        "inputSchema": _obj({
            "fresh": {"type": "boolean"},
            "navi": {"type": "boolean", "default": True},
            "unece": {"type": "integer", "enum": [0, 1], "default": 0},
            "profile": {"type": "string", "default": "car"},
            "wait_ready": {"type": "boolean", "default": True},
            "wait_timeout": {"type": "integer", "minimum": 10, "maximum": 180},
            "screenshot": {"type": "boolean", "default": False},
        }),
        "handler": h_vm_start,
    },
    {
        "name": "vm_stop",
        "description": "Stop the stock-init VM through the bench controller.",
        "inputSchema": _obj({}),
        "handler": h_vm_stop,
    },
    {
        "name": "vm_status",
        "description": "Bench VM state, QEMU/socket health and profile presence.",
        "inputSchema": _obj({}),
        "handler": h_vm_status,
    },
    {
        "name": "vm_screenshot",
        "description": ("Capture the 1920x720 bench framebuffer inline. Use "
                        "grid=true to find tap coordinates, crop=[x,y,w,h] to zoom."),
        "inputSchema": _obj({
            "format": {"type": "string", "enum": ["jpeg", "png"], "default": "jpeg"},
            "quality": {"type": "integer", "minimum": 1, "maximum": 100},
            "grid": {"type": "boolean"},
            "grid_step": {"type": "integer", "minimum": 20, "maximum": 400},
            "crop": {"type": "array", "items": {"type": "integer"}, "minItems": 4, "maxItems": 4},
            "max_width": {"type": "integer", "minimum": 0, "maximum": 1920},
        }),
        "handler": h_vm_screenshot,
    },
    {
        "name": "vm_tap",
        "description": "Tap a bench screen coordinate, wait, and return a screenshot.",
        "inputSchema": _obj({
            "x": {"type": "integer", "minimum": 0, "maximum": 1919},
            "y": {"type": "integer", "minimum": 0, "maximum": 719},
            "hold_ms": {"type": "integer", "minimum": 20, "maximum": 2000},
            "wait_ms": {"type": "integer", "minimum": 0, "maximum": 10000},
            "screenshot": {"type": "boolean", "default": True},
        }, ["x", "y"]),
        "handler": h_vm_tap,
    },
    {
        "name": "vm_swipe",
        "description": "Swipe/drag on the bench touchscreen and return a screenshot.",
        "inputSchema": _obj({
            "x1": {"type": "integer"}, "y1": {"type": "integer"},
            "x2": {"type": "integer"}, "y2": {"type": "integer"},
            "duration_ms": {"type": "integer", "minimum": 50, "maximum": 3000},
            "wait_ms": {"type": "integer", "minimum": 0, "maximum": 10000},
            "screenshot": {"type": "boolean", "default": True},
        }, ["x1", "y1", "x2", "y2"]),
        "handler": h_vm_swipe,
    },
    {
        "name": "vm_hwkey",
        "description": "Press a bench faceplate hardware key (home, map, nav, radio, media, setup...).",
        "inputSchema": _obj({
            "key": {"type": "string"},
            "long": {"type": "boolean"},
            "wait_ms": {"type": "integer", "minimum": 0, "maximum": 10000},
            "screenshot": {"type": "boolean", "default": True},
        }, ["key"]),
        "handler": h_vm_hwkey,
    },
    {
        "name": "vm_sequence",
        "description": ("Batch bench UI steps in one round-trip. Ops: tap, swipe, "
                        "hwkey, qcode, wait, shot, exec."),
        "inputSchema": _obj({
            "steps": {"type": "array", "items": {"type": "object"}},
        }, ["steps"]),
        "handler": h_vm_sequence,
    },
    {
        "name": "vm_exec",
        "description": ("Run a command in the bench guest observer shell. "
                        "Lexically blocks kmsg/LayerManagerControl and shell "
                        "expansion; a pushed script can still contain anything."),
        "inputSchema": _obj({
            "command": {"type": "string"},
            "timeout": {"type": "integer", "minimum": 5, "maximum": 120, "default": 40},
        }, ["command"]),
        "handler": h_vm_exec,
    },
    {
        "name": "vm_push",
        "description": ("Push host files into the bench guest under /rw_data, "
                        "/tmp, /log_data or /run. Applies the Smack floor label."),
        "inputSchema": _obj({
            "local_paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
            "guest_dir": {"type": "string"},
            "post_exec": {"type": "string"},
        }, ["local_paths", "guest_dir"]),
        "handler": h_vm_push,
    },
    {
        "name": "vm_pull",
        "description": "Pull bench guest files or directories to a host directory.",
        "inputSchema": _obj({
            "paths": {"type": "array", "items": {"type": "string"}, "minItems": 1},
            "dest_dir": {"type": "string"},
        }, ["paths", "dest_dir"]),
        "handler": h_vm_pull,
    },
    {
        "name": "vm_logs",
        "description": "Read bench diagnostics: smack, dmesg, systemd, mcu, serial, boothealth, vm, dlt.",
        "inputSchema": _obj({
            "source": {"type": "string", "enum": ["smack", "dmesg", "systemd", "mcu", "serial", "boothealth", "vm", "dlt"], "default": "smack"},
            "tail": {"type": "integer", "minimum": 1, "maximum": 500},
            "grep": {"type": "string"},
            "unit": {"type": "string"},
        }),
        "handler": h_vm_logs,
    },
    {
        "name": "vm_checkpoint",
        "description": "Save/load/list/delete a bench QEMU live checkpoint.",
        "inputSchema": _obj({
            "action": {"type": "string", "enum": ["save", "load", "list", "delete"]},
            "tag": {"type": "string"},
        }, ["action"]),
        "handler": h_vm_checkpoint,
    },
    {
        "name": "scourge_run",
        "description": ("Run a first-party tools/vm scenario (Mode V policy or "
                        "Mode C graphics) and return the result verdict and checks."),
        "inputSchema": _obj({
            "scenario": {"type": "string"},
            "profile": {"type": "string", "enum": ["conformance", "research"], "default": "conformance"},
            "cmd": {"type": "string"},
            "timeout": {"type": "integer", "minimum": 30, "maximum": 900},
            "storage": {"type": "string", "enum": ["flat", "split"], "default": "flat"},
            "state": {"type": "string"},
            "screenshot": {"type": "boolean"},
            "rootfs": {"type": "string"},
            "kernel": {"type": "string", "enum": ["auto", "vendor", "compat", "bzimage", "vmlinux"], "default": "auto"},
            "tools": {"type": "string"},
            "usb": {"type": "string"},
            "audit": {"type": "boolean"},
        }),
        "handler": h_policy_run,
    },
    {
        "name": "scourge_check_run",
        "description": "Validate one tools/vm run result against the result schema.",
        "inputSchema": _obj({"run": {"type": "string"}}, ["run"]),
        "handler": h_policy_check,
    },
    {
        "name": "scourge_runs",
        "description": "List recent tools/vm runs.",
        "inputSchema": _obj({"limit": {"type": "integer", "minimum": 1, "maximum": 50}}),
        "handler": h_policy_runs,
    },
    {
        "name": "scourge_policy_doctor",
        "description": "Run the tools/vm doctor (graphics, scenarios, profiles).",
        "inputSchema": _obj({}),
        "handler": h_policy_doctor,
    },
    {
        "name": "car_status",
        "description": ("Car status over the configured SSH route (Pi usb0/UDC/ARP/port "
                        "when using the Pi jumpbox): identity, version, failed units, "
                        "disk pressure, manager and packages."),
        "inputSchema": _obj({"wait": {"type": "integer", "minimum": 0, "maximum": 120}}),
        "handler": h_car_status,
    },
    {
        "name": "car_screenshot",
        "description": "Capture the live car 1920x720 screen inline via weston-screenshooter.",
        "inputSchema": _obj({
            "wait": {"type": "integer", "minimum": 0, "maximum": 120},
        }),
        "handler": h_car_screenshot,
    },
    {
        "name": "car_logs",
        "description": "Read car logs: system journal, dmesg, scourged, audit, manager.",
        "inputSchema": _obj({
            "source": {"type": "string", "enum": ["system", "dmesg", "scourged", "audit", "manager"], "default": "system"},
            "lines": {"type": "integer", "minimum": 1, "maximum": 500},
        }),
        "handler": h_car_logs,
    },
    {
        "name": "car_read",
        "description": ("Read an allowlisted car file. The deny list blocks SSH/keys "
                        "and manager state; /log_data may still contain private data, "
                        "and binary output is returned unredacted."),
        "inputSchema": _obj({
            "path": {"type": "string"},
            "max_bytes": {"type": "integer", "minimum": 1, "maximum": 262144},
        }, ["path"]),
        "handler": h_car_read,
    },
    {
        "name": "car_list",
        "description": "List an allowlisted car directory.",
        "inputSchema": _obj({"path": {"type": "string"}}, ["path"]),
        "handler": h_car_list,
    },
    {
        "name": "car_pull",
        "description": ("Pull an allowlisted car file or directory into local evidence. "
                        "/log_data may contain private data; treat pulls as sensitive."),
        "inputSchema": _obj({"path": {"type": "string"}}, ["path"]),
        "handler": h_car_pull,
    },
    {
        "name": "car_inventory",
        "description": ("Run the first-party read-only car inventory script and save "
                        "it locally. Requires explicit owner approval: pass confirm='CAR'."),
        "inputSchema": _obj({
            "confirm": {"type": "string", "enum": ["CAR"]},
        }, ["confirm"]),
        "handler": h_car_inventory,
    },
    {
        "name": "car_exec",
        "description": ("Run a strictly read-only, allowlisted car command. "
                        "Shell metacharacters and writes are rejected."),
        "inputSchema": _obj({
            "command": {"type": "string"},
            "timeout": {"type": "integer", "minimum": 5, "maximum": 120},
        }, ["command"]),
        "handler": h_car_exec,
    },
    {
        "name": "car_pkg",
        "description": ("Read-only scourge-pkg access: list, status, verify, "
                        "audit, self status, registry."),
        "inputSchema": _obj({
            "action": {"type": "string", "enum": ["list", "status", "verify", "audit", "self", "registry"]},
            "package": {"type": "string"},
            "limit": {"type": "integer", "minimum": 1, "maximum": 500},
            "host": {"type": "string", "enum": ["tweaks", "network"]},
        }, ["action"]),
        "handler": h_car_pkg,
    },
    {
        "name": "car_prepare",
        "description": ("Prepare an exact car write and return a 120 s single-use "
                        "token. Show the summary to the owner and get explicit "
                        "approval before car_apply. Requires SCOURGE_CAR_MODE=apply "
                        "(recovery for rollback/recover)."),
        "inputSchema": _obj({
            "operation": {"type": "string", "enum": ["push", "app_restart", "pkg_apply", "pkg_healthcheck", "pkg_recover", "pkg_rollback"]},
            "params": {"type": "object"},
        }, ["operation"]),
        "handler": h_car_prepare,
    },
    {
        "name": "car_apply",
        "description": "Execute exactly the operation prepared by car_prepare, using its token.",
        "inputSchema": _obj({"token": {"type": "string"}}, ["token"]),
        "handler": h_car_apply,
    },
]

TOOL_MAP = {tool["name"]: tool for tool in TOOLS}


# ---------------------------------------------------------------------------
# JSON-RPC loop
# ---------------------------------------------------------------------------

def write_msg(message: dict) -> None:
    sys.stdout.write(json.dumps(message, separators=(",", ":"), ensure_ascii=True) + "\n")
    sys.stdout.flush()


def handle_request(rt: dict, request: dict) -> dict | None:
    if not isinstance(request, dict):
        return {"jsonrpc": "2.0", "id": None,
                "error": {"code": -32600, "message": "Invalid Request"}}
    method = request.get("method")
    request_id = request.get("id")
    params = request.get("params")
    if params is None:
        params = {}
    if not isinstance(params, dict):
        return {"jsonrpc": "2.0", "id": request_id,
                "error": {"code": -32602, "message": "params must be an object"}}
    if request_id is None:
        return None
    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": request_id,
            "result": {
                "protocolVersion": params.get("protocolVersion") or PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "scourge", "version": "0.1.0"},
            },
        }
    if method == "ping":
        return {"jsonrpc": "2.0", "id": request_id, "result": {}}
    if method == "tools/list":
        return {
            "jsonrpc": "2.0",
            "id": request_id,
            "result": {
                "tools": [
                    {"name": t["name"], "description": t["description"],
                     "inputSchema": t["inputSchema"]}
                    for t in TOOLS
                ]
            },
        }
    if method == "tools/call":
        name = params.get("name")
        if not isinstance(name, str):
            return {"jsonrpc": "2.0", "id": request_id,
                    "error": {"code": -32602,
                              "message": "tool name must be a string"}}
        arguments = params.get("arguments") or {}
        if not isinstance(arguments, dict):
            return {"jsonrpc": "2.0", "id": request_id,
                    "error": {"code": -32602,
                              "message": "arguments must be an object"}}
        tool = TOOL_MAP.get(name)
        if not tool:
            return {
                "jsonrpc": "2.0", "id": request_id,
                "error": {"code": -32601, "message": f"Unknown tool: {name}"},
            }
        try:
            result = tool["handler"](rt, arguments)
        except ToolError as exc:
            result = error_result(redact(str(exc)), redact(exc.hint))
        except Exception as exc:  # keep the server alive and the message safe
            result = error_result(
                f"tool {name} failed: {redact(str(exc))}")
        try:
            rt["evidence"].audit({
                "event": "tool.call", "tool": name,
                "ok": not bool(result.get("isError")),
            })
        except Exception:
            pass
        return {"jsonrpc": "2.0", "id": request_id, "result": result}
    return {
        "jsonrpc": "2.0", "id": request_id,
        "error": {"code": -32601, "message": f"Method not found: {method}"},
    }


def main() -> int:
    try:
        config = load_config()
        config_error = ""
    except ConfigError as exc:
        config = Config()
        config_error = str(exc)
    runtime = build_runtime(config)
    if config_error:
        sys.stderr.write(f"scourge-mcp: configuration error: {config_error}\n")
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            request = json.loads(line)
        except json.JSONDecodeError as exc:
            sys.stderr.write(f"scourge-mcp: invalid JSON-RPC input: {exc}\n")
            continue
        response = handle_request(runtime, request)
        if response is not None:
            write_msg(response)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
