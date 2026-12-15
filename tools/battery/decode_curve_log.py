#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Decode SCOURGE Battery compact preheat/charge curve logs (.sbc).

The daemon writes append-only change records on the logging partition
(/log_data/scourge/battery by default).  This tool reads those files without
modifying them, verifies the footer checksum when present, and prints either
a summary, JSON, or one row per emitted record.

Usage:
  python3 tools/battery/decode_curve_log.py FILE [--json|--summary]
"""
from __future__ import annotations

import argparse
import json
import struct
import sys
from pathlib import Path

MAGIC = b"SBCL"
VERSION = 1
KIND = {1: "preheat", 2: "charge"}

MASK_TEMP = 0x01
MASK_AMBIENT = 0x02
MASK_HEAT = 0x04
MASK_PRECOND = 0x08
MASK_SOC = 0x10
MASK_CHARGE_KW = 0x20
MASK_FLAGS = 0x40

FLAG_AMBIENT_VALID = 0x0001
FLAG_HEAT_VALID = 0x0002
FLAG_HEAT_TRUSTED = 0x0004
FLAG_CHARGING = 0x0008
FLAG_CHARGE_KW_VALID = 0x0010
FLAG_PRECOND_ACTIVE = 0x0020
FLAG_BATT_VALID = 0x0040
FLAG_SOC_VALID = 0x0080

END_REASON = {
    0: "normal",
    1: "target",
    2: "inactive",
    3: "shutdown",
    4: "interrupted",
    5: "cap",
}

EVENT = {
    1: "start",
    2: "heater_on",
    3: "heater_off",
    4: "target_reached",
    5: "charge_start",
    6: "charge_stop",
    7: "restart",
}

FNV_OFFSET = 2166136261
FNV_PRIME = 16777619


def fnv1a32(data: bytes) -> int:
    value = FNV_OFFSET
    for byte in data:
        value ^= byte
        value = (value * FNV_PRIME) & 0xFFFFFFFF
    return value


def read_varint(data: bytes, offset: int) -> tuple[int, int]:
    value = 0
    shift = 0
    while offset < len(data) and shift < 64:
        byte = data[offset]
        offset += 1
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return value, offset
        shift += 7
    raise ValueError("truncated varint")


def decode_bytes(data: bytes, name: str = "<memory>") -> dict:
    """Decode bytes, treating any torn tail as an incomplete session."""
    if len(data) < 32 or data[:4] != MAGIC:
        raise ValueError(f"{name}: not a curve log")
    version, kind = data[4], data[5]
    if version != VERSION or kind not in KIND:
        raise ValueError(f"{name}: unsupported version/kind {version}/{kind}")
    wall_start, mono_start, seq = struct.unpack_from("<QQQ", data, 8)
    offset = 32
    last_mono = mono_start
    state = {
        "temp_c": 0,
        "ambient_c": 0.0,
        "heat_w": 0,
        "precond_raw": 0,
        "soc_pct": 0.0,
        "charge_kw": 0.0,
        "flags": 0,
    }
    samples: list[dict] = []
    events: list[dict] = []
    footer: dict | None = None
    size = len(data)
    try:
        while offset < size:
            record_type = data[offset]
            offset += 1
            try:
                dt, offset = read_varint(data, offset)
            except ValueError:
                break
            last_mono += dt
            elapsed_s = round((last_mono - mono_start) / 1000.0, 1)
            if record_type == 0:
                if offset >= size:
                    break
                mask = data[offset]
                offset += 1
                if mask & MASK_TEMP:
                    if offset + 1 > size:
                        break
                    state["temp_c"] = struct.unpack_from("<b", data, offset)[0]
                    offset += 1
                if mask & MASK_AMBIENT:
                    if offset + 2 > size:
                        break
                    state["ambient_c"] = struct.unpack_from("<h", data, offset)[0] / 10.0
                    offset += 2
                if mask & MASK_HEAT:
                    if offset + 2 > size:
                        break
                    state["heat_w"] = struct.unpack_from("<H", data, offset)[0]
                    offset += 2
                if mask & MASK_PRECOND:
                    if offset + 1 > size:
                        break
                    state["precond_raw"] = data[offset]
                    offset += 1
                if mask & MASK_SOC:
                    if offset + 2 > size:
                        break
                    state["soc_pct"] = struct.unpack_from("<H", data, offset)[0] / 10.0
                    offset += 2
                if mask & MASK_CHARGE_KW:
                    if offset + 2 > size:
                        break
                    state["charge_kw"] = struct.unpack_from("<H", data, offset)[0] / 10.0
                    offset += 2
                if mask & MASK_FLAGS:
                    if offset + 2 > size:
                        break
                    state["flags"] = struct.unpack_from("<H", data, offset)[0]
                    offset += 2
                samples.append({"t_s": elapsed_s, "mono_ms": last_mono, **state})
            elif record_type == 1:
                if offset + 2 > size:
                    break
                code, detail = data[offset], data[offset + 1]
                offset += 2
                events.append(
                    {
                        "t_s": elapsed_s,
                        "mono_ms": last_mono,
                        "code": code,
                        "event": EVENT.get(code, f"event_{code}"),
                        "detail": detail,
                    }
                )
            elif record_type == 2:
                if offset + 38 > size:
                    break
                checksum_offset = offset + 34
                (
                    wall_end,
                    mono_end,
                    reason,
                    complete_flag,
                    start_temp,
                    end_temp,
                    start_soc_dpct,
                    end_soc_dpct,
                    energy_wh,
                    peak_power,
                    records,
                    stored_checksum,
                ) = struct.unpack_from("<QQBBbbHHIHII", data, offset)
                offset += 38
                calculated = fnv1a32(data[:checksum_offset])
                footer = {
                    "wall_end_ms": wall_end,
                    "mono_end_ms": mono_end,
                    "end_reason": END_REASON.get(reason, f"reason_{reason}"),
                    "complete": bool(complete_flag) and calculated == stored_checksum,
                    "checksum_ok": calculated == stored_checksum,
                    "checksum": stored_checksum,
                    "start_temp_c": start_temp,
                    "end_temp_c": end_temp,
                    "start_soc_pct": start_soc_dpct / 10.0,
                    "end_soc_pct": end_soc_dpct / 10.0,
                    "energy_wh": energy_wh,
                    "peak_power": peak_power / 10.0 if kind == 2 else float(peak_power),
                    "peak_unit": "kW" if kind == 2 else "W",
                    "records": records,
                }
                if not footer["complete"]:
                    footer = None
                break
            else:
                break
    except (struct.error, IndexError):
        # A torn tail is evidence of an interrupted session, not a crash.
        pass
    return {
        "path": name,
        "kind": KIND[kind],
        "version": version,
        "seq": seq,
        "wall_start_ms": wall_start,
        "mono_start_ms": mono_start,
        "bytes": len(data),
        "samples": samples,
        "events": events,
        "footer": footer,
        "complete": bool(footer and footer["complete"]),
    }


def decode_file(path: Path) -> dict:
    return decode_bytes(path.read_bytes(), str(path))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("path", type=Path)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--json", action="store_true", help="print full JSON")
    group.add_argument("--summary", action="store_true", help="print summary only")
    args = parser.parse_args()
    try:
        doc = decode_file(args.path)
    except (OSError, ValueError, struct.error) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(doc, indent=2))
        return 0
    if args.summary:
        footer = doc["footer"] or {}
        print(f"{doc['kind']} {args.path.name}: {doc['bytes']} bytes, "
              f"{len(doc['samples'])} samples, {len(doc['events'])} events, "
              f"complete={doc['complete']}")
        if footer:
            print(f"  {footer['start_temp_c']} -> {footer['end_temp_c']} C, "
                  f"SoC {footer['start_soc_pct']} -> {footer['end_soc_pct']}%, "
                  f"energy {footer['energy_wh']} Wh, peak "
                  f"{footer['peak_power']} {footer['peak_unit']}, "
                  f"reason={footer['end_reason']}")
        return 0
    print("t_s\ttemp_c\tambient_c\theat_w\tprecond_raw\tsoc_pct\tcharge_kw\tflags")
    for row in doc["samples"]:
        print(f"{row['t_s']}\t{row['temp_c']}\t{row['ambient_c']:.1f}\t"
              f"{row['heat_w']}\t{row['precond_raw']}\t{row['soc_pct']:.1f}\t"
              f"{row['charge_kw']:.1f}\t{row['flags']}")
    for event in doc["events"]:
        print(f"# event t={event['t_s']} {event['event']} detail={event['detail']}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
