#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Ed25519 manifest.sig helper compatible with the manager envelope.

The manager verifies `{"alg":"ed25519","key_id":...,"signature":<hex>}` over
the exact manifest.json bytes. This builder-side helper uses OpenSSL so the
package build does not need the Rust manager present.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path


def run(command: list[str]) -> bytes:
    result = subprocess.run(command, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, check=False)
    if result.returncode != 0:
        raise SystemExit(f"openssl failed: {' '.join(command)}\n"
                         f"{result.stderr.decode(errors='replace')}")
    return result.stdout


def public_hex(private_key: Path) -> str:
    der = run(["openssl", "pkey", "-in", str(private_key), "-pubout",
               "-outform", "DER"])
    if len(der) < 32:
        raise SystemExit("unexpected Ed25519 public key encoding")
    return der[-32:].hex()


def sign(manifest: Path, key: Path, key_id: str, out: Path) -> str:
    with tempfile.TemporaryDirectory(prefix="wifi-sign-") as directory:
        raw = Path(directory) / "sig.bin"
        run(["openssl", "pkeyutl", "-sign", "-inkey", str(key), "-rawin",
             "-in", str(manifest), "-out", str(raw)])
        signature = raw.read_bytes().hex()
    envelope = {"alg": "ed25519", "key_id": key_id, "signature": signature}
    out.write_text(json.dumps(envelope, indent=2, sort_keys=True) + "\n",
                   encoding="utf-8")
    return public_hex(key)


def verify(manifest: Path, key_id: str, pub: Path, sig: Path) -> None:
    envelope = json.loads(sig.read_text(encoding="utf-8"))
    if envelope.get("alg") != "ed25519":
        raise SystemExit("manifest.sig is not ed25519")
    if envelope.get("key_id") != key_id:
        raise SystemExit("manifest.sig key_id does not match")
    with tempfile.TemporaryDirectory(prefix="wifi-verify-") as directory:
        raw = Path(directory) / "sig.bin"
        raw.write_bytes(bytes.fromhex(envelope["signature"]))
        run(["openssl", "pkeyutl", "-verify", "-pubin", "-inkey", str(pub),
             "-rawin", "-in", str(manifest), "-sigfile", str(raw)])


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="command", required=True)
    signer = sub.add_parser("sign")
    signer.add_argument("--manifest", type=Path, required=True)
    signer.add_argument("--key", type=Path, required=True)
    signer.add_argument("--key-id", required=True)
    signer.add_argument("--out", type=Path, required=True)
    verifier = sub.add_parser("verify")
    verifier.add_argument("--manifest", type=Path, required=True)
    verifier.add_argument("--key-id", required=True)
    verifier.add_argument("--pub", type=Path, required=True)
    verifier.add_argument("--sig", type=Path, required=True)
    args = ap.parse_args()
    if args.command == "sign":
        pub = sign(args.manifest, args.key, args.key_id, args.out)
        print(pub)
        return 0
    verify(args.manifest, args.key_id, args.pub, args.sig)
    print("signature verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())
