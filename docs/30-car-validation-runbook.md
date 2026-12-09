# 30 — Car-online validation runbook (V0.8/V0.9 packages)

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware
`NE_E.EUR.S5W_L.001.001.260128` (EU), theme `qml_eco3.0`.

**Status: executable runbook, host-only preparation. Not car-validated.** This
document and `tools/car-day/` describe and check the first package-manager
on-car run. They do not execute anything on a car and do not claim car
validation. The owner's own parked, off-road vehicle only (docs/12). The
supported car-validated install remains the stage-1 build-5 runbook
(docs/03–docs/05); this lane is separate and WIP.

## 1. Scope and authorization

In scope: install and verify the eight TS6 packages on a freshly flashed
V0.8/V0.9 image:

`tweaks-core`, `tweaks` (host), `tweaks-night-mode`, `tweaks-deep-red`,
`tweaks-disclaimer`, `tweaks-auto-dst`, `tweaks-ota-block`, `reboot`.

Out of scope and deliberately excluded:

- **Signing.** Bundle signing, key generation, trust-key provisioning and
  release publication are outside this runbook. Signed bundles are supplied
  externally by Package Management/release tooling.
- **The production adapter host.** The five
  `component/scourge-adapter/*.qml` files are platform-owned and image-baked
  (docs/25 §3): they are a platform prerequisite supplied by the fresh-root
  V0.8/V0.9 image, not something this package runbook builds, patches or
  validates. No adapter vendor-Qt or car validation is claimed here. The host
  must be present because the §6 tile/page checks depend on it; the preflight
  fails if any of the five files is missing.
- The Network page loader (still WIP, not part of this run).
- Legacy monolith migration (`tweaks_split_migrate.py`). This is a fresh-root
  install, not an upgrade of a stock/legacy Tweaks install.
- `sigfree` and every firmware/rootfs patch path.

**Car validation is blocked if the signed bundles or their trust key are
absent.** Do not substitute `--allow-unsigned` on a car. Do not sign or create
keys on the car.

## 2. Inputs

| Input | Supplied by | Notes |
|---|---|---|
| Fresh-root V0.8/V0.9 image | Package Management | Flashed before this run; record its image hash. Not built here. |
| Adapter host QML | Fresh-root image | The five platform-owned files under `<HomeScreen>/component/scourge-adapter/`: `AdapterRegistry.qml`, `AdapterLayout.qml`, `AdapterLane.qml`, `AdapterTile.qml`, `AdapterPageHost.qml`. A prerequisite, not validated by this run (docs/25 §3); the preflight fails if one is missing. |
| Eight signed bundles | External release tooling | Each directory has `manifest.json`, `manifest.sig` and `payload/`. |
| Trust public key | Owner/release process | Provisioned under `/rw_data/scourge/trust/<key-id>.pub` before planning. Never commit it. |
| OEM Home layout capture | Owner | `/rw_data/scourge/ui/oem_layout.json`; the adapter/layout allocator reads it. |
| OEM capture validator | This repo | `packages/manager/scripts/oem_layout.py`; the car-side preflight needs it for schema validation when `python3` exists. Copy it to `/app/share/scourge/scripts/oem_layout.py` or set `SCOURGE_OEM_VALIDATOR`. |
| `/rw_data` backup | Owner | Manager backups under `/rw_data/scourge/backups`, or a documented reflash plan. |
| Evidence template | This repo | `tools/car-day/evidence-template.md`, copied outside git for the run. |

The image hash, bundle hashes and trust key ID are evidence, not secrets. Do
not record keys, credentials, SSIDs or personal paths in the evidence file.

## 3. Preflight (read-only, repeatable)

Run on the car through the owner-approved root channel (docs/23). The exact
host/user/port is owner-supplied; do not hardcode or publish it.

```sh
ssh <car-user>@<car-host> 'sh -s' < tools/car-day/preflight.sh
```

The script never writes to the car. It checks the firmware string, target and
HomeScreen roots, the five adapter-host QML files, manager health at
`127.0.0.1:8094`, `scourge-pkg list --json`, installed receipts, free
bytes/inodes, `AppUpgrade`/`AppScomoDM`, the Park gate, `/rw_data` backup
presence, `oem_layout.json` (non-empty, plus a schema check), the adapter pair
and contribution registry hashes, and the boot ID. Every `FAIL` is a stop.
Warnings are recorded in the evidence file and accepted explicitly.

The adapter-host check is presence only: it proves the fresh-root image
carries the platform files the tiles/pages need, not that the host behaves
correctly. Adapter behavior is not validated by this runbook (§1).

`PENDING` is a third status: the check could not run on this side. It does not
fail the script, but it is not validation either — record it and resolve it
before the action it guards (for the OEM capture, before the first apply). Today the only `PENDING` is the `oem_layout.json` schema
check when `python3` is absent: copy the capture off the car and run
`python3 packages/manager/scripts/oem_layout.py --validate <capture>`
host-side. The preflight's `sha256` belongs to the car file; the copy you
validate must have the same hash, so the host-side verdict applies to it.

When `python3` exists, the schema check runs on the car. The validator is
found through `SCOURGE_OEM_VALIDATOR`, then
`/app/share/scourge/scripts/oem_layout.py`, then the repo-relative
`packages/manager/scripts/oem_layout.py` when the script starts from a
checkout. With `python3` present but no validator reachable, the check is a
`FAIL`, not a skip: a non-empty capture is not a validated capture.

`/rw_data/scourge/ui/layout.json` and `ui/registry.json` are published by the
manager on apply. The preflight records `sha256/layout.json` and
`sha256/registry.json`. Before any package is installed they are labelled
`not yet published` (a warning); once `scourge-pkg list --json` or
`state/installed` shows a package, either file missing is a `FAIL`.

Record the full output verbatim in the evidence file.

## 4. Install order

Order is dependency-driven, not cosmetic:

1. `tweaks-core` — provides `tweaks.core`, the privileged 8091 backend.
2. `tweaks` — host tile/page; requires `tweaks.core@1`.
3. `tweaks-night-mode`, `tweaks-deep-red`, `tweaks-disclaimer`,
   `tweaks-auto-dst`, `tweaks-ota-block` — each requires both
   `ui.host.tweaks@1` and `tweaks.core@1`.
4. `reboot` — independent: no requires, own 8092 daemon, own data.

Run the per-package plan/consent/apply/verify loop below in that order. Do not
batch the first run: the plan and receipt of each package are evidence.

## 5. Plan, consent, apply, verify

For each bundle, on the car:

```sh
# 1. Plan. Read the whole JSON: files, services, warnings, trust, plan_id,
#    consent_fp. No mutation.
scourge-pkg plan <bundle-dir> --json

# 2. Consent. Accept every Hard warning by its exact ID; there is no
#    wildcard. An H1 warning also needs --confirm-h1. Pass the consent_fp
#    from step 1.
scourge-pkg apply <bundle-dir> --approve \
    --consent-fp <consent_fp> \
    --accept-warning <hard-warning-id> \
    [--confirm-h1]

# 3. Verify. Keep both JSON documents as evidence.
scourge-pkg status <package-id> --json
scourge-pkg verify <package-id> --json
```

Rules:

- A changed plan, bundle, trust decision, registry revision, firmware, Park or
  live state clears consent. Re-plan; never reuse a stale `consent_fp`.
- A plan with a mechanical conflict (duplicate destination/tile/control,
  missing capability, ownership/prior-hash mismatch) has no override. Stop.
- `start: "try"` service failures are Soft warnings in the receipt; record
  them. A `require` failure rolls the transaction back; stop and report.
- Keep the `plan_id`, `consent_fp`, accepted warning IDs and receipt for every
  package.
- Do not continue past an unexplained `verify` failure.

The shipped CLI applies synchronously. The detached job API exists
(`POST /jobs`) but is not required for this runbook; if used, poll `GET
/jobs/{id}` to completion and record the job document.

## 6. One parked clean reboot

After all eight packages verify:

1. Confirm the car is in Park and no update process is running.
2. Reboot once through the normal UI (Settings or the Reboot page). Do not
   pull the battery or use the pinhole as the normal path.
3. Wait for a clean shutdown and power-on; record the new boot ID.
4. Re-run the preflight and record it.
5. Verify persistence: `scourge-pkg list --json`, `status`/`verify` for every
   package, `GET /health`, `GET /vehicle`, `GET /layout/rev`, and the
   `tweaks-core`/`reboot` services on 8091/8092.
6. Confirm one Tweaks tile and one Reboot tile, and that tapping each opens
   the correct page. This exercises the image-supplied adapter host; it does
   not validate the host itself (§1). Capture parked screenshots only.

A second reboot is allowed only to reproduce a specific failure; record it.

## 7. Tweaks/Reboot independence

Non-destructive evidence on the first run:

- `reboot` has no `requires`; it is installed and started independently.
- The Reboot page talks only to `127.0.0.1:8092`; the Tweaks host talks to
  `8091`.
- Removing Tweaks must not stop the Reboot daemon; removing Reboot must not
  stop Tweaks.

A destructive independence proof (removing the Tweaks chain and checking
Reboot, then reinstalling) needs a separate explicit owner approval and a
fresh plan/consent for every removal. It is not part of the first install.
Record both directions if it is performed.

## 8. Rollback

Choose one and record it before applying anything:

- **Package rollback:** `scourge-pkg remove <package-id> --approve` in reverse
  install order (`reboot`, modules, host, `tweaks-core`). Each removal restores
  the receipt's prior files/services. Removing a required provider is blocked;
  remove dependants first.
- **Image rollback:** reflash the supplied V0.8/V0.9 image and restore the
  `/rw_data` backup. This is the fallback when a transaction is incomplete or
  the manager reports a rollback-incomplete state.

Do not use an old monolith Tweaks restore stick: the split has no `replaces`
fan-out to the legacy package, and the legacy restore path is not a supported
rollback here. A rollback-incomplete state is reported loudly and is never
called success.

## 9. Evidence capture

Copy `tools/car-day/evidence-template.md` to a local, gitignored path and fill
it during the run. Attach:

- the preflight output before install and after the reboot;
- every plan JSON, consent fingerprint, accepted warning ID and receipt;
- `status`/`verify` JSON for all eight packages;
- service states and the `sha256/layout.json`, `sha256/registry.json` and
  contribution registry hashes;
- parked screenshots with filenames and hashes;
- boot IDs and the image/bundle hashes.

No OEM captures, keys, credentials, SSIDs, LAN details or absolute host paths
in git. Screenshots and logs stay local until the owner approves publication.

## 10. Stop conditions

Stop, do not improvise, on any of:

- a preflight `FAIL`, an unknown firmware string, or a missing/invalid
  `oem_layout.json` (the schema check is part of the gate), a missing signed
  bundle, `manifest.sig` or trust key;
- an unresolved `PENDING` before the action it guards: validate the copied
  capture host-side before the first apply and record the result, not at
  sign-off only;
- a bundle whose plan trust result is `unsigned` (a car run needs
  `signed:<key-id>`); never substitute `--allow-unsigned` on a car;
- `AppUpgrade`/`AppScomoDM` running, a vehicle that is not freshly Parked, or
  free space/inode shortfall;
- a plan showing an unexpected file/destination, a hash/prior mismatch, a
  duplicate tile/control, a missing capability or an unaccepted Hard warning;
- a stale `409 stale_plan`, an apply failure, a rollback-incomplete state or a
  service that should be `require`-active but is not;
- a registry/layout revision or hash that changes without an expected
  transaction;
- a boot that is not clean, or a post-reboot package/service that does not
  come back;
- any request to bypass a gate, use `--allow-unsigned`, or publish secrets,
  keys or OEM material.

Report the failure with the evidence collected so far. A failed gate is a
stop, not a workaround.
