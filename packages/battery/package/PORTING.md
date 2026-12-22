# Porting the Battery package to its own repository

This package is intended for a **personal private repository under
`nickles-lee`**. Prefer private; use public only if a private repository is
unavailable. Never create or push to an organization-owned repository. This
workstream does not create or push a repository.

## What the private repository must carry

Copy these first-party files (or their maintained equivalents) with the
package:

- `AGENTS.md` and the project working rules.
- `README.md` (this package's status/build/test instructions).
- `SPEC.md` (the Battery app functional/electrical specification).
- `LICENSE` (AGPL-3.0-only, including the Section 7 additional terms).
- `NOTICE` (project attribution and the no-vendor-bytes statement).
- SPDX headers on every newly added source/script/unit file.
- The policy gate and hooks (`scripts/policy_check.py`, `.gitignore`, and the
  git hook installer) or an equivalent checked-in gate.
- The tests (`packages/battery/package/tests/` and the Battery app tests).
- A signed bundle produced by `build_bundle.py`; keep the signing seed offline
  and record only the key ID/public-key fingerprint with the release.

Do **not** carry or commit:

- `input/`, `work/`, `out/`, `third_party/`, firmware images, OEM/vendor
  binaries, or generated `config/update_gates.json`.
- Signing seeds, TE2 key material, credentials, LAN details, or owner data.
- OEM-derived Battery QML/backup variants. The legacy priors are hashes only.

## Release shape

- Package id `battery`, lineage `scourge.battery`, class `app`, scope
  `package`.
- Adapter paths only; no shared HomeScreen QML patch.
- The unit is package-owned; the legacy unit is adoption prior.
- `/rw_data/battery` is owner data and is never purged.
- The vendor CANService copy is hash-pinned and never shipped as a payload.
- Mark the repository and every release **WIP** until VM and car evidence
  exists for the exact artifact; the only car-validated battery behaviour is
  the 2026-12-08 preheat run (READY/gear 5). Battery 1.0.2 is offline/VM-only
  and was not deployed or car-validated; 2.0.0 has only a 2026-12-16 WIP
  deployment smoke (basic status/feed checks). Legacy USB routes
  are deprecated for new installs (`docs/38-installation-and-migration.md`).

## Before landing any commit

Run the policy checks and the package tests. An agent-made commit or merge
needs the AGENTS rule 11 independent DeepSeek V4.1 Flash-Max review; record
`Second-Opinion: <reviewer model> — PASS`. Do not bypass a failed gate or the
known Phase 1A vendor-copy parser blocker.
