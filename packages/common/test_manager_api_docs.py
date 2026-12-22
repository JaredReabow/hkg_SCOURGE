#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Keep the documented manager API and the shipped router in agreement.

Parses the status table in ``docs/25-package-platform.md`` §2.8 and the
router in ``packages/manager/crates/scourged/src/lib.rs``. A route documented
as shipped must exist; a route documented as planned must not exist; a route
documented as refused must map to the router's fixed-status refusal stub; and
the three sets must cover the router exactly. Also checks that docs/26 marks
the control-write route as not served.

Run directly:

    python3 packages/common/test_manager_api_docs.py
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DOCS_25 = ROOT / "docs" / "25-package-platform.md"
DOCS_26 = ROOT / "docs" / "26-ui-contributions.md"
ROUTER = ROOT / "packages/manager/crates/scourged/src/lib.rs"

DOC_ROW = re.compile(
    r"^\|\s*`(GET|POST|DELETE)`\s*\|\s*`([^`]+)`\s*\|\s*"
    r"(shipped|planned|refused)\s*\|(.*)\|\s*$")
ROUTE = re.compile(r'\(\s*"(GET|POST|DELETE)"\s*,\s*"(/[^"]*)"\s*\)')
PREFIX_ROUTE = re.compile(
    r'\(\s*"(GET|POST|DELETE)"\s*,\s*path\s*\)\s*if\s*'
    r'path\.starts_with\("([^"]+)"\)')
# `if req.path.starts_with("/jobs/") && req.method == "DELETE" { return
#  Ok(Response::error(405, ...)) }` — a deliberate refusal, not a route.
REFUSAL = re.compile(
    r'req\.path\.starts_with\("([^"]+)"\)\s*&&\s*req\.method\s*==\s*'
    r'"(GET|POST|DELETE)"\s*\{\s*return\s+Ok\(\s*Response::error\(\s*'
    r'(\d{3})',
    re.S)


def normalise(path: str) -> str:
    path = path.split("?", 1)[0]
    path = path.replace("<id>", "{id}")
    return path.rstrip("/") or path


def documented() -> tuple[set[tuple[str, str]], set[tuple[str, str]],
                          set[tuple[str, str]], list[str]]:
    shipped: set[tuple[str, str]] = set()
    planned: set[tuple[str, str]] = set()
    refused: set[tuple[str, str]] = set()
    problems: list[str] = []
    for line in DOCS_25.read_text(encoding="utf-8").splitlines():
        match = DOC_ROW.match(line)
        if not match:
            continue
        method, path, status, notes = match.groups()
        key = (method, normalise(path))
        if status == "shipped":
            if key in shipped:
                problems.append(f"docs/25 duplicates shipped route {key}")
            shipped.add(key)
        elif status == "refused":
            if "405" not in notes:
                problems.append(
                    f"docs/25 refused route {key} must state the 405 status")
            if key in refused:
                problems.append(f"docs/25 duplicates refused route {key}")
            refused.add(key)
        else:
            if "not served" not in notes.lower():
                problems.append(
                    f"docs/25 planned route {key} must say it is not served")
            if key in planned:
                problems.append(f"docs/25 duplicates planned route {key}")
            planned.add(key)
    if not shipped:
        problems.append("docs/25 §2.8 has no shipped route table")
    for key in sorted(shipped & planned):
        problems.append(f"docs/25 lists {key} as both shipped and planned")
    for key in sorted(shipped & refused):
        problems.append(f"docs/25 lists {key} as both shipped and refused")
    for key in sorted(planned & refused):
        problems.append(f"docs/25 lists {key} as both planned and refused")
    return shipped, planned, refused, problems


def shipped_routes() -> set[tuple[str, str]]:
    text = ROUTER.read_text(encoding="utf-8")
    routes = {(method, normalise(path)) for method, path in ROUTE.findall(text)}
    for method, prefix in PREFIX_ROUTE.findall(text):
        routes.add((method, normalise(prefix + "{id}")))
    return routes


def refused_routes() -> set[tuple[str, str, int]]:
    text = ROUTER.read_text(encoding="utf-8")
    return {(method, normalise(prefix + "{id}"), int(code))
            for prefix, method, code in REFUSAL.findall(text)}


def main() -> int:
    shipped_docs, planned_docs, refused_docs, problems = documented()
    code = shipped_routes()
    code_refused = refused_routes()
    for key in sorted(shipped_docs - code):
        problems.append(f"docs/25 says {key[0]} {key[1]} is shipped; router has no such route")
    for key in sorted(code - shipped_docs):
        problems.append(f"router serves {key[0]} {key[1]}; docs/25 ships table omits it")
    overlap = planned_docs & code
    for key in sorted(overlap):
        problems.append(f"docs/25 calls {key[0]} {key[1]} planned; router serves it")

    code_refused_keys = {(method, path) for method, path, _ in code_refused}
    for key in sorted(refused_docs - code_refused_keys):
        problems.append(
            f"docs/25 says {key[0]} {key[1]} is refused; router has no such refusal")
    for key in sorted(code_refused_keys - refused_docs):
        problems.append(
            f"router refuses {key[0]} {key[1]}; docs/25 does not list it as refused")
    for method, path, status in sorted(code_refused):
        if status != 405:
            problems.append(
                f"router refusal {method} {path} answers {status}, expected 405")

    docs26 = DOCS_26.read_text(encoding="utf-8")
    if "POST /ui/contributions/<id>" not in docs26:
        problems.append("docs/26 no longer names the control-write route")
    if "does not serve this mutating route yet" not in docs26:
        problems.append("docs/26 must mark the control-write route as not served")

    if problems:
        print("\n".join(f"FAIL: {problem}" for problem in problems),
              file=sys.stderr)
        return 1
    print(f"PASS: docs/25 §2.8 matches {len(code)} shipped routes, "
          f"{len(code_refused)} 405 refusal(s); "
          f"{len(planned_docs)} planned routes are not served")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
