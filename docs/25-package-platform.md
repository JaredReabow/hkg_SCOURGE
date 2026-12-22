# 25 — Package platform, HomeScreen adapter and package specification

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware `NE_E.EUR.S5W_L.001.001.260128` (EU).

**Status: WIP specification and implementation target. No package-manager path is
generally car-validated; the one-package `scourge-shot` install is recorded
below as single-package evidence.** The supported car-validated install remains
the stage-1 build 5 runbook in `docs/03`–`docs/05`. The stage-1 build-5
eleven-stub unsigned normal-USB update path is car-validated (`docs/17`); the
package-manager apply/repair path, `sigfree`, TOCTOU V0.7 and Unsigned V0.3 are
not car-validated as a path. TOCTOU V0.7 and Unsigned V0.3 are experimental,
VM-booted and not car-validated. Everything in this document is the target
design unless it explicitly says it is implemented and tested.

This document supersedes the former V0.7-focused `docs/25` text. The release
shapes are summarized here; detailed build evidence remains in the release
notes, git history and, where present, `config/v0.7.lock` /
`config/v0.3.lock`. This spec does not claim those locks are on `main` if they
are not.

**Release shapes (experimental unless stated):**

- **TOCTOU V0.7** — initial-root image with the manager, terminal, SCOURGE UI
  and image-baked `sigfree`; built, preflight-verified and VM-booted, not
  car-validated.
- **Unsigned V0.3** — normal-USB firmware package that layers the MICOM/log
  helper daemons onto the V0.7 base; built, preflight-verified and VM-booted,
  not car-validated.
- **Build 5** — the supported car-validated reference; it remains the default
  install runbook. **Build 6 (WIP)** is the current tree's all-locale
  `config/messages.json` builder and is not car-validated; it does not
  reproduce the build-5 hash table (`AGENTS.md` rule 5, `docs/38`).

The shared UI-contribution contract is defined in
`docs/26-ui-contributions.md`; §6 here summarizes the package side. The
manager implements schema 2 (with schema-1 compatibility for existing
fixtures), and the TS6 packages plus the WIP debloat/DLT packages ship
schema-2 manifests (sixteen manifests in the conformance fixture). The manager
and unsigned dev bundles have been exercised on the owner's car (historical
disclosure in docs/32; see `docs/38` §5); that is devloop evidence, not a
supported-release validation. The current tree
defaults to **build 6 WIP** (all-locale `config/messages.json`); build 5
remains the only car-validated firmware (`docs/03`, `docs/38`).

---

**2026-12-15 evidence.** The one-file `task` package `scourge-shot`
(`packages/scourge-shot`, v0.2.1) was planned and applied on the owner's car
with the unsigned H1 consent; the car's root-mode H1 was disclosed and
accepted for the transaction. The 0.1.x→0.2.1 upgrades used exact prior
hashes; the final receipt/audit is `ok`, and live capture, log_data
storage/100 MiB rotation and desktop pull were validated. The car applied the
**upgrade-bundle manifest** with exact prior hash (`sha256 381cc679…`); the
committed **fresh-install manifest** (`prior: absent`, `sha256 0b28af28…`) is
offline-gated only and was not the manifest car-tested. This is one utility
package's evidence, not a general validation of the manager apply/repair path.
Historical disclosure only: the CLI also needed the issue-#10
`SCOURGE_ASSUME_PARKED=1` development override for its local Park check while
parked and off-road; see `docs/32-car-devloop.md` and
`packages/scourge-shot/docs/STATUS.md`. That is not a procedure or a car
instruction; normal car runs require the fresh Park gate and signed bundles
(`docs/38` §2.4/§5).

## 1. Goals and non-goals

The package platform turns the legacy USB installers into managed packages that
can be inspected, installed, removed and rolled back without re-patching shared
HomeScreen QML.

Goals:

- Declarative package manifests with a stable schema, receipts and rollback.
- A platform-owned HomeScreen adapter; packages never rewrite the OEM QML.
- Exact legacy adoption; no best-effort overwrite of unknown owner changes.
- Clear trust/validation labels; no rounded-up “car-validated” claims.
- One package per feature where practical, including Tweaks and Reboot.
- A shared UI-contribution contract for settings hosts such as Tweaks and the
  planned Network host.
- Offline, VM and external-authentic-UI evidence separated by claim.

Non-goals for v1:

- Dynamic HomeScreen overflow pages or a fourth page.
- Drag-reorder or free/dock/full layout modes.
- Arbitrary package-provided root hooks or direct system writes.
- An online catalog, unattended updates or scheduled updates.
- Claiming car validation from host/VM evidence.

---

## 2. Package manager

The manager is a builder-side Rust workspace; the unit has no Rust toolchain.
The on-unit pieces are static-musl binaries installed under
`/app/share/scourge/bin`, with state under `/rw_data/scourge`.

| Component | Role |
|---|---|
| `scourged` | loopback HTTP API, package state, jobs, receipts |
| `scourge-pkg` | CLI: plan, apply, remove, adopt, verify, job, layout |
| `scourge-term` | local root-shell backend, parked-gated |
| `scourge-micomd` | MICOM broker, no grants until provisioned |
| `scourge-logd` | bounded local logger |

A package bundle is a directory with the following layout. A `.scpkg` archive
is an optional wrapper containing the same three entries; the pinned manifest
and payload hashes are the trust boundary, not the archive name. A
`manifest.sig`, when Package Management supplies one, adds key trust on top of
that pin.

```text
manifest.json
manifest.sig          # optional Ed25519 over manifest.json; Package Management key
payload/              # files referenced by the manifest
```

The manifest is data. A package cannot supply arbitrary install scripts. The
manager performs the enumerated operations and records a receipt. MICOM
requests carry forward from schema 1; grants are broker-side authorization
records, not a sandbox.

Bundles may carry an Ed25519 `manifest.sig` from a trusted key, or arrive
unsigned. The current phase-1 mode is **repo trust plus hash pinning, not
signing**: packages come from the owner's own repo/build, the manifest and
payload hashes are pinned, and the manager accepts an unsigned bundle only when
the owner passes `--allow-unsigned`. That flag is an explicit consent gate for
local testing, not a signing requirement: it needs no key, keyring or trust
store, and a missing `/rw_data/scourge/trust` directory is a normal state. An
unsigned bundle always carries the unsigned H1, whatever the trust label
(`unsigned` or `repo-trust`); only a verified signature (`signed:<key-id>`)
removes it. The receipt records the trust decision and the accepted warning
IDs. `status --json` and `GET /status` report it as `.installed.trust`,
never as a top-level field: a client must read the receipt's own decision,
not a re-derived guess.

Signing is **external to this workstream and out of scope here**: generating
`manifest.sig`, provisioning trust keys and publishing the signed release set
belong to Package Management (`docs/26`). The car runbook (`docs/33`) requires
the signed set for supported releases and does not authorize unsigned car
runs. The unsigned path is a host/VM-local devloop escape hatch
(`--allow-unsigned` consent gate above), not the supported package path and
not a car instruction. `docs/32-car-devloop.md` and
`packages/scourge-shot/docs/STATUS.md` retain the 2026-12-15 car record as
historical disclosure only (no override procedure).

### 2.1 Schema 2 manifest

Schema 2 is the target. The current WIP manager implements schema 2 and still
accepts schema-1 fixtures for compatibility. New packages and features use
schema 2. Schema-2-only fields are rejected on a schema-1 package, never
silently ignored or reinterpreted. Unknown safety-relevant fields are
rejected.
Registry publication, layout derivation, exact legacy adoption, atomic
`replaces` restoration and the WiFi namespace composite are implemented and
offline-tested; car validation remains pending. The documented contracts are
`packages/manager/contract/manifest-v2.schema.json` (package manifest) and
`packages/manager/contract/adoption-catalog-v2.schema.json` (legacy adoption
catalog); the Rust validator stays authoritative.

```json
{
  "schema": 2,
  "id": "example",
  "version": "1.0.0",
  "lineage": "scourge.example",
  "display_name": "Example",
  "description": "One sentence.",
  "class": "app",
  "scope": "package",
  "firmware": ["NE_E.EUR.S5W_L.001.001.260128"],
  "arch": ["x86_64"],
  "manager_min": "0.8.0",
  "protected": false,
  "removable": true,
  "requires_reboot": false,
  "ui": {
    "tiles": [
      {
        "tile_id": "example",
        "order": 60,
        "display_name": "Example",
        "tile_qml": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/example/Tile.qml",
        "page_qml": "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/example/Page.qml",
        "icon": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/example/assets/example_icon_n.png",
        "qml_generation": 1
      }
    ],
    "contributions": []
  },
  "relations": {
    "provides": [{"name": "example.service", "version": 1}],
    "requires": [],
    "conflicts": [],
    "replaces": []
  },
  "system_changes": [],
  "payload": [
    {"path": "bin/example", "sha256": "<64 hex>", "size": 12345}
  ],
  "files": [
    {
      "payload": "bin/example",
      "destination": "/app/share/scourge/packages/example/bin/example",
      "sha256": "<64 hex>",
      "size": 12345,
      "mode": 493,
      "uid": 0,
      "gid": 0,
      "prior": {"kind": "any_of", "values": ["<64 hex>", "<64 hex>"]}
    }
  ],
  "permissions": {"micom": []},
  "services": [],
  "data": [{"path": "/rw_data/example", "purge_on_remove": false}],
  "adopt": [],
  "validation": {
    "level": "offline-only",
    "facets": ["QML offscreen", "manager plan/apply"]
  }
}
```

`prior` is per file, not top-level:

- `{"kind": "absent"}` for a new destination;
- `{"kind": "sha256", "value": "<64 hex>"}` for one exact prior;
- `{"kind": "installed"}` for an upgrade proven by the package receipt; when no receipt records the package and the destination is absent it is accepted as a fresh-install `absent` prior (still refusing an existing unowned file).
- `{"kind": "any_of", "values": ["<64 hex>", "<64 hex>"]}` for complete known
  legacy variants of that file.

`any_of` lists complete known variants for a file. The planner verifies the
whole required inventory; it never accepts a mixed set of files from different
variants. A missing required file, an unknown extra managed file or a modified
owner-managed file stops the plan.

Required identity: `id` is lowercase `[a-z0-9.-]`, `lineage` is stable for the
package's lifetime. A receipt with the same `id` but a different `lineage` is a
mechanical identity conflict; it is never treated as an upgrade.

### 2.2 Class, scope and archetypes

`class` describes what the package is; `scope` describes what it may write.

| Field | Values |
|---|---|
| `class` | `app`, `mod`, `runtime`, `task`, `platform` |
| `scope` | `package`, `system` |

Public archetypes are presentation presets over those fields:

| Archetype | Shape | Examples |
|---|---|---|
| System Modification | `mod` + `scope: system`, no UI, enumerated `system_changes` | Sigfree |
| Standalone App | `app` + `scope: package`, one or more tiles, daemon in the same package | Battery, Reboot |
| Headless App/Utility | `runtime`/`task` + `scope: package`, no UI | Java runtime |
| Complex/Privileged App | `app` + `scope: package` or `system`, optional UI, relations, system changes | WiFi, Tweaks |
| Internal platform/meta | `platform`, protected, manager-owned | manager, adapter, Scourge UI |

`scope: package` restricts destinations to package-owned namespaces
(`/app/share/scourge/packages/<id>/`, the adapter `scourge-packages/<id>/`
paths, `/rw_data/<id>/`, and the package's own unit). `scope: system` permits
only the enumerated `system_changes` (plus the explicit §2.6.1 owner-directed
`tweaks-debloat-*` helper lane); it is never a blanket root permission.

### 2.3 Relations and conflicts

`relations` carries capability names, not arbitrary package dependencies:

- `provides`: capability name + integer version.
- `requires`: capability name + range; missing capability blocks.
- `conflicts`: capability name + kind + severity; exclusive conflicts block.
- `replaces`: installed package ID + range; replacement is always atomic and
  one-to-one.

A many-to-one legacy split (for example the old Tweaks monolith into host,
core, modules and Reboot) uses a composite migration, not a fan of `replaces`
edges. One-to-one identity takeovers (the WiFi pattern) use `replaces`.

Mechanical blocks have no override:

- duplicate destination, duplicate tile ID, duplicate package ID without
  `replaces`;
- duplicate control `(host, id)`;
- missing `requires` capability;
- exclusive capability held by another package;
- lineage mismatch;
- unknown `system_changes` kind;
- scope violation;
- prior hash mismatch or unknown managed file.

Hard warnings require per-warning consent; Soft warnings are disclosure only.
Severity is platform policy, not package-declared. A package may explain a
warning but cannot downgrade it.

### 2.4 Warnings and plan consent

A plan returns structured warnings:

```json
{
  "id": "warn-...",
  "code": "bundle.unsigned",
  "severity": "hard",
  "title": "Unsigned bundle",
  "body": "This bundle has no verified signature...",
  "changes": ["trust: unsigned"],
  "rollback": "No rollback is implied; trust is a property of the approved bundle.",
  "accept_required": true
}
```

`id` stays the generated transport identity (`warn-<hex>`, derived from the
family and affected paths). `code` is the stable name of the consequence and is
a public contract: `bundle.unsigned`, `catalog.unsigned` and
`remove.unsigned-bundle`. A coded warning is accepted by its code; a warning
without a code is accepted by its ID. Codes are never renamed, and a code that
resolves to a different warning expires consent.

The platform sets an `h1` flag for irreversible/destructive warnings; it is
not package-authored. An `h1` warning additionally requires the explicit,
boolean `--confirm-h1`; the flag is bare, so any value (`--confirm-h1 true`,
`--confirm-h1 yes`, `--confirm-h1=true`) is a usage error. Hard/H1 warnings
are platform-classified. Initial families: data loss or irreversibility,
security reduction (root mode, unsigned bundle), vendor/OEM conflict,
account/credential or namespace move, service outage above the platform
threshold, `replaces` of an installed package, and multi-step migrations. The
platform may add families; packages cannot downgrade them.

- Each Hard warning is accepted separately: `--accept-warning <code|id>` or
  `accept_warnings: ["<code>"]` plus `accepted_warning_ids: ["..."]` over HTTP.
  There is no wildcard or accept-all. Unknown, duplicate and ambiguous codes or
  IDs fail.
- Accepting a code records `AcceptedWarning { code, id }`; a warning without a
  code is recorded by its ID alone. Receipts and jobs carry the paired
  `accepted_warnings` audit record *and* the full `accepted_warning_ids` set
  (every pair's resolved ID plus every code-less ID), so a queued job
  revalidates exactly the acceptance the owner gave.
- The plan carries `plan_id`, `plan_sha256`, `registry_rev` and
  `consent_fp = sha256(canonical plan || bundle sha256 || trust decision ||
  registry_rev || hard warning IDs || accepted (code,id) pairs || target
  live-state identity)`.
- Apply requires the current `consent_fp` and every hard warning. Any plan,
  bundle, trust, registry, firmware, vehicle-park or relevant live-state change
  clears consent; a stale plan returns `409 stale_plan`.
- HTTP, CLI, USB and detached execution enforce the same paired acceptance list
  under the mutation lock against the approved bundle, trust decision and
  current state. A client UI check is not the control.
- Soft warnings are recorded in the receipt and never block. They have no
  accept control.
- Mechanical conflicts have no override; the only action is Close or change
  the plan.
- A state change mid-job is handled before the next mutation: abort and report,
  or fail closed if the transaction has already begun. Never auto-replay an
  ambiguous action.

### 2.5 Services

Service entries declare lifecycle, not arbitrary unit control:

```json
{
  "unit": "example-daemon.service",
  "enable": true,
  "start": "try",
  "runtime_control": false,
  "listen": [
    {"protocol": "tcp", "address": "127.0.0.1", "port": 9000, "scope": "loopback"}
  ]
}
```

- `enable`: install-time enablement. Failure is a transaction failure.
- `start`: `try` or `require`. `require` is the require-active behavior: a
  failure to become active rolls back the transaction. There is no separate
  `require_active` flag.
- `runtime_control`: the package may expose start/stop through the manager
  service-control API. The unit must belong to the package and the action is
  parked-gated server-side, except the documented `airplay` /
  `airplay-owner-override` Start exemption; Stop is not Park-gated.
- Capture the prior enabled/active state and restore it on rollback. A `try`
  failure records a Soft warning; the files and tile remain.
- Stop and removal treat the vendor systemd 225 `unknown` answer for an
  inactive static unit as down only at that confirmation point; Start does
  not accept it, and service/systemctl probes are deadline-bounded.
- A package may only control a unit it installs. Toggling an arbitrary vendor
  unit is a privileged action and is not expressed in a data-only manifest.
- `listen`: declared listeners, schema 2 only. `scope` defaults to `loopback`
  and a loopback declaration must name a loopback address (`127.0.0.0/8`,
  `::1`). Anything wider fails the plan unless it matches a pinned
  AirPlay/CarPlay **media** grant for that exact `(package, unit)`; the
  AirPlay control API stays loopback. A declaration is a request, never the
  enforcement: the runtime ruleset is rendered from the manager inventory, not
  from manifests. See `docs/28-daemon-network-policy.md`.

### 2.6 System changes

`system_changes` is an enumerated, platform-implemented set. Unknown kinds
block. The initial set:

| Kind | Use |
|---|---|
| `account-ensure` | create a package-owned account with explicit UID/GID/home |
| `account-rename` | one-time namespace migration with exact prior entries |
| `data-move` | atomic same-filesystem move with journal and rollback |
| `unit-replace` | stop/disable/install/enable a package-owned unit |
| `vendor-copy` | copy a hash-pinned vendor file to a package-owned path |
| `preserve-and-replace` | copy the vendor original before replacing a wrapper |
| `qml-replace` | replace enumerated vendor QML with a hash-gated package file |
| `file-retire` | remove exact known legacy files only |
| `home-ui-refresh` | manager-owned QML cache clear + AppHomeScreen restart |
| `wifi-namespace-migrate` | the fixed WiFi old→intermediate→new migration |

No arbitrary shell, no arbitrary path move, no patch chains. A package that
needs a new operation stops at `unknown-system-change`.

HomeScreen host files are **not** eligible for `qml-replace`, `file-retire`,
`vendor-copy` or `preserve-and-replace`. That includes
`QHMI_HomeScreenMain_Advanced.qml`, `QHMI_HomeScreenMain_Wide.qml`,
`Screen_HomeScreen_AllMenus.qml`, `Screen_HomeScreen_Submenu_Setup.qml`,
`QCustomizedMenuListAllowEmpty.qml`, the shared menu model and the adapter's
injected Loader host. The adapter is the only owner of HomeScreen integration;
packages use the adapter paths in §3.

#### 2.6.1 Owner-directed debloat helper lane (2026-12-16 amendment)

> **POTENTIALLY UNSTABLE / PARTLY TESTED (2026-12-18):** the seven
> `tweaks-debloat-*` packages and the new `tweaks-dlt` package are WIP. Host
> tests, manager plan/apply/remove, and limited parked-car toggle/restore
> checks passed, but a full seven-plugin car clean-boot has **not** validated.
> Treat these packages as potentially unstable; do not present them as
> car-validated or leave risky controls enabled when stability matters. The
> `preload` SIGSTOP pause gate that was observed to strand the boot splash is
> excluded from `main`; the pause-gate experiment and SBRIGATI research notes
> live only on the alternate research branch (`debloat/vm-test`).
>
> **BREAKS UI LOAD — DO NOT USE (2026-12-21):** `tweaks-debloat-systemd-tune`
> is marked **breaks UI load** and was uninstalled from the owner's car on
> 2026-12-21 (manager receipt/package absent, state tree cleaned, no tune
> drop-ins or generator edits left). Do not install or enable it; historical
> evidence below is superseded by this status.

The owner explicitly directed that all SCOURGE debloat work be persistent and
user-toggleable as Tweaks plugins covering the SBRIGATI Tier-1 and Tier-2
options, with exact original file/mode/xattr restoration on toggle-off and
uninstall (Tier 3 remains excluded). The enumerated `system_changes` set is
apply/remove-only and cannot express runtime toggles or restore-on-toggle-off,
so the platform contract is amended for this narrow lane only:

- Eligible packages are exactly the seven `tweaks-debloat-*` packages
  (`preload`, `dlt-throttle`, `home-qml`, `plugin-trim`, `smack-cache`,
  `ui-gate`, `systemd-tune`; `systemd-tune` is marked BREAKS UI LOAD and
  uninstalled from the owner's car 2026-12-21 — do not use it). They declare `scope: system`,
  `system_changes: []`, a schema-2 `ui.contributions@1` toggle control in
  group `Debloat` with `allow_driving: true` and `default: true` for the six
  non-systemd-tune packages while `systemd-tune` is **BREAKS UI LOAD — DO NOT
  USE**, `default: false`, and left off by core on fresh install; require both
  `tweaks.core@1` and `ui.host.tweaks@1`.
- `tweaks-core` is the privileged authority for `/rw_data/tweaks`; it owns the
  `/rw_data/tweaks/debloat/<short>/` state tree and delegates only that
  subtree to fixed-argv package helpers
  `/app/share/scourge/packages/<id>/bin/debloat-apply.sh enable|disable` on
  control changes and `$STATE/apply.sh disable` for uninstall reconciliation.
  No user input is passed into the helper argv, and no helper may execute a
  command requested by the UI or read arbitrary paths from a request. Core
  reconciles debloat only in its long-running daemon mode; the one-shot
  `--status`, `--set` and `--once` modes never invoke helpers or mutate
  debloat state. Helpers enforce strict payload identity, verify
  mode/ownership/xattrs, write atomic per-file/per-plugin markers, re-apply
  changed payloads, and reject an unverified restore before clearing a
  snapshot.
- Each helper must snapshot exact original bytes, mode, uid/gid and extended
  attributes under the core state tree before any write; refuse symlinks,
  foreign pre-existing drop-ins and unknown stock patterns/hashes; keep logs
  only under `/log_data`; preserve unrelated files/attributes; and restore
  exact originals on toggle-off/uninstall. The permitted target inventory is
  enumerated per package in `SPEC.md` (stock `/app/bin/AppLauncher.sh`,
  `/rw_data/applaunch-config.json`, `/rw_data/dlt/dlt.conf`, exact stock
  HomeScreen/ioniqapp QML patterns, six `/app/plugins/*.pluginspec` files,
  named systemd drop-ins for `smack-setup`, the UI gate and systemd tune, and
  six hash-pinned `/lib/systemd/system-generators/*` binaries replaced with
  executable no-op scripts). No OEM files, QML payloads, SBRIGATI code or
  third-party code are shipped.
- All other packages remain under the unamended `system_changes`,
  package-scope and HomeScreen-host rules. The helper lane does not authorize
  arbitrary package shell hooks, PID-1/esinit/FDE/fsck/fstab changes, or
  changes to `sinon`, `watchdogd`, network/firewall, audio, CarPlay or SMACK
  setup ordering (critical/UI paths are never gated or priority-tuned.
  `systemd-tune` is now marked **BREAKS UI LOAD — DO NOT USE** and uninstalled
  from the owner's car 2026-12-21; none of its drop-ins or generator
  replacements are active on the car).

### 2.7 Jobs, receipts and recovery

A mutating apply is a daemon-owned job:

- `POST /jobs` returns `202` + job ID immediately.
- `GET /jobs/{id}` returns state, phases, `completion_seq`, timestamps,
  receipt ID, changed/unchanged/rolled-back lists, soft warnings,
  `reboot_required`, `consent_fp` and `plan_id`.
- No cancel endpoint. One active mutating job at a time.
- Closing the UI does not stop the job. A persisted UI `last_seen_seq` makes
  “finished while away” a real state, not a missed toast.
- Durable intent is written and fsynced before the first mutation. Each step is
  journaled before and after; the receipt, grant, service state and registry
  commit coherently. Recovery rolls back a pending transaction on restart and
  fails closed while recovery is incomplete.
- One mutation guard at the core boundary owns `state/install.lock` for the
  whole operation; no inner path takes it again. A pending transaction or an
  unfinished recovery refuses every mutator (apply, remove, adoption, config,
  layout rebuild, service control, job accept/execute) with a stable code:
  HTTP 409 `transaction-pending` / `recovery-required`, `scourge-pkg` exit 17 /
  18 and the repair command `scourge-pkg recover`. There is no override flag.
  `state/recovery.marker` is written when recovery starts, keeps its reason
  when recovery does not verify, and is removed only by a verified recovery —
  never at start-up. `install.lock.owner` names the holder's PID, boot id and
  operation: a live PID is reported, never stolen, and after a reboot or PID
  reuse the boot id decides ownership.
- Rollback restores file bytes, modes, ownership, prior service state and
  package receipts. A rollback-incomplete state is a first-class failure and
  must be shown loudly; never claim success.
- Receipts record provenance (`manager`, `legacy-adopted`, `image-baked`),
  accepted warning IDs, changed/unchanged files, services, data and backup
  paths.
- Required acceptance cases include power loss between a mutation and journal
  completion, a stale queued job, retry after a committed transaction, and
  concurrent CLI/API mutation attempts. The current WIP journal ordering is not
  evidence of these guarantees; they are target gates.
- Preflight reports free bytes and inodes per filesystem, including the
  adoption/split snapshot, backups, logs and a reserve. A plan that cannot fit
  blocks with an exact shortfall; there is no override. Do not repeat the
  near-full `/rw_data` incident.

### 2.8 Manager API

Loopback-only, JSON, `state_revision` on every response. The table below is
the shipped `scourged` surface in
`packages/manager/crates/scourged/src/lib.rs`; `refused` rows are deliberate
refusals answered with a fixed status, and planned routes are listed
separately and are **not** served. `packages/common/test_manager_api_docs.py`
fails when this table and the router disagree.

| Method | Path | Status | Notes |
|---|---|---|---|
| `GET` | `/` | shipped | index text |
| `GET` | `/health` | shipped | liveness |
| `GET` | `/v1/health` | shipped | loopback control bridge health |
| `POST` | `/v1/control` | shipped | one-shot control capability mint |
| `POST` | `/v1/control/redeem` | shipped | single-use control capability redemption |
| `GET` | `/packages` | shipped | installed packages |
| `GET` | `/status?id=` | shipped | package receipt + verify |
| `GET` | `/plan?bundle=` | shipped | read-only plan view |
| `POST` | `/plan` | shipped | plan a bundle |
| `POST` | `/apply` | shipped | synchronous apply with consent |
| `POST` | `/migrate` | shipped | A2 migrate dry-run/apply with the same consent document |
| `POST` | `/jobs` | shipped | detached apply; `202` + job id |
| `GET` | `/jobs` | shipped | list jobs + `completion_seq` |
| `GET` | `/jobs/{id}` | shipped | job state |
| `POST` | `/ui/seen` | shipped | UI last-seen sequence |
| `GET` | `/ui/contributions?host=` | shipped | host registry (`tweaks`/`network`) |
| `GET` | `/netpolicy` | shipped | daemon network policy report |
| `GET` | `/layout/tiles` | shipped | adapter registry |
| `GET` | `/layout/rev` | shipped | registry revision |
| `POST` | `/layout/rebuild` | shipped | rebuild registry/layout |
| `GET` | `/config` | shipped | package mode/config |
| `POST` | `/config` | shipped | parked-gated config change |
| `GET` | `/vehicle` | shipped | `gear`, `known`, `age_ms`, `parked` |
| `GET` | `/receipts/last` | shipped | last receipt |
| `GET` | `/logs?source=` | shipped | bounded log tail |
| `POST` | `/logs/dump` | shipped | write a redacted support bundle under `/rw_data/scourge/support`; returns path/bytes/sha256/entries/redactions |
| `GET` | `/adopt?legacy_id=` | shipped | read-only adoption inventory |
| `POST` | `/adopt` | shipped | explicit adoption |
| `POST` | `/remove` | shipped | explicit removal |
| `POST` | `/service` | shipped | receipt-scoped runtime Start/Stop; `approve:true`, bounded deadline |
| `GET` | `/probe-smack` | shipped | read-only SMACK probe |
| `DELETE` | `/jobs/{id}` | refused | `405`; job cancellation is not supported |
| `POST` | `/ui/contributions/{id}` | planned | control write; not served |
| `GET` | `/trust` | planned | key listing; not served |
| `GET` | `/bundles` | planned | USB bundle picker; not served |

Planned routes stay in the specification but must not appear in a runbook or
UI as available behavior. `scourge-pkg` covers plan/apply/remove/adopt/migrate/
verify/layout/config/list/status/registry/transfer/source/netpolicy/audit/
support/recover/self today; `/trust` and `/bundles` have no CLI equivalent,
and `/service` and `/ui/contributions/{id}` are manager HTTP surfaces only.

Loopback is transport, not authorization. Most privileged mutations require
server-side owner authorization and a fresh trusted Park at execution under
the mutation lock (for example config changes, package apply/jobs/adopt/migrate
and runtime Start of packages other than AirPlay). The explicit owner-order
exception is `POST /service` Start for `airplay` and
`airplay-owner-override`, which skips the fresh Park check in `service.rs`;
Stop has no Park gate but still requires the receipt, guard and systemd. A QML
hold/`park_confirmed` is only a UI acknowledgement, and browser cross-origin
requests are rejected. The AirPlay exemption is actual runtime behavior, not a
safe-use instruction: installs, testing and use remain parked and off-road;
do not use AirPlay while driving (`docs/12`, `docs/27`).

### 2.9 Root mode, terminal and privileged UI

- Package execution mode is `permissioned` (default) or `root`, persisted in
  `/rw_data/scourge/config.json`. Root mode lifts MICOM grant enforcement and is
  a guardrail change, not a sandbox; it persists across reboot and must show a
  warning banner and boot notice. In this WIP build the manager requires an
  explicit owner confirmation and a fresh Park; a password/credential backend
  is not implemented, so the UI acknowledgement is not authentication.
- The local root terminal is a privileged owner tool, not a package control
  channel. It opens only with a parked-held acknowledgement and a server-side
  fresh Park check; `park_confirmed` from the client is not authoritative.
- The terminal closes immediately on leaving the page, foreground loss,
  Home/Star, a non-keyboard system popup or 5 minutes idle. The stock on-screen
  keyboard raises `AppHomeModel.sysPopupShowing`, so while the command field is
  focused (`terminalOskActive`) the stock root `isEnable` binding and the stock
  `dimBG` input shield are exempted by the overlay patchers; any other system
  popup still closes the shell. Start/end are audited; command output is not
  logged by default. The console emulates CR, backspace, line/screen erase and
  cursor moves and does not claim full-screen TUI support.
- Package UI is trusted code running with AppHomeScreen's privilege. Only
  owner-approved bundles (repo trust plus hash pinning; signing is external to
  this workstream and owned by Package Management, `docs/26`) may contribute
  UI. The manager's mutating API remains server-authorized;
  a package page cannot bypass the Park/consent gates (the documented AirPlay
  Start exemption is a server-side manager exception, not a page bypass).

---

## 3. HomeScreen adapter and layout

The adapter is platform-owned and image-baked. Packages never rewrite
`QHMI_HomeScreenMain_Advanced.qml`, the Wide QML, the AllMenus host or the
shared menu model.

Stable package paths (the manifest `tile_qml`/`page_qml` is authoritative):

```text
# one tile
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/<id>/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/<id>/Page.qml

# multiple tiles
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/<id>/tiles/<tile_id>/Tile.qml
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/<id>/pages/<tile_id>/Page.qml

# package-owned assets
/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/<id>/assets/
```

Tile contract:

```qml
Item {
    id: root
    signal activated()
    // adapter owns x, y, width, height, z and visible
}
```

Legacy bootstrap may accept `clicked()` during migration. A tile must not
write `AppHomeModel`, join the OEM grid model, or assume an absolute cell.

Page contract:

```qml
Item {
    id: root
    property bool requested: false
    // Optional; "allow" is honoured only when the manifest tile also has
    // allow_driving: true. Missing/unknown policy means "confirm".
    property string drivingPolicy: "confirm"
    function open() { requested = true }
    function close() { requested = false }
    visible: requested && !atOtherApp
}
```

Driving policy (optional, three-state):

- The manifest tile `allow_driving` false or absent is a hard block: the
  adapter keeps the page closed while `AppHomeModel.drivingRestriction` is
  true and shows the blocked warning pane. No page property can bypass it.
- Manifest `allow_driving: true` with the page `drivingPolicy` missing,
  unknown or `"confirm"` keeps the owner acknowledgement: the adapter loads
  the page, verifies the generation and then holds it behind the "Use while
  driving?" confirmation once per moving session.
- Manifest `allow_driving: true` and the loaded page declares
  `drivingPolicy: "allow"` opens directly in motion with no dialog and no
  per-session acknowledgement. This is the Battery page's owner-approved
  motion surface.
- The page policy is read only from the page item loaded for that exact
  entry/page after the generation handshake. A pending or late load, and a
  mid-drive restriction transition, re-check the policy before reveal; a
  confirm page is never shown without acknowledgement.

`open()` and `close()` are idempotent lifecycle hooks. The adapter owns the
clipped `y: 90`, `height: 630` viewport, the OEM-derived width, the input
shield and focus handoff. The adapter closes/suspends explicitly on foreground
loss, system popup, Back, screen/page change, `requestHomeByPP`, or a
page-specific driving policy; it never reopens on a late load completion. The
steering-wheel Home/Star key is a session-bus event QML never sees, so the
adapter has no Home/Star hook: a page that watches its own daemon can close the
host through the optional `closeRequested` signal. Current wiring: the Tweaks
and Reboot pages declare `closeRequested` for UI dismissal; the Battery page
watches a local `home_seq` but currently closes only its own page. Per-package
daemon wiring remains package work; Home/Star is not globally wired. The page
owns its content and error/unavailable states.

Registry and placement:

- Registry is derived from installed receipts plus the legacy catalog, not
  authored by packages. Publish one coherent generation; ignore orphan or
  corrupt entries; rebuild after an interrupted transaction.
- Each `ui.tiles` entry may declare `qml_generation` (integer, minimum `1`,
  default `1`). The registry publishes it verbatim; the tile and page QML must
  declare `property int qmlGeneration` equal to it, and the adapter keeps
  "activation pending" on a mismatch. Bump the field with the QML change so a
  same-URL reload can be verified rather than assumed.
- Sort exactly `(order, package_id, tile_id)`.
- Place into the first free cell across the captured OEM pages; compact
  after removal. No persistent coordinates.
- No dynamic overflow page. If all cells are full, place the tile in the
  explicit SCOURGE All Apps fallback list. If the AllMenus host patch is
  missing, block only when a tile would actually overflow; if every tile fits,
  record a Soft warning and show “fallback unavailable” in Layout.
- OEM tiles are never moved. No drag/rearrange participation. Recompute free
  cells after OEM edits.
- Registry writes are atomic and bump `revision`; a revision change must
  trigger a verified generation reload or a successful process/QML cache
  refresh. A same-URL reload is not assumed. On failure report “installed,
  activation pending,” not success.
- `home-ui-refresh@1` clears the Qt QML caches under `/root/.cache` and
  `/tmp`, then restarts AppHomeScreen through the running AppLauncher
  (terminate + launch app 11, using the launcher's own session environment).
  There is no hard dependency: a missing launcher or `dbus-send` records a
  Soft warning and the transaction continues; the layout still survives a
  reboot.
- Basic home is unsupported for custom tiles. Advanced and All Apps
  reachability must be tested at 1280 and 1920; the current baseline is the
  target evidence matrix in §8, not a car-validated claim.

---

## 4. Legacy adoption and replaces

Legacy packages have no manager receipt. `scourge-pkg adopt` is a separate
bookkeeping action against an owner-installed catalog
(`legacy_catalog.json`, **schema 2**, contract:
`packages/manager/contract/adoption-catalog-v2.schema.json`):

1. Detect a platform-catalogued legacy ID. Schema 1 catalogs (per-file
   `any_of` hashes) are rejected with a clear error; they are not upgraded.
   `legacy_id` and `package` are one path component each —
   `^[a-z0-9][a-z0-9.-]{0,63}$`, no `..`, no leading or trailing `.`/`-`,
   never `.` or `..` — because `package` names `backups/<package>`; a
   duplicate `(legacy_id, package)` pair is rejected like any other duplicate.
   Removal re-checks the same rule independently before it deletes
   `backups/<id>`: the path must be a direct child of `backups/`, so a crafted
   receipt id can never widen the delete.
2. Match one **complete captured set**. Every file the set declares must exist
   with the exact sha256, size and mode; exactly one set may match. Zero
   complete sets, two matching sets, or files mixed from different sets stop
   adoption. There is no hash cross-product and no "any known hash" match.
   Because external files live outside the inventory walk, a selected set is
   also checked against every other set's `external_files`: one present means a
   mixed inventory, not a match. Owner data is listed but not hash-gated and
   never part of the set match.
3. The inventory is a directory under `/rw_data`, never `/app` and never
   `/rw_data` itself. Adopt `external_files` only by exact path/hash/size/mode,
   and only as exact `/etc/systemd/system/<unit>` paths — the generic managed
   allowlist (`/usr`, `/var`, `/home`, `/opt`) is not an adoption surface. The
   `service` field and every external file must be a plain systemd unit name
   (`^[A-Za-z0-9:_.@-]+\.service$`, no leading `-`, no separator, no
   whitespace; empty `service` means no unit), and a set's external unit has to
   be that same unit: one package adopts its own unit or none, never a
   differently named one. No subdirectory is adoptable. An account entry's
   `path` uses that same managed allowlist like every other destination, so
   `/etc/passwd` is valid while `/srv/x` and `/media/x` are not. Managed
   files, owner data, owner links and the inventory root are all under
   `/rw_data`; only `restore_source` (package and host variant) may sit on
   `/media`, and the manager never searches for it. The
   manager never scans a tree, and `/app` host QML is A2 `migrate`, not A1
   adoption. Every path in the catalog and in a manifest is checked on the raw
   string: a `.` or `..` component and an empty component (leading, repeated or
   trailing `/`) are rejected, never normalized away. Manager territory is
   never adoptable, because a receipt that owned the daemon's binary or unit
   could later "restore" it on removal: a catalog whose `service` names a
   manager or recovery unit, or whose inventory root, managed files, external
   files, owner data or owner links name a reserved manager path, is refused
   before any file is verified or any unit is probed.
4. Validate `owner_links` as symlinks (relative target with no `.`/`..` and no
   empty component, resolves inside the inventory) and store the link itself —
   `backup/latest` is the canonical case. Every symlink in the inventory must
   be a declared owner link, even under `owner_data`, and no managed file,
   external file or owner link may sit under a symlinked parent. The inventory
   scan never follows a link out of the root. Duplicate owner-link paths are
   ambiguous and rejected.
5. Require the legacy managed service to be inactive/quiesced. On approval the
   unit is stopped and the manager verifies it is inactive, the declared probe
   port is closed and no declared process remains; a failure stops before any
   write. Stop and quiesce are one path: if a post-stop check fails, the unit is
   restarted and verified active again, then the error is returned. Prior active
   **and enabled** state is captured in the receipt.
6. Stop on any modified managed file, missing file, unknown variant, unknown
   extra inventory file, active legacy writer that cannot be quiesced,
   unsupported `security.SMACK64*` xattr, or insufficient space/inodes/log
   headroom. No writes.
7. On approval, snapshot the managed files, external files and owner data to a
   private adoption backup (SMACK xattrs included), then write a receipt with
   `provenance: legacy-adopted`, `legacy_id`, the matched `set_id`, captured
   owner links and backup paths. The adoption snapshot is distinct from the
   original stock/prior-layer backup chain; keep both.
   **Owner-link object xattrs are out of scope for A1.** The catalog's
   `owner_links` records only the link path and its relative target: a managed
   or external *file* carries its `security.SMACK64*` labels into the snapshot
   and back, but a symlink object's own xattrs are neither captured nor
   restored, and no claim says otherwise. A catalog that needs symlink xattrs
   must declare them in a separate field with its own fail-closed rule.
8. `adopt` does not install, start services, request MICOM grants or change
   managed bytes. It is not install.
9. Removing an adopted receipt restores the adoption snapshot, recreates the
   captured owner links and SMACK labels, and returns the package to unmanaged
   status; it does not silently uninstall or claim the original stock state.
   Owner data remains. A missing or modified snapshot fails closed. The
   captured service state is restored in both directions (a unit captured
   inactive or disabled is stopped/disabled, not just left as it is); a remove
   that cannot restore it is a hard error that keeps the receipt, the snapshot
   and the captured flags so the removal can be retried. Generic
   package-owned services keep their soft-warning behavior.
10. **WIP — the A1 removal restore is inside the transaction, but its
    label/link writes are not journaled.** The captured service state, owner
    links and SMACK labels are restored inside the remove transaction, before
    the installed record is dropped; a failed restore rolls the transaction
    back and the receipt stays for a retry. The label and link changes
    themselves have no undo record, so a failure after them can leave a
    partially or completely relabelled or relinked tree (docs/30). A crash
    after the restore but before the commit leaves the receipt, so a retry
    re-runs the restore. A1 removal is therefore not crash-safe in the
    label/link layer and stays internal/test-only. The A2 inverse (§4.2)
    shares that unjournaled window and is also WIP/internal, not a production
    removal; it keeps the migrated receipt until its own commit record is
    durable, so a failed attempt is retryable. Production support for both
    paths returns only with the adoption undo journal.

`replaces` is only for an installed/adopted receipt and is atomic: one plan,
one journal, one active owner, destination overlap for the replaced package
only. The old receipt is retained for audit; rollback restores the old files
and service state.

Many-to-one legacy splits (Tweaks) use a composite migration operation with
its own snapshot, sequence, marker and rollback. Do not fabricate many
one-to-one `replaces` edges. The composite pins its default module set,
quiesces the old writer before the new one starts, and publishes receipts,
markers and layout together.

### 4.1 A2 `migrate` (implemented, offline-validated, car-pending)

`scourge-pkg migrate` replaces one catalogued legacy install with a managed
package in a single journaled plan. It is separate from `apply` because the
effects are not expressible as a manifest system change: it stops the legacy
writer, restores a HomeScreen host file the legacy installer patched in place,
retires the exact catalogued legacy files and records the legacy receipt it
replaced.

```text
scourge-pkg migrate --legacy <id> --bundle <dir> --catalog <json>
  --catalog-sha256 <64-hex> --allow-unsigned
  [--restore-source <path> --restore-sha256 <hash>]
  [--accept-warning <code> ...] [--confirm-h1] [--approve] [--json]
```

1. `sha256(catalog)` must equal `--catalog-sha256`. A mismatch fails closed
   before any path is read for a set match and before any write. The digest is
   part of the migration plan, `plan_sha256` and `consent_fp`.
2. The schema-2 catalog is parsed and exactly one complete captured set must
   match — the same gate as `adopt` (§4 items 1–4, shared code). Ambiguity,
   mixed files, a capture-pending-only catalog and unverified bytes stop.
3. The migration is refused when the target package has a genuine managed
   receipt, when any receipt records this migration
   (`migration.id`/`migration.legacy_id`), when a live package's **id** is the
   catalog's legacy id (the synthesised legacy receipt is stored under that id),
   when the prior legacy receipt's lineage disagrees with the catalog, when the
   bundle's `replaces` names the legacy id, when the catalogued unit is a
   reserved manager unit, when a transaction is pending, or when the migration
   marker exists. A receipt that `adopt` wrote — `provenance: legacy-adopted`
   with the catalog's legacy id in `legacy_id` — is the documented starting
   point, not a conflict.
4. A direct migrate with no prior legacy receipt synthesises one
   (`provenance: legacy-adopted`, the matched `set_id` as its version, the
   legacy files with snapshot backups, the snapshot, the legacy unit's captured
   active/enabled state) and stores it in the new receipt's
   `replaced_receipts`. An existing adopted receipt is reused byte for byte —
   same `adoption_backup`, file records, owner links and captured service state
   — and is never rewritten into a synthetic receipt or planned as an upgrade of
   the package. Because that receipt is the retained restore point, it is
   re-verified at plan time and again at commit: a missing `adoption_backup`
   directory, a `files[].backup` outside it, or one that cannot be read is a
   hard stop before any write. The migrated receipt carries only the files the
   bundle installs.
5. The host restore uses `host_variants[]`: one patched sha256 maps to exactly
   one restore sha256/source. An unknown patched hash, a missing restore
   source, a source that is not the declared file, an ambiguous mapping or a
   `--restore-sha256` that disagrees with the catalog stops. `--restore-source`
   names the exact file; the manager never searches for it.
6. The legacy unit is stopped and disabled, then verified quiesced (inactive,
   declared port closed, declared process absent) before the snapshot and the
   first mutation. The snapshot covers the managed and external legacy files,
   the patched host QML, owner data and the owner links; free bytes, inodes,
   log headroom and the reserve are preflighted with no override. The host
   entry counts and records the **patched** file the snapshot copies, and those
   bytes are bounded by the payload gate; the catalog's restore size/sha256
   stay the pin for the restore source.
7. One journaled plan installs the package files, restores the host variant,
   retires the catalogued legacy files, enables and starts the new unit, writes
   the receipt and the marker (`/rw_data/<id>/.scourge-<id>-package`). A legacy
   file the bundle installs at the same path (the Battery unit) is replaced by
   that write instead of a separate delete. The receipt carries
   `migration { id, legacy_id, set_id, catalog_sha256, snapshot, host_qml }`
   and the replaced legacy receipt. A legacy file whose path is the incoming
   bundle's `vendor-copy` destination is snapshotted for the inverse but is
   not retired: the vendor copy owns the path, and the retire warning
   describes only the files actually removed. An ordinary *upgrade* of a
   migrated package inherits that record and keeps the snapshot it names: a
   plan with no
   migration of its own never drops the audit trail, and backup pruning treats
   `migration.snapshot` as referenced so the only copy of the patched host QML
   survives.
8. `home-ui-refresh` runs after the commit as a platform step. A missing helper
   is a Soft warning; it is never reported as a completed refresh.
9. A failure inverts every mutation from the journal, restores the captured
   legacy service state, removes the marker and the snapshot, and leaves the
   legacy install — and its receipt — as it was. Recovery does the same from
   the journal after a crash.
10. Warning families are stable codes, accepted separately:
    `migration.host-qml-restore`, `migration.legacy-service-stop`,
    `migration.legacy-files-retire`, `migration.package-ui` (H1) and
    `migration.owner-data-snapshot`, `migration.vendor-copy`,
    `migration.multi-step` (Hard), plus `bundle.unsigned` and
    `catalog.unsigned` (H1). A changed catalog, set, live state or fingerprint
    is a stale plan (`409 stale_plan`); nothing is written.
11. `remove` of a migrated package dispatches to the ordered inverse
    (§4.2), never to the generic path. The generic path restores services from
    `replaced_service_states`, where a migrated receipt records the legacy unit
    with its captured `active=true`; the migration deleted the daemon that unit
    runs, so the restore would start a unit whose binary is gone, fail, and roll
    the removal back. `Engine::remove` therefore routes a receipt that carries
    `migration` to `remove_migrated` before any plan, journal or service action.
    That entry point has no owner consent, so it stops and names the exact
    fingerprint and codes to approve; the CLI and `POST /remove` supply them.

The CLI and `POST /migrate` call the same planner and the same consent
validation; without `approve` the HTTP route returns the same dry-run document
`--json` prints, and an approved `--json` run prints the receipt and nothing
else (one document, like `apply --json`). Validation is offline only: **no car
run has validated the A2 migration**, and the shipped `packages/battery` catalog
example still carries `host_variants: []`, so a real Battery restore variant
remains an owner capture. The ordered inverse (§4.2) is offline-validated only
and car-pending; it restores the legacy receipt it replaced, so the marker — and
the migration record — are gone afterwards. The snapshot that receipt names is
kept by the backup pruning, so a later `remove` of the restored receipt still
restores bytes from it.

### 4.2 A2 `remove_migrated` (WIP/internal, offline-validated, car-pending)

**Not production-supported until the adoption undo journal lands.** The
inverse restores owner links and SMACK labels before the legacy unit starts,
but those label/link writes have no undo record, so a later failure can leave
a partially or completely relabelled tree (docs/30). It stays internal and
test-only, like the A1 path; the battery migration is install-only in the
supported surface.

Removing a package `migrate` installed is the migration's ordered inverse, not
a generic removal plus a fix-up. It is one journaled plan and one commit:

```text
scourge-pkg remove <package> [--approve] [--json] [--allow-unsigned]
  [--consent-fp <fp>] [--accept-warning <code|id> ...] [--confirm-h1]
```

The order is the contract, and the tests assert it:

1. stop the new unit, then verify **every** unit the plan services is
   inactive, the declared legacy port is closed and the declared legacy process
   is gone (the probe the receipt recorded at migration time) — a `stop` that
   reports success is not proof, and nothing is deleted while a writer is live;
2. disable the new unit and verify it is disabled;
3. remove the package files — owner data is preserved and every path the
   snapshot also holds is left for step 4. A shared path may still hold the
   package's own bytes (the migration wrote them over the legacy file); it is
   restored from the snapshot, not rejected. A live file that is neither the
   package's bytes nor the recorded prior is a stale plan and stops the
   removal before the first write;
4. write the previous unit back from the migration snapshot, with the mode,
   owner and SMACK label the snapshot entry recorded — for every restored
   legacy file, recreated files included, and applied before the unit starts. An
   already-present file whose hash matches still gets the snapshot's metadata;
5. `daemon-reload`;
6. write the patched host QML and the legacy QML/daemon/helpers back from the
   same snapshot;
7. revoke the migrated package's grant — its unit is already stopped — and issue
   the grant of the receipt being restored, the order the generic removal path
   uses, so a restored service never starts before the grant it runs under
   exists; then enable the legacy unit if the migration captured it enabled and
   start it if it captured it active — never before its bytes and its grant are
   back;
8. restore the legacy receipt the migration replaced, and only then delete the
   migrated receipt; publish the registry and layout. The migration marker is
   removed **after** the commit record is durable, so a crash between the two
   leaves the migrated receipt and its marker together; rollback restores both.

**WIP — restoring an additional replaced package is not implemented.** A
migration bundle may declare `replaces` for another installed package, and the
migrated receipt merges that package's receipt into `replaced_receipts`. The
inverse restores bytes only for the legacy install: writing that receipt back
would leave it pointing at files, a unit and a captured service state nothing
put back. A migrated receipt that retains one is therefore **refused at plan
time** (the message names the package and says the capability is deferred), and
the package stays installed. If a migration already merged one, the migrated
package cannot be removed until that path lands.

A failure before the commit inverts every journaled mutation and puts the
migrated receipt, the migration snapshot and the marker back, so the removal can
be retried; the migrated receipt is never dropped by a failed attempt. A
post-commit `home-ui-refresh` is a Soft warning, never a success claim and never
a rollback of restored bytes.

Warning families are stable codes, accepted separately: `remove.unsigned-bundle`
(the receipt's recorded trust decision is not a verified signature),
`remove.migration-inverse`, `remove.host-qml-restore` and
`remove.legacy-service-restore` (H1); `remove.receipt-restore` and
`remove.marker-remove` (Hard); `remove.owner-data-preserve` (Soft), plus
`remove.*` per-instance IDs. `--allow-unsigned` is required when the receipt's
trust decision is `unsigned`. A changed **or missing** host hash, package file,
snapshot document or directory, adoption snapshot, service state or registry is
a stale plan (`409 stale_plan`, and the same error kind from the CLI); a missing
token or a missing code is refused before the first write. The plan verifies the
retained receipt on its own terms — an adoption a migration reused keeps the
adoption snapshot, which need not equal the migration snapshot — and
cross-checks the snapshot document against both that receipt's `files` and the
host QML list the migration record carries: every expected entry must be present
with the recorded hash (and, for the snapshot copy itself, the recorded size and
mode), and an entry nobody expects also fails closed. Containment is proven on
the resolved path, never on a lexical prefix: a copy or adoption backup with a
`..` component, or one that resolves outside its snapshot, is refused. Backup
pruning never runs on a receipt set it could not read, so a snapshot a live
receipt names is never deleted by a fallback. The dry run prints the migration
id, the snapshot hash, the restored unit (path, hash, size, mode), the captured
service states, the warnings and `consent_fp`, and writes nothing; `--approve`
requires that `consent_fp` (a fresh fingerprint is not assumed), matching the
HTTP surface.

`remove` keeps its `--approve`-only contract for every receipt that carries no
migration record: the inverse is a separate dispatch, not a change to generic
removal.

---

## 5. WiFi identity and migration

The maintained package is **`wifi`**, display **WiFi**, lineage
`scourge.wifi`. Old WiFi is a legacy record, display **WiFi (deprecated)**,
never adoptable, with `replaced_by: wifi`. Wifi1b is the intermediate legacy
install; the final steady state has no `wifi1b` package ID.

The full rename:

| Surface | Legacy Wifi1b | Final `wifi` |
|---|---|---|
| Data | `/rw_data/wifi1b` | `/rw_data/wifi` |
| Account | `wifi1b` (UID 0) | `wifi` (UID 0) |
| Unit | `wifi1b-daemon.service` | `wifi-daemon.service` |
| QML | `Wifi1bPage` / `Wifi1bTile` | `scourge-packages/wifi/{Page,Tile}.qml` |
| Tile ID | `wifi1b` | `wifi` |
| Ports | manifest | manifest |

Old WiFi used account `car`, unit `wifi-daemon.service`, `/rw_data/wifi`,
HTTP 8090 and SSH 2222. The final `wifi` package reuses the `wifi` data and
unit names, so old WiFi is incompatible with it. The historical
`packages/migrate` tool is **quarantined as unsupported** (`docs/38` §3.1):
if old WiFi is present, **STOP and preserve state**; do not build, copy or run
that tool. Three current cases:

1. **Fresh install:** no old WiFi or Wifi1b. Install `wifi` directly; no
   namespace rename.
2. **Wifi1b only:** adopt the exact Wifi1b inventory, then rename to `wifi`;
   no old WiFi present. **A1 adoption cannot represent the whole Wifi1b
   install** (see §4): it takes `/rw_data/wifi1b` plus the exact
   `wifi1b-daemon.service` unit, while `/app` host QML, the unit drop-ins and
   the account rows are A2 `migrate`. The Wifi1b lane is therefore A2-only for
   those surfaces: `packages/wifi1b/package/scripts/generate_catalog.py`
   excludes them and says so in its report, writes no catalog at all when no
   `/rw_data/wifi1b` row is pinnable, and marks a partially pinned set
   `capture-pending` (which `adopt` and `migrate` refuse). A2 `migrate` (§4.1)
   is implemented for catalogued sets, but the Wifi1b `/app` QML, drop-in and
   account surfaces are not yet catalogued, so the WIP Wifi1b-only driver
   (`packages/wifi1b/package/migrate/wifi_migrate.sh`) remains the only
   executable path and refuses when old WiFi is present; it is
   offline/fake-root-tested only, not car-validated.
3. **Old WiFi present (with or without Wifi1b):** **STOP and preserve state**
   (`docs/38` §3.1). The historical legacy migration flow is quarantined and
   unsupported; no supported old-WiFi removal or dual migration path is
   provided.

The historical dual-install migration chain (reference only; not an executable
procedure):

1. The historical old-WiFi removal step is **quarantined/unsupported**
   (`docs/38` §3.1): do not build, copy or run `packages/migrate`; if old WiFi
   is present, STOP and preserve state. It never had an old-WiFi restore path.
2. For a Wifi1b-only unit, adopt Wifi1b exactly after quiescing it; snapshot;
   receipt `legacy-adopted`.
3. Rename to `wifi`: stop Wifi1b, move data, rename account/unit, install
   adapter QML, rebuild registry, write `wifi` receipt with `replaces`.
4. Rollback restores Wifi1b, not old WiFi. Old WiFi has no restore path.
5. Write a marker such as `/rw_data/wifi/.scourge-wifi-package`; updated
   historical legacy migrate sticks refuse when it exists. Already-built
   sticks cannot be assumed to honor it; never reuse a legacy migrate stick.
6. Inventory the old and intermediate runtime/helper paths, account records,
   drop-ins, keys and effective ports. Ports are manifest-owned; do not
   hardcode them in the UI.

The migration is a multi-step plan, so it uses the separate warnings screen,
per-warning consent and the stable `Apply plan` action.

---

## 6. Tweaks and Reboot: host and contributions

The catch-all Tweaks monolith is retired. The target split:

| Package | Role |
|---|---|
| `tweaks` | settings host; one tile; standard contribution delegates |
| `tweaks-core` | shared privileged backend on port 8091; authority for `/rw_data/tweaks` and owner of `/rw_data/tweaks/debloat` helper state (§2.6.1); owns the wrandr wrapper |
| `tweaks-night-mode` | cluster/infotainment night-mode controls; config only |
| `tweaks-deep-red` | deep-red toggle; config only |
| `tweaks-disclaimer` | 0–10 s auto-accept slider; owns the StandbyClock patch |
| `tweaks-auto-dst` | timezone select; owns the tzdata payload |
| `tweaks-ota-block` | OTA block toggle |
| `tweaks-dlt` | DLT context select and runtime log level (WIP) |
| `tweaks-debloat-*` | six default-active Debloat toggle plugins (preload, dlt-throttle, home-qml, plugin-trim, smack-cache, ui-gate) plus `systemd-tune` (marked **BREAKS UI LOAD — DO NOT USE**, now `default: false`, uninstalled from the car 2026-12-21), all using the §2.6.1 exact-snapshot helper lane |
| `reboot` | independent Reboot app, own tile/page/daemon on port 8092 |

The shared UI contract is defined in `docs/26-ui-contributions.md` and is
implemented by the six module manifests. The package source descriptor is
`ui/contributions.json`; at build time it is embedded into the manifest (or
referenced by its SHA-256), and the hash-pinned manifest is authoritative at
runtime. The manager derives the registry; the legacy bridge writes the same
descriptor shape. The host reads
the registry, never a package-supplied URL or a package file directly.

Contract requirements:

- Version `ui.contributions@1` independently of host capabilities. Hosts:
  `ui.host.tweaks@1` (controls) and `ui.host.network@1` (pages; controls
  optional later). Reject unsupported host/kind/version combinations.
- Sort `(host, order, package_id, id)`; duplicate `(host,id)` blocks across
  controls and pages. Include `host` in the POST route or body.
- Control kinds: toggle, slider (explicit min/max/step/unit/base), select
  (stable option IDs), timezone (supported IANA zone from the installed
  catalog), action (explicit no-value/confirm shape). Strict server-side types;
  no coercion.
- `state_revision` is an opaque token covering registration and authoritative
  writable state; invalidated on replacement or restart. Stale writes return
  `409` with no side effects. Return confirmed state; never auto-replay an
  ambiguous timeout.
- Park is checked at the actual mutation boundary with fresh trusted gear-P,
  including after queueing. Platform-owned apply mappings target approved
  backends; descriptors cannot supply arbitrary URLs, redirects or free-form
  paths. If the gear source is unavailable, the legacy bridge is read-only.
- The manager checks host installed, package ownership, descriptor generation,
  schema, value, parked gate and apply mapping. Pages cannot use the control
  write route implicitly.
- Contribution `path` and `imports[].path` are relative `scourge-packages/<id>/`
  paths with no URL escape, no empty component and **no `..` anywhere in the
  string** — `a..b.qml` is rejected, not only a `..` path component. A network
  page path is exactly `scourge-packages/<id>/Page.qml`.
- A tile path is either an absolute destination the package installs or a
  relative `scourge-packages/<id>/` path, and the relative form uses the
  payload rule: a raw `.`/`..`/empty component is rejected, but a `..`
  **substring** inside a file name (`scourge-packages/<id>/a..b.qml`) is
  legal. Tile and contribution paths deliberately differ here; the schemas
  follow the parser on both.
- The Tweaks host renders only standard delegates; no arbitrary package QML.
  The Network page loader is a separate hash/import-gated spike; keep dynamic
  pages disabled until the vendor Qt 5.4 evidence passes, with a host-owned
  fixed component map fallback.
- The adapter owns tab/focus/visibility/input-shield and `y=90`/`h=630`; page
  `open()`/`close()` are idempotent. A registry revision alone is not proof of
  a QML reload; use a verified generation reload or process refresh.

Legacy migration:

1. Adopt the exact legacy Tweaks inventory; require the old stock/prior-layer
   backup chain. Keep the pre-split monolith snapshot separate from the stock
   backups. Missing hashes/backups stop the split.
2. Install `tweaks-core`, the host, the pinned default module set and
   `reboot`.
3. Quiesce/restore the old daemon, verify it stopped, stop/disable its unit,
   migrate config v2→v3 preserving owner values and inactive-module values.
4. Retire the old shared QML, old daemon and markers; preserve
   `/rw_data/tweaks`; rebuild the layout with exactly one Tweaks tile and one
   Reboot tile.
5. Write a split marker. Updated legacy restore media refuse after it; older
   already-built restore media cannot be assumed to, and the current legacy
   restore script removes `config.conf`. Document that limitation and make the
   bridge and schema-2 lane mutually exclusive owners.
6. Rollback restores the monolith snapshot. A failed rollback is reported as
   incomplete, never as success. Prove Reboot still works after Tweaks/core
   removal.

Reboot is deliberately usable while the vehicle is powered or moving, with a
warning; it is not parked-gated. The owner must explicitly approve that
exception. The firmware-update interlock remains. Reboot must remain
independent: removing Tweaks leaves Reboot working and removing Reboot leaves
Tweaks working.

**Known migration gap:** the current legacy Battery/Tweaks/WiFi USB installers
still patch shared HomeScreen host QML. The §2.6 prohibition applies to
managed packages, not those legacy installers. Installing a legacy package
after the adapter can remove the SCOURGE tile. Migrate/remove the legacy
installers before adapter activation, or reapply the adapter; this combination
is WIP and not supported. The legacy USB/install routes are deprecated for new
installs; see `docs/38-installation-and-migration.md` for the manager-first
install/migration flow and the retained restore/recovery scripts.

---

## 7. Package inventory

**Potentially unstable / partly tested packages:** the seven
`tweaks-debloat-*` rows and `tweaks-dlt` below are WIP and have not passed a
full seven-plugin clean-boot validation. The first all-seven reboot hung at
the Hyundai logo; a later all-seven reboot with the remaining five still hung
at the logo with AppHomeScreen not shown; only a narrowed two-plugin clean
reboot passed. Keep the debloat controls off if stability matters; see the
2026-12-18 warning in §2.6.1. The 2026-12-22 safety fixes (daemon-only
reconciliation, strict payload identity/mode/owner/xattr checks, atomic
markers, re-apply on payload change and unverified-restore refusal) are
host/VM-tested only; full car boot validation remains pending.

Battery package ownership sits with the Battery session; this platform records
only the integration result, never a second manifest. The `battery` row is
integration evidence, not a platform-owned package. For the manager-first
install/migration flow and the deprecated legacy routes, see
`docs/38-installation-and-migration.md`.

| Package | Class/scope | UI | Backend | Status |
|---|---|---|---|---|
| `battery` | `app` / `package` | one tile | `battery-daemon.service` + requires `scourge.power-telemetry@1` | WIP — the only car-validated battery behaviour is the 2026-12-08 preheat run in READY/gear 5 (0x2AD 0x10, 18→21 °C; Park and opt-in countdown not car-validated); 1.0.2 curve/model/chart changes are offline/VM-only and were not deployed or car-validated; 2.0.0 deployed as a WIP smoke on the owner car 2026-12-16 (basic status/feed checks only; fresh-telemetry Start/health gate and 2026-12-22 hardening are vcan/host-validated only), formal car validation pending |
| `power-telemetry` | `runtime` / `package` | none | `power-telemetryd.service` (loopback 8098, Unix feed) | WIP — provides `scourge.power-telemetry@1`; host decode + vcan feed tests pass; manager plan passes; deployed WIP 0.1.0 on owner car 2026-12-16 with live status/feed checks; later 2026-12-22 source hardening is offline-only, full car validation sign-off pending |
| `abrp` | `runtime` / `package` | none | `abrp-forwarder.service` (loopback 8099, bulk HTTPS) | WIP — requires `scourge.power-telemetry@1`; 0.1.1 deployed to owner car 2026-12-16 (0.1.0 live ABRP send/TLS verified; 0.1.1 storage/version and boot-fix service smoke only); `/log_data` 25 MiB spool defaults verified; owner confirmed operation after boot 2026-12-22; later 2026-12-22 freshness/TLS hardening is offline-only, full car sign-off pending |
| `wifi` | `app` / `system` | one tile | `wifi-daemon.service` | Wifi1b adoption/rename implemented offline; car pending |
| `tweaks` | `app` / `package` | one tile | host only | split implemented offline; host 0.1.4 car-tested 2026-12-18 in the host scope only; full split car validation pending |
| `tweaks-core` | `runtime` / `package` | none | port 8091 | split implemented offline; core 0.2.4 applied/toggled on the owner car 2026-12-16 for debloat (parked-car evidence, not a general split validation); full Tweaks split car validation pending |
| `tweaks-night-mode` | `mod` / `system` | contributions | core | split implemented offline; car pending |
| `tweaks-deep-red` | `mod` / `system` | contributions | core | split implemented offline; car pending |
| `tweaks-disclaimer` | `mod` / `system` | contributions | core | split implemented offline; car pending |
| `tweaks-auto-dst` | `mod` / `system` | contributions | core | split implemented offline; car pending |
| `tweaks-ota-block` | `mod` / `system` | contributions | core | split implemented offline; car pending |
| `tweaks-dlt` | `mod` / `system` | contributions (`dlt.context`, `dlt.level`) | core | WIP: manager-plan + host QML Qt tests + Mode C research-VM probes with fake `dlt-control` (run `1797372626295855379`) and real vendor `dlt-daemon`/`dlt-system`/`dlt-control` (run `1797373196692846077`, synthetic offline log) plus combined A2/A3/E1/E9 Mode C run `1797375290091977976`, 2026-12-15; later bounded valid options JSON with UTF-8-safe truncation is host-tested; car DLT volume/behavior pending |
| `reboot` | `app` / `package` | one tile | port 8092 | schema-2 package implemented offline; car pending |
| `tweaks-debloat-preload` | `mod` / `system` | contributions (`debloat.preload.enabled`) | helper writes reordered IONIQ 5 preload schedule (four A2 preloads deferred) and JIT `AppLauncher.sh` wrapper with stock arg 3; **SIGSTOP pause gate excluded from main** (alternate research branch only); exact originals snapshotted/restored | WIP: host tests + manager fixture + Mode V `tweaks-debloat-plugins` run `1797430031301218481` (pre-narrowing baseline; narrowed VM rerun pending); car toggles/restore + live ApplicationLauncher restart rendered Home; full boot validation pending |
| `tweaks-debloat-dlt-throttle` | `mod` / `system` | contributions (`debloat.dlt-throttle.enabled`) | helper throttles persistent `/rw_data/dlt/dlt.conf` boot keys with exact snapshot/restore | WIP: host tests + manager fixture + Mode V `tweaks-debloat-plugins` run `1797430031301218481` (pre-narrowing baseline; narrowed VM rerun pending); car file toggle/restore validated; full boot validation pending |
| `tweaks-debloat-home-qml` | `mod` / `system` | contributions (`debloat.home-qml.enabled`) | helper patches async Home/widget QML and optional skip-confirm cadence with exact snapshot/restore | WIP: host tests + manager fixture + Mode V `tweaks-debloat-plugins` run `1797430031301218481` (pre-narrowing baseline; narrowed VM rerun pending); car toggle/restore + live ApplicationLauncher restart rendered Home; full boot validation pending |
| `tweaks-debloat-plugin-trim` | `mod` / `system` | contributions (`debloat.plugin-trim.enabled`) | helper trims six inapplicable EU plugin specs with exact snapshot/restore | WIP: host tests + manager fixture + Mode V `tweaks-debloat-plugins` run `1797430031301218481` (pre-narrowing baseline; narrowed VM rerun pending); car file toggle/restore validated; full boot validation pending |
| `tweaks-debloat-smack-cache` | `mod` / `system` | contributions (`debloat.smack-cache.enabled`) | helper drop-in routes `smack-setup.service` to first-party sentinel-label cache wrapper; `/etc/smack_setup.sh` untouched; vendor script runs when toggle off | WIP: host tests + manager fixture + Mode V `tweaks-debloat-plugins` run `1797430031301218481` (pre-narrowing baseline; narrowed VM rerun pending); cache-hit logs observed on car; full boot validation pending |
| `tweaks-debloat-systemd-tune` | `mod` / `system` | contributions (`debloat.systemd-tune.enabled`) | **BREAKS UI LOAD — DO NOT USE:** marked breaks UI load and uninstalled from the owner's car 2026-12-21; no package, state tree, drop-ins, or generator edits remain on the car. WIP helper had applied additive Nice-only drop-ins and six generator stubs; exact snapshot/restore. | **Deprecated / breaks UI load.** Previous 2026-12-16 narrow-set evidence is superseded; do not install or enable. Manifest/README/SPEC/control are marked `BREAKS UI LOAD — DO NOT USE` (0.1.4). |
| `tweaks-debloat-ui-gate` | `mod` / `system` | contributions (`debloat.ui-gate.enabled`) | `fastboot-ui-ready.service` bounded gate (8 appear / 24 exit ticks at 0.25 s, 30 s systemd timeout) + three non-UI drop-ins (busybox-syslog/klogd, MediaBrowser); UI/audio/CarPlay/network paths never gated | Parked-car apply/toggle exact restore + clean reboot alongside the then-narrowed `systemd-tune` (later marked **BREAKS UI LOAD — DO NOT USE** and uninstalled 2026-12-21) 2026-12-16 (Home UI, clock, network, audio, watchdog, CarPlay service active; gate exit 0); host tests + manager fixture + Mode V `tweaks-debloat-plugins` run `1797430031301218481` (pre-narrowing baseline; narrowed VM rerun pending); full seven-plugin boot validation pending |
| `scourge-shot` | `task` / `package` | none | on-car CLI + `scourge-shot-put` host tool; `/log_data/scourge/screenshots` 100 MiB rotation | v0.2.1 single-package car install/capture/pull/rotation 2026-12-15 used the upgrade-bundle manifest (`sha256 381cc679…`); committed fresh-install manifest (`sha256 0b28af28…`) is offline-gated only; manager apply path generally WIP |
| `scourge-ui` | `platform` / `system` | one tile | none | WIP |
| `sigfree` | `mod` / `system` | none | image-baked | Apply/repair not car-validated; build-5 stubs car-validated; DeSMACK post-boot unmeasured |
| `java` | `runtime` / `package` | none | self-contained runtime under `/rw_data/java` | USB payload lane (docs/21); not a managed schema-2 package yet |
| `airplay` | `app` / `package` | Networking tab (no standalone tile) | receiver + supervisor | WIP — offline/host validated; 2026-12-16 parked-car bench session exercised the normal package (owner observation, removed afterward) and observed portrait video, silent audio (FAIL, unasserted), and foreground/return-Home/rotation issues; follow-up stop/media-evidence and helper changes are offline-validated only, car re-test pending |
| `netbridge` | `app` / `package` | Networking page tab | port 8097 | schema-2 provider plugin + daemon (0.1.4); 0.1.3 applied on owner car 2026-12-16 and verified after car reboot (API/route/DNS, Pi Netbridge tab visually showing Active/usb0/DNS/storage); 0.1.4 review-hardening (stale managed-backup restore safety, symlink-loop/chain refusal, ENOENT vs read-error distinction, never clobbering a newer unmanaged resolv.conf) offline-validated, car deploy and live toggle check pending |
| `networking` | `app` / `package` | one tile | fixed catalog tab host; provides `ui.host.network@1`, `home-ui-refresh` | WIP — 0.1.7 current manifest is offline/VM-validated; car evidence is 0.1.5/0.1.6-era (rightmost AirPlay tab and Pi Netbridge tab observed 2026-12-16), 0.1.7 AirPlay-order merge not car-retested |
| `networking-ssh` | `app` / `package` | Networking SSH tab override (no tile) | page only; requires `ui.host.network@1` + `wifi.radio@1`; no services/data | WIP/offline-only — manager manifest/source tests and Qt 6 host fixture; not car-validated |
| Network host | `app` / `package` | Network tabs/pages | per provider | fixed reviewed catalog; `netbridge` adds the Pi Netbridge tab and `networking-ssh` overrides SSH when installed |

Non-schema-2 legacy/reference lanes in the same workspace:

- `net-tools` — legacy live installer (not a schema-2 package): car-validated
  2026-12-15 for install, SFTP, modern/legacy SCP and HTTP/HTTPS wget with CA
  rejection; its read-only-remount retry fix is offline-only pending a car
  re-check, and uninstall was fake-root only. Deprecated for new installs; see
  `docs/38-installation-and-migration.md`.
- `hudnav` / `projection` — HUD Nav backend and Projection+ legacy USB/SSH
  reference lane: WIP, car-proven/run only on one AU 260319 car; not
  car-tested on EU 260128; not schema-2 manager packages. See
  `packages/hudnav/docs/STATUS.md` and `packages/projection/docs/STATUS.md`.

No package-manager path is **generally** car-validated; the single-package
`scourge-shot` evidence above (historical disclosure in
`docs/32-car-devloop.md`; see `docs/38` §5) is the
exception, qualified to the car-tested upgrade-bundle manifest
(`sha256 381cc679…`); the committed fresh-install manifest
(`sha256 0b28af28…`) is offline-gated only. Labels must say `offline-only`,
`VM-validated`, `WIP` or `car-validated` with evidence.

**Car-online non-persistent validation (2026-12-16).** With the owner's
clearance, on the owner's parked car (kernel 4.1.27-abl, vendor systemd 225,
manager 0.8.0, gates firmware `NE_E.EUR.S5W_L.001.001.260128`), all three Tier-2
bundles passed `scourge-pkg plan --allow-unsigned --json --gates
/app/share/scourge/update_gates.json` (rc 0, expected unsigned/root-mode/
preserve-and-replace warnings; no apply). A temporary 19-file
`/run/systemd/system` overlay (one smack-cache drop-in, ten tune drop-ins,
seven UI-gate drop-ins and the gate unit) was loaded with live
`daemon-reload`; `systemctl show` confirmed the merged properties, retained
vendor ordering, absent micom smack-setup edge, exact ExecStart/ExecStartPre/
ExecStartPost resets, gate unit inactive, and unchanged active states; cleanup
and reload restored all captured properties (normalized list order).
Direct `/run` wrapper checks passed with real `pidof`/`kill`/`sleep` for the
UI gate and real `attr`/`chsmack` for the SMACK cache (permissive flag hit,
EU no-flag hit, sentinel mismatch and smackhi delegation with a fake vendor
script). No persistent `/etc`, `/app`, `/rw_data` or `/log_data` files were
written; the existing package list was byte-identical and no target artifacts
remained. Manager `state_revision` advanced 51→52 during the live session
(parked true, pending transaction null). Persistent package apply/remove and
boot validation on the car remain pending; this is not a full car-validation
claim.

**Car persistent debloat validation (2026-12-16, owner-authorized, parked).**
On the owner's car (manager 0.9.0, firmware 260128, `/` mounted ro, parked
`true` and manager `audit:ok` checked before every mutation), the seven
`tweaks-debloat-*` packages + `tweaks-core` 0.2.4 were applied/toggled through
the core control API: all seven off/on cycles restored exact original bytes,
mode, uid/gid and xattrs (including dlt.conf SMACK64 and Home QML xattr),
removed created drop-in directories and restored the six generator hashes;
invalid value returned HTTP 400, stale revision HTTP 409, idempotent apply
reported `unchanged`; `/v1/apply` GET-fallback and POST bridge both succeeded
against manager registry generation 82; uninstall restored exactly and fresh
reinstall re-enabled default-active; logs stayed under `/log_data`. The first
all-seven reboot exposed a boot failure (Hyundai-logo hang): the WIP
`systemd-tune` drop-ins had overridden DefaultDependencies/ordering on core
boot units and lowered priority on critical paths, and `ui-gate` timed out at
15 s while gating UI-critical `mediamanager`. Both were rolled back and fixed
(narrowed additive drop-ins, three-unit gate with bounded ~8 s script and
30 s timeout, no UI/critical gating; `systemd-tune` was later marked
**BREAKS UI LOAD — DO NOT USE** and uninstalled 2026-12-21). A parked reboot with `systemd-tune`
0.1.2 + `ui-gate` 0.1.2 enabled then came up cleanly: Home UI rendered,
clock synced, `ApplicationLauncher`, `connector`/network, watchdog, audio,
CarPlay services and `mediamanager` active, gate exited 0, only the
pre-existing `check-mount.service` failed; files restored/off again. A later
all-seven reboot with the remaining five WIP plugins still hung at the logo
(early-background alive, AppHomeScreen running but not shown); the five were
rolled back off and the launcher restarted to restore the UI. The custom
`preload` SIGSTOP pause gate (and untested `plugin-trim`/`smack-cache` boot
interactions) had not yet been isolated; the pause gate is therefore excluded
from `main` (kept with the research notes on the alternate branch), preload
passes stock arg 3, and full seven-plugin boot validation remains pending.
This is not a general car-validation claim for all seven plugins; the packages
on `main` are marked potentially unstable / partly tested. On 2026-12-21 the
owner marked `tweaks-debloat-systemd-tune` as **BREAKS UI LOAD — DO NOT USE**
and it was uninstalled from the car (see the 2026-12-21 note above).

---

## 8. Tests and evidence

| Layer | Proves |
|---|---|
| Rust unit/integration | schema, planner, warnings, activation, transactions, jobs, adoption, replaces, layout, API |
| Python | layout allocator, policy, build scripts, migrate, accepted QML, contribution validator, `test_manifest_conformance.py` (sixteen package manifests + docs table) and `test_manager_api_docs.py` (§2.8 vs router) |
| Qt offscreen | 1920/1280, tiles/pages, controls, driving/foreground, warning/error states |
| `tools/vm` | manager transactions, rollback, dependency removal, registry, migration, daemon network policy (`package-netpolicy`); Mode V lifecycle + A2 adopt/migrate/inverse PASS on the fidelity image with the release manager (run `1796897019189840935`); the vendor dispatch install arm PASS with the image-baked manager (run `1796897383635678034`); package-run sidecars extracted and validated with `extract-package-runs.py` and `check-package-run.py` |
| External stock-init VM | authentic Home/All Apps and page rendering; `/app` is read-only, so use a test binding/rebuilt image |
| Policy | `leaks`, `spdx`, `oem`, `refs`, `ignore` |

Required scenario families: forward/reverse install order with identical
registry/coordinates; remove-middle compaction; no-space All Apps; missing
AllMenus host with/without overflow; duplicate tile/control; corrupt registry
recovery; same-version QML reload; tile upgrade; daemon failure with `try` vs
`start: require`; restart; real apply/remove; adoption; A2 `migrate` and
`remove_migrated` (asserted order, stale snapshot, retry after a failed
restore); WiFi namespace migration/rollback; Tweaks split/rollback; Reboot
independence; stale plan; missing warning token; 1280; loopback-only daemon
policy (docs/28: a non-allowlisted `lan` declaration is rejected, the AirPlay
media grant is accepted, and no unexpected non-loopback listener survives the
audit).

Evidence matrix:

| Claim | Baseline observed | Target acceptance | Car pending |
|---|---|---|---|
| Manager schema/API | schema 2, registry/layout/adoption/replaces unit + host-fixture tests; the mutation guard, upgrade journal/replay and factory fallback now have named code paths and tests (docs/30 §8); audit, support bundle and health/readiness likewise (docs/31) — all host/VM, none car | power-loss, retry, stale-job, concurrent CLI/API cases; car | car |
| Unsigned release transport | deterministic `.scpkg` archive, sidecar check, safe extractor, manager `plan` trust + `bundle.unsigned` H1 assertion, carry gate and two-build identity tests (`tools/battery`); the default build's plan is deferred without the owner's pinned vendor `dbus-send` | owner-run archive verification and a manager-asserted plan with the owner's vendor bytes; car | car |
| Package transactions | WIP unit/integration tests; crash consistency is covered by the guard/journal refusals (exit 17/18) and replay states in docs/30, with the systemd-live rotation still unexecuted on a real image (docs/30 §7) | power-loss, retry, stale-job, concurrent CLI/API cases | car |
| HomeScreen adapter | current page Qt 6 offscreen (1920/1280, day/night) and vendor Qt 5.4 `qmllint` syntax PASS; authenticated visible frame BLOCKED (compat kernel/initramfs, P5.1b adapter host and staged battery QML absent) | authenticated vendor Qt tile activation, page lifecycle, cache reload, All Apps | car |
| External authentic UI | docs/24 reference VM, `/app` read-only | test-image capture + sidecar | car |
| Tweaks split | monolith tests | host/core/modules/reboot + legacy split/rollback | car |
| WiFi rename | adoption/replaces + `wifi-namespace-migrate` implemented; `packages/wifi1b/package/tests/test_migrate.py` (`DualMigrationTests`) executes the dual case offline — apply reaches the new namespace/marker, rollback restores Wifi1b files mode-exactly (owner data, generated icons, account lines, unit/drop-in/QML, effective unit state), removes the new namespace/marker, never restores old WiFi, a missing Wifi1b snapshot blocks rollback with `rollback-snapshot-missing` and leaves the migrated state intact, and reapply after rollback succeeds (wifi1b suite 52 tests, 1 skip, OK) | real-car migration + rollback | car |
| Network pages | no loader spike | vendor Qt 5.4 spike or fixed-map fallback | car |
| Daemon network policy | `scourge_net` ruleset + `/proc` audit + plan rejection, Rust and host/VM tests (docs/28) | car client-mode reachability per declared port; vendor systemd 225 has no `IPAddressAllow=` (residual) | car |

Qt offscreen and V0.7/V0.3 boots do not close the vendor-UI adapter or package
transaction gates. Screenshots and sidecars stay in `/tmp` until approved.
Sidecars record commit, dirty state, firmware, panel, adapter/registry hashes,
package versions, QML hashes, boot ID, service state, case, PNG hash and
accepted warnings. The A2 migration/inverse run also writes P5.8 package-run
sidecars; `extract-package-runs.py` decodes them and `check-package-run.py`
validates them, with `car_validated` false (run `1796897019189840935`). No OEM
captures or absolute host paths in git.

---

## 9. Review and release gates

- The three WIP baseline commits' PASS trailers cover that WIP snapshot only.
  The docs/spec landing is a new diff and needs its own independent DeepSeek
  V4.1 Flash-Max review of the exact landing diff.
- Every agent-made commit gets one independent DeepSeek V4.1 Flash-Max review,
  recorded as `Second-Opinion: deepseek-v4.1-flash#max — PASS`. A FAIL is a
  stop. The reviewer identity is the model, not the provider.
- For this release the owner also requested a final self DS1017 review and a
  GPT-6.2 Sol High full-diff review. These are owner-requested additional
  gates; they do not add a second required reviewer model to AGENTS rule 11,
  and Sol is never the rule-11 independent reviewer.
- Pre-commit: `leaks`, `spdx`, `oem`, `refs`, `ignore`.
- Pre-push: `tools/vm` suite; new failures block, reviewed environment reds in
  `scripts/known_test_failures.txt` do not.
- Deterministic builds and the known-good hash table are the acceptance test.
- V0.7 lock is frozen; an adapter-bearing image is a new V0.8/dev release with
  its own hash table and validation. Do not reuse V0.7 hashes.
- No generated `config/update_gates.json` or OEM-derived artifacts in git.
- No unvalidated patch is presented as finished. Link the supported build-5
  runbook and keep historical release evidence outside the target spec.

---

## 10. Open items

- `docs/26-ui-contributions.md` is the shared contract (landed); its
  schema/validator must stay aligned with this section.
- Exact legacy inventories and stock backup chains for Battery, Tweaks and
  Wifi1b must be captured before car adoption; unknown variants stop.
- The manager implements schema 2 for manifests and for the legacy adoption
  catalog; schema 1 manifests are still accepted for compatibility and
  schema 1 catalogs are rejected, not upgraded.
- The vendor Qt 5.4 adapter spike must prove authenticated tile activation,
  page lifecycle, cache reload and All Apps; otherwise the adapter lane stays
  WIP.
- Network dynamic page QML needs its own vendor Qt 5.4 loader spike; if it
  fails, use the host-owned fixed component map.
- Daemon network policy is offline/VM-validated only: reachability from a
  second client on the car's AP, `ss`/`nft` behaviour on the vendor kernel and
  the systemd-225 probe result are still open (docs/28 §7). The port-based drop
  rules are not cgroup-scoped because the vendor kernel has no matcher.
- §2.9 defines root-mode persistence and the terminal contract; gear-P source,
  terminal fixed-pitch rendering and All Apps host patch availability remain
  implementation work.
