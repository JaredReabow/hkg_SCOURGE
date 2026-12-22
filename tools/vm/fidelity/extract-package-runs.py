#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Extract package-run sidecars from a VM run's serial log.

The guest lifecycle runner writes each sidecar to the writable fixture
namespace and emits it as ``P32_SIDECAR_B64 <case> <base64>`` on the console.
This helper decodes those lines to ``package-result-<case>.json`` in the run
directory and validates every document with the P5.8 contract before it is
quoted.

Fail-closed rules:
- a serial with no ``P32_SIDECAR_B64`` line is an error even without
  ``--require``: this helper validates evidence, not an empty no-op;
- a document is written only after its JSON parses, its own ``case`` equals the
  marker case, and the contract validation passes;
- the write is a temp file in the output directory followed by ``os.replace``,
  so a pre-existing symlink at the destination is replaced, never followed.

Usage:
  python3 -B tools/vm/fidelity/extract-package-runs.py runs/<id>
  python3 -B tools/vm/fidelity/extract-package-runs.py runs/<id>/serial.log \\
      --output-dir /tmp/sidecars --require migrate-battery-synthetic --json
"""
from __future__ import annotations

import argparse
import base64
import binascii
import json
import os
import re
import sys
import tempfile
from pathlib import Path

VM = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(VM))

from harness.package_result import CASE_RE, check_package_result  # noqa: E402

MARKER = 'P32_SIDECAR_B64'
B64_RE = re.compile(r'[A-Za-z0-9+/=]+\Z')


def _resolve_serial(path: Path) -> Path:
    if path.is_dir():
        return path / 'serial.log'
    return path


def _extract(serial: Path) -> tuple[dict[str, bytes], list[str]]:
    """Return ``case -> raw JSON bytes`` and extraction problems."""
    try:
        text = serial.read_text(errors='replace')
    except OSError as exc:
        return {}, [f'cannot read {serial}: {exc}']
    lines = text.splitlines()
    found: dict[str, bytes] = {}
    problems: list[str] = []
    for index, line in enumerate(lines):
        if MARKER not in line:
            continue
        rest = line.split(MARKER, 1)[1].strip()
        if not rest:
            problems.append(f'{serial}: empty {MARKER} line {index + 1}')
            continue
        parts = rest.split(None, 1)
        if len(parts) != 2:
            problems.append(f'{serial}: malformed {MARKER} line {index + 1}')
            continue
        case, encoded = parts
        if not CASE_RE.fullmatch(case):
            problems.append(f'{serial}: unsafe sidecar case {case!r}')
            continue
        # A console may wrap a long line. Consume continuation lines that are
        # pure base64 so a wrapped document still decodes; the next guest line
        # (HARNESS_CHECK, another P32 marker, a note) is not pure base64.
        cursor = index + 1
        while cursor < len(lines):
            extra = lines[cursor].strip()
            if not extra or not B64_RE.fullmatch(extra):
                break
            encoded += extra
            cursor += 1
        try:
            raw = base64.b64decode(encoded, validate=True)
        except (binascii.Error, ValueError) as exc:
            problems.append(f'{serial}: sidecar {case} is not valid base64: {exc}')
            continue
        if case in found:
            problems.append(f'{serial}: duplicate sidecar case {case}')
            continue
        found[case] = raw
    if not found and not problems:
        problems.append(f'{serial}: no {MARKER} sidecars found')
    return found, problems


def _write_document(out_dir: Path, case: str, raw: bytes) -> str | None:
    """Write one validated document; return a problem string or ``None``.

    The temp file lives in the output directory, and ``os.replace`` replaces
    the destination entry itself. A symlink planted at the destination is
    therefore replaced, never followed outside the directory.
    """
    path = out_dir / f'package-result-{case}.json'
    tmp_path: Path | None = None
    try:
        out_dir.mkdir(parents=True, exist_ok=True)
        handle = tempfile.NamedTemporaryFile(
            mode='wb', dir=out_dir, prefix=f'.package-result-{case}-',
            suffix='.tmp', delete=False)
        tmp_path = Path(handle.name)
        with handle:
            handle.write(raw if raw.endswith(b'\n') else raw + b'\n')
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp_path, path)
        return None
    except OSError as exc:
        if tmp_path is not None:
            try:
                tmp_path.unlink()
            except OSError:
                pass
        return f'cannot write sidecar {case}: {exc}'


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('serial', type=Path,
                        help='serial.log or a run directory containing it')
    parser.add_argument('--output-dir', type=Path, default=None,
                        help='where to write package-result-<case>.json '
                             '(default: the run directory)')
    parser.add_argument('--require', action='append', default=[], metavar='CASE',
                        help='fail unless this case was extracted (repeatable)')
    parser.add_argument('--json', action='store_true',
                        help='emit a machine-readable summary')
    args = parser.parse_args()

    serial = _resolve_serial(args.serial)
    out_dir = args.output_dir or serial.parent
    found, problems = _extract(serial)
    entries = []
    missing = [case for case in args.require if case not in found]
    for case in sorted(found):
        raw = found[case]
        try:
            data = json.loads(raw)
        except (UnicodeDecodeError, json.JSONDecodeError) as exc:
            entries.append({'case': case, 'path': None, 'ok': False,
                            'problems': [f'invalid JSON: {exc}'],
                            'result': None, 'car_validated': None})
            continue
        if not isinstance(data, dict):
            entries.append({'case': case, 'path': None, 'ok': False,
                            'problems': ['document is not a JSON object'],
                            'result': None, 'car_validated': None})
            continue
        document_case = data.get('case')
        if document_case != case:
            entries.append({
                'case': case,
                'path': None,
                'ok': False,
                'problems': [f'document case {document_case!r} does not match '
                             f'marker case {case!r}'],
                'result': data.get('result'),
                'car_validated': data.get('car_validated'),
            })
            continue
        validation = check_package_result(data)
        if not validation['ok']:
            entries.append({
                'case': case,
                'path': None,
                'ok': False,
                'problems': validation['problems'],
                'result': data.get('result'),
                'car_validated': data.get('car_validated'),
            })
            continue
        write_problem = _write_document(out_dir, case, raw)
        if write_problem:
            entries.append({'case': case, 'path': None, 'ok': False,
                            'problems': [write_problem],
                            'result': data.get('result'),
                            'car_validated': data.get('car_validated')})
            continue
        entries.append({
            'case': case,
            'path': str(out_dir / f'package-result-{case}.json'),
            'ok': True,
            'problems': [],
            'result': data.get('result'),
            'car_validated': data.get('car_validated'),
        })
    ok = not problems and not missing and all(
        entry['ok'] for entry in entries)
    summary = {
        'ok': ok,
        'serial': str(serial),
        'output_dir': str(out_dir),
        'extracted': entries,
        'missing': missing,
        'problems': problems,
    }
    if args.json:
        print(json.dumps(summary, indent=2))
    else:
        for entry in entries:
            state = 'PASS' if entry['ok'] else 'FAIL'
            print(f'{state} {entry["case"]} result={entry["result"]} '
                  f'car_validated={entry["car_validated"]} '
                  f'path={entry["path"]}')
            for problem in entry['problems']:
                print(f'  - {problem}')
        for case in missing:
            print(f'MISSING {case}')
        for problem in problems:
            print(f'ERROR {problem}')
        print(f'{len(entries)} extracted, {len(missing)} missing, '
              f'{len(problems)} extraction problems')
    return 0 if ok else 1


if __name__ == '__main__':
    sys.exit(main())
