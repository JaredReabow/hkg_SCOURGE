#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Set an exact prior hash in a built one-file upgrade bundle.

The committed manifest is the fresh-install variant (`prior: absent`). An
upgrade bundle is produced by the build script with this helper so the
manager can verify the currently installed file before replacing it. This
script is only for the output bundle; never run it on the source manifest.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

SHA_RE = re.compile(r"^[0-9a-f]{64}$")


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, required=True)
    parser.add_argument("--sha256", required=True)
    args = parser.parse_args(argv)
    if not SHA_RE.fullmatch(args.sha256):
        print("error: --sha256 must be 64 lowercase hex characters", file=sys.stderr)
        return 2
    try:
        manifest = json.loads(args.manifest.read_text())
    except (OSError, json.JSONDecodeError) as exc:
        print(f"error: cannot read {args.manifest}: {exc}", file=sys.stderr)
        return 2
    files = manifest.get("files")
    if not isinstance(files, list) or len(files) != 1:
        print(
            "error: this helper only supports a one-file package bundle",
            file=sys.stderr,
        )
        return 2
    files[0]["prior"] = {"kind": "sha256", "value": args.sha256}
    args.manifest.write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"upgrade prior: {args.sha256[:16]}…")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
