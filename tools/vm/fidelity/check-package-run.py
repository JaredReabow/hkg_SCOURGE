#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Validate package-run evidence sidecars before they are quoted.

Usage:
  python3 -B tools/vm/fidelity/check-package-run.py <result.json> [...]
  python3 -B tools/vm/fidelity/check-package-run.py --json runs/*/package-*.json

A sidecar is valid only when the frozen plan's P5.8 contract holds: the result
is PASS/BLOCKED/FAIL as defined by its checks and errors, ``car_validated`` is
exactly false, digests agree where both sides are present, and no absolute host
path or secret/OEM material is embedded. This runner never executes firmware.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

VM = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(VM))

from harness.package_result import RESULT_VALUES, load_package_result  # noqa: E402


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('results', nargs='+', type=Path, metavar='RESULT',
                        help='package-run sidecar JSON file(s)')
    parser.add_argument('--json', action='store_true',
                        help='emit a machine-readable summary')
    args = parser.parse_args()

    entries = []
    for path in args.results:
        data, validation = load_package_result(path)
        entry = {
            'path': str(path),
            'ok': validation['ok'],
            'problems': validation['problems'],
        }
        if data is not None:
            entry['case'] = data.get('case')
            entry['result'] = data.get('result')
        entries.append(entry)

    invalid = [entry for entry in entries if not entry['ok']]
    if args.json:
        print(json.dumps({
            'ok': not invalid,
            'checked': len(entries),
            'invalid': len(invalid),
            'results': entries,
        }, indent=2))
    else:
        for entry in entries:
            state = 'PASS' if entry['ok'] else 'FAIL'
            case = entry.get('case') or '-'
            verdict = entry.get('result') or '-'
            print(f'{state} {entry["path"]} case={case} result={verdict}')
            for problem in entry['problems']:
                print(f'  - {problem}')
        allowed = '/'.join(RESULT_VALUES)
        print(f'{len(entries) - len(invalid)}/{len(entries)} valid '
              f'(result must be {allowed}; car_validated must be false)')
    return 0 if not invalid else 1


if __name__ == '__main__':
    sys.exit(main())
