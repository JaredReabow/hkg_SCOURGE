#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Generate the Battery schema-2 manifest without signing.

This is the refresh entry point after the Battery App branch lands: rebuild
the daemon, rerun this script, and inspect the new hashes. The bundle builder
calls the same code and adds the signature/checksums.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from build_bundle import main  # noqa: E402

if __name__ == "__main__":
    raise SystemExit(main(["--manifest-only", *sys.argv[1:]]))
