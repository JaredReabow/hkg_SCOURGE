# 26 — UI contributions contract (`ui.contributions@1`)

TARGET: Ioniq 5 Gen5W_L (Linux), firmware `NE_E.EUR.S5W_L.001.001.260128`
(EU), theme `qml_eco3.0`.

**Status: contract implemented in schema-2 manifests and the manager registry;
offline-tested and car-pending.** The Tweaks modules carry embedded
`ui.contributions@1` descriptors: five base modules (`night-mode`, `deep-red`,
`disclaimer`, `auto-dst`, `ota-block`), `tweaks-dlt`, and the seven
`tweaks-debloat-*` plugins (the DLT/debloat packages remain WIP). The manager
publishes the derived registry from installed receipts
(`GET /ui/contributions?host=...`). The
Tweaks control write route is still a target: the shipped manager does not
serve `POST /ui/contributions/<id>` yet (docs/25 §2.8). The Network page host
remains a separate WIP lane using a fixed reviewed catalog. Nothing in this
contract is generally car-validated; the 0.1.4 Tweaks host and parked-car
debloat toggle/restore checks are limited package evidence, not a general
contract/car validation claim.

## 1. Why this contract exists

The Tweaks settings host and the Network app are two hosts for package-owned
UI. They must not fork into a Tweaks-specific registry and a Network-specific
`provider.json`. One versioned contract defines:

- a package-owned **control** contribution for the Tweaks settings page
  (`ui.host.tweaks@1`);
- a package-owned **page** contribution for the Network tab host
  (`ui.host.network@1`).

The contract is owned by the package platform. Hosts and provider packages
consume a pinned version; a provider package does not copy or fork the
validator.

## 2. Versioning and exact host ABI

`ui.contributions@1` is the contract version. It is independent of the host
ABI. A descriptor carries both:

```json
{"contract": "ui.contributions@1", "schema": 1, "host": "tweaks", "host_abi": "ui.host.tweaks@1"}
```

There are no capability ranges, wildcards or feature negotiation in v1. The
host ABI must match exactly. A package that declares a contribution must
`require` the matching host capability; the manager and the legacy host block
a contribution whose host is not installed.

| Host | Exact ABI | Accepts | Registry filename | Sort key |
|---|---|---|---|---|
| Tweaks | `ui.host.tweaks@1` | `control` only | `tweaks.json` | `(host, order, package, id)` |
| Network | `ui.host.network@1` | `page` only | `network.json` | `(host, order, package, id)` |

Inside one host the sort reduces to `(order, package, id)`. Ties never depend
on install order. The canonical registry filenames are the only names a host
loads.

## 3. Descriptor source and registry generation

There is one source of truth: the package source descriptor
`ui/contributions.json` in the package tree. At build time it is **embedded
into the `manifest.json`** (or referenced by its SHA-256); the hash-pinned
manifest is authoritative at runtime. `docs/25` is the package-platform spec
and the schema-2 manifest definition; the embedded/referenced copy is not a
second runtime source.

The manager derives the runtime registry **from installed receipts**, never
from a package file, a package URL or an arbitrary writable directory scan.
The host reads the manager-derived registry, never a package file or URL
directly. The legacy bridge writes the same descriptor shape and exposes the
same registry shape; it does not invent a second schema.

```text
/rw_data/scourge/ui/registry/tweaks.json
/rw_data/scourge/ui/registry/network.json
```

The serialized registry document is `{contract, schema, host, state_revision,
descriptors[], tombstones[]}`; `validate_registry_document` checks it, its
canonical order and its revision.

| Field | Required | Meaning |
|---|---|---|
| `contract` | yes | Exactly `ui.contributions@1`. |
| `schema` | yes | Document schema `1`. |
| `host` | yes | `tweaks` or `network`. |
| `state_revision` | yes | Opaque committed registry generation (§6). |
| `descriptors` | yes | Live entries, in `(order, package, id)` order. |
| `tombstones` | yes | Retired ownerships of this host, retained two generations. |

**Scope: registration correctness, not authorization.** Every package daemon
runs as root — the platform fixes the `car` account at UID 0 — so no token,
key or file mode can stop one root package from impersonating another. Phase 1
therefore guarantees only that a contribution is registered, current and
revoked correctly: an entry exists while its package is installed and its
receipt carries the descriptor, and removal or transfer revokes it. Caller
identity is not claimed; a forged request from a root package is out of scope
and is documented as such. Per-package UIDs are rejected: they contradict the
account model.

The WS1 control route (§6) is the concrete form of that boundary. It holds the
one mutation guard, re-reads the registry and the owning receipt, mints a
one-shot capability and revokes it when the target is removed or transferred.
The socket mode, `SO_PEERCRED` uid and capability are **not** a caller identity:
the uid is recorded as evidence, and a root package that forges a request is a
documented non-goal with no passing security test. There is no signing, no
trust store and no per-package account here.

- The **manager lane** publishes one coherent registry generation atomically
  from installed receipts. A replacement/removal publishes a new generation;
  a partially written or stale generation is never served.
- The **legacy lane** writes the same descriptor shape and the same registry
  filenames from its installed descriptors.
- When a contribution disappears, the host unloads the active page (if any),
  removes the control/tab, and invalidates pending writes for it. A pending
  write for a vanished contribution is not replayed.

The descriptor document has these top-level fields:

| Field | Required | Meaning |
|---|---|---|
| `contract` | yes | Exactly `ui.contributions@1`. |
| `schema` | yes | Document schema `1`. |
| `host` | yes | `tweaks` or `network`. |
| `host_abi` | yes | Exact supported ABI for that host. |
| `package` | yes | Owning package id. |
| `type` | yes | `control` or `page`; must match the host. |
| `description` | no | Human note, not a control title. |
| `controls` | control host | Non-empty array of control objects. |
| `contributions` | page host | Non-empty array of page objects. |
| `owner` | yes (registry) | Manager-derived ownership (§3.1); never accepted from a manifest. |

Unknown top-level fields are rejected. A package cannot claim another
package's descriptor; the manager checks ownership from the installed receipt,
and the legacy lane checks the descriptor path and package id.

### 3.1 Ownership

Each published entry carries an `owner` object derived from the installed
receipt, never from the request and never echoed from a manifest:
`ContributionDescriptor` denies unknown fields, so a manifest cannot plant one.

| Field | Meaning |
|---|---|
| `package` | The receipt's package id. The publisher also refuses a descriptor whose own `package` differs from its receipt. |
| `manifest_sha256` | The manifest hash the receipt recorded at install time. Empty only for a receipt old enough to have none; it is never invented. |
| `generation` | The committed registry generation the entry is published in. |

Owner data is derived, not stored, so a legacy receipt with no ownership
fields needs no migration: the first publish after an upgrade derives the owner
from the receipt itself, and a receipt that predates manifest hashing gets an
empty hash instead of a fabricated one. The registry is for display and
pre-checks; the writable-state check is §6.

The validator checks what the manager emits. `owner` is a registry-document
field only — a package manifest carrying one is still rejected as an unknown
field. When a descriptor has an `owner`, `validate_registry_document` requires
exactly these keys, an `owner.package` equal to the descriptor's `package`, a
`manifest_sha256` that is a lowercase sha256 or empty, and a non-negative
`generation`; on a document with a numeric `state_revision`,
`owner.generation` must equal it. An entry without `owner` is accepted for a
legacy-lane document, which is not what the manager publishes.

### 3.2 Tombstones, retention and expiry

Every committed generation also carries a `tombstones[]` array of retired
ownerships:

| Field | Meaning |
|---|---|
| `host`, `id` | The retired contribution. |
| `prior_package` | The package that owned it in the previous generation. |
| `prior_generation` | The generation it was last live in. |
| `reason` | `removed` or `transferred`. |

- A `(host, id)` that disappears from the previous committed generation, or
  that stays live under a different package, retires the previous ownership.
  An id that stays live under the same package keeps its entry and no
  tombstone.
- Entry and tombstone sets are disjoint: a live entry is never tombstoned for
  the package that currently owns it, and a package that re-registers its own
  id supersedes its own tombstone.
- Two generations are retained. An ownership retired at generation `G` was
  last live at `G - 1`, so its tombstone is part of generations `G` and
  `G + 1` and expires at `G + 2`. After expiry the id is unknown again, and a
  host denies it as `unregistered` rather than `revoked`.
- Tombstones are persisted in `state/registry.tombstones.json` together with
  the generation they belong to, and published in each host document.
- A corrupt previous generation is a stop, not a repair: the publisher refuses
  rather than publishing a diff it cannot verify.

The validator enforces the document form of those rules. `tombstones` must be
a list of objects with exactly `{host, id, prior_package, prior_generation,
reason}`; `host` matches the document, `id` and `prior_package` are package
ids, `prior_generation` is a non-negative integer, and `reason` is `removed` or
`transferred`. `(host, id)` may not be tombstoned for the package that owns it
in the same document (the sets stay disjoint), a `(id, prior_package)` pair may
appear once, and with a numeric `state_revision` a tombstone whose
`prior_generation + 2 < state_revision` is rejected as stale output. A document
without `tombstones` is accepted for the legacy lane; the manager always
publishes the array.

### 3.3 Transfer

A descriptor moves between installed packages in one transaction over both
receipts:

```text
scourge-pkg registry [--host tweaks|network] [--json]
scourge-pkg transfer <host> <id> --to <package> --generation N --approve
```

`--generation` is the committed generation `scourge-pkg registry` printed; it
is a compare-and-swap, not a hint. The source is resolved from the committed
registry, never from an argument, and the target must already be installed.
Before any write the transaction refuses a stale generation
(`stale-generation`), a future generation (`future-generation`), a missing
target, an id the source does not hold, a target that already declares the id,
and any other installed package declaring it.

The moved descriptor is re-targeted, not copied, and it is refused when the
target cannot back it:

- a moved `network` page is rewritten to `scourge-packages/<target>/Page.qml`,
  and every import path with it. Each rewritten path must be a file the target
  receipt actually installed under its adapter namespace; the page and import
  hashes come from those receipt records, so the source path and hash never
  survive a move. A target that does not ship the page is refused;
- a target that already contributes a page cannot take a second one;
- a moved control keeps its `apply.service` only if the target receipt declares
  it, as an installed unit (`<service>.service`) or a `provides` capability.
  The manager has no separate grant registry, so the receipt is the grant: a
  transfer never widens which package may call a service.

On success both receipts are rewritten, the target owns the entry in the new
generation, and the source keeps a `transferred` tombstone. A crash before the
completion marker is rolled back by `scourge-pkg recover`, which restores the
receipt snapshot and republishes the registry. A failed rollback keeps the
pending marker (and the failed receipt) instead of claiming success, so the
next mutation is refused with `transaction-pending` until `recover` verifies. A
transfer changes no host ABI and adds no control kind.

## 4. Descriptor shape

### 4.1 Tweaks control descriptor

```json
{
  "contract": "ui.contributions@1",
  "schema": 1,
  "host": "tweaks",
  "host_abi": "ui.host.tweaks@1",
  "package": "tweaks-night-mode",
  "type": "control",
  "controls": [
    {
      "id": "night-mode.cluster",
      "kind": "toggle",
      "title": "Cluster night mode",
      "description": "Keeps the cluster amber while projection is active.",
      "group": "Night mode",
      "order": 10,
      "default": true,
      "allow_driving": true,
      "apply": {
        "kind": "http",
        "service": "tweaks-core"
      }
    }
  ]
}
```

Control objects have `id`, `kind`, `title`, `order` and `apply`; `description`,
`group` and `allow_driving` are optional. `allow_driving` defaults to `false`.
The Tweaks host sets it to `true` for its controls by explicit owner decision:
Tweaks toggles and night-mode actions remain usable while the vehicle is
moving. Package installation, adoption and the split migration remain
Park-gated.
`apply.service` names a package-declared loopback service; the control id
determines the `/control/<control-id>` endpoint. The descriptor never carries
a URL, host, port, path, query, fragment or redirect target.

### 4.2 Network page descriptor

```json
{
  "contract": "ui.contributions@1",
  "schema": 1,
  "host": "network",
  "host_abi": "ui.host.network@1",
  "package": "scourge-wifi-client",
  "type": "page",
  "contributions": [
    {
      "id": "wifi",
      "type": "page",
      "title": "WiFi",
      "order": 10,
      "path": "scourge-packages/scourge-wifi-client/Page.qml",
      "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
      "generation": "2026-12-09T00:00:00Z",
      "imports": [
        {
          "path": "scourge-packages/scourge-wifi-client/component/Row.qml",
          "sha256": "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789"
        }
      ]
    }
  ]
}
```

A page contribution has `id`, `type: "page"`, `title`, `order`, `path`,
`sha256` and `generation`; `imports` is optional. The path is fixed and
package-owned: `scourge-packages/<package>/Page.qml`. The page and import
hashes are lowercase SHA-256 over the exact bytes. The generation is an
opaque, non-secret identifier that must change when the page or its import
closure changes.

**SHA-256 is integrity, not trust.** A page hash does not authenticate an
import. In-process QML/JS is trusted only when it belongs to an installed,
trusted package receipt; the host verifies every receipt-owned import and
rejects any import outside the package. No arbitrary paths or URLs are
loaded. The dynamic Network page loader remains **disabled** until the vendor
Qt 5.4.1 loader spike passes; the shipping fallback is a host-owned fixed
component map.

### Debloat plugins (2026-12-16 WIP — potentially unstable / partly tested)

> **POTENTIALLY UNSTABLE / PARTLY TESTED:** not full car-boot validated; keep
> controls off if stability matters. The removed SIGSTOP pause-gate experiment
> and research notes live on the alternate branch `debloat/vm-test`.
>
> **BREAKS UI LOAD — DO NOT USE (2026-12-21):** `tweaks-debloat-systemd-tune`
> is marked breaks UI load and was uninstalled from the car; its control is
> not installed/enabled on the car.

The seven `tweaks-debloat-*` packages contribute standard `toggle` controls
under group `Debloat` (titles `Tweak: Debloat - preload|dlt-throttle|home-qml|plugin-trim|smack-cache|systemd-tune|ui-gate`), all `allow_driving: true`, applying to `tweaks-core`; the six non-systemd-tune controls are `default: true`, while `systemd-tune` is **BREAKS UI LOAD — DO NOT USE**, now `default: false`, and uninstalled from the car. The Tweaks host group order
includes `Debloat`; no package QML is loaded. `tweaks-core` owns
`/rw_data/tweaks/debloat/<short>/` state and invokes the §2.6.1 exact
snapshot/restore helpers in each plugin package; logs remain under
`/log_data`. Mode V lab fixture `tweaks-debloat-plugins` run
`1797430031301218481` PASS is the pre-narrowing baseline (narrowed VM rerun
pending). Parked-car persistent toggle/restore validation passed 2026-12-16
and a narrowed two-plugin clean reboot succeeded; full seven-plugin clean-boot
validation remains pending (all-seven reboots hung at the Hyundai logo), so
all rows remain WIP. Core reconciles debloat only in long-running daemon mode;
one-shot `--status`/`--set`/`--once` modes do not mutate debloat state. Helpers
verify strict payload identity, mode/ownership/xattrs and atomic per-file/
plugin markers, re-apply changed payloads, and reject unverified restores
before clearing snapshots (2026-12-22, host/VM-tested only).

## 5. Control kinds and strict types

| Kind | Value | Required fields | Notes |
|---|---|---|---|
| `toggle` | boolean | `default` | Strict JSON boolean; no `0`/`1` coercion. |
| `slider` | bounded integer | `min`, `max`, `step`, `base`, `unit`, `default` | All integers. `step > 0`; `base` is the alignment origin; default and applied values must be `base + n*step` and inside `min..max`. |
| `select` | stable option id | `options`, `default` | Options are `{id,label}`; `id` is the stable identifier, `label` may change. Values unique; default present. |
| `timezone` | IANA string | `default`, `options_file`, `options_sha256` | The manager/host must supply the installed IANA catalog; a zone outside it is rejected. Options file is package-owned and hash-pinned. |
| `action` | none | `confirm` | Explicit no-value action; applies with `run: true`. `danger` optional. |

`id` is exactly `^(?!.*\.\.)[a-z0-9][a-z0-9.-]{0,63}$` and is unique per
host across controls and pages. `order` is an integer `0..10000`.

There is no `depends_on` field in `ui.contributions@1`. The Tweaks host
therefore hard-codes the two owner-approved pairs it needs
(`auto-dst.zone` on `auto-dst.enabled`, `disclaimer.timeout` on
`disclaimer.enabled`) and shows a hint instead of leaving a control that looks
active but does nothing. A generic dependency expression would be a descriptor
contract/schema revision, not a host-side convention.

### Disclaimer mismatch (resolved for the contract)

The legacy sources disagree: `docs/07-packages.md` says 1–10 s,
`packages/tweaks/SPEC.md` says 0–10 s, and `packages/tweaks/README.md` /
the legacy API table say 1,000–10,000 ms plus a separate `disclaimer_auto`
flag. The contract resolves this without a sentinel:

- `disclaimer.enabled` is a `toggle`; it is the only enable/disable flag.
- `disclaimer.timeout` is a `slider` with `min: 1000`, `max: 10000`,
  `step: 250`, `base: 1000`, `unit: "ms"`, `default: 2000`.
- `0` is **not** a valid slider value and no longer means “immediate”. The
  legacy `0 = immediate` alias is not part of `ui.contributions@1`.
- The shipped `tweaks-disclaimer` manifest uses this slider (1000–10000 ms,
  step 250, base 1000, default 2000).

## 6. State, apply and `state_revision`

A host reads the serialized registry document
`{contract, schema, host, state_revision, descriptors[], tombstones[]}`
(validated by `validate_registry_document`), including an opaque
`state_revision` string. The
revision covers **registration and authoritative writable state**: descriptor
installation/removal, package replacement, backend restart, and any backend
configuration change that affects the host. It is not just a file mtime.

Apply requests carry the host explicitly in the body (`validate_apply_request`
checks `{host, state_revision, value|run}`). The canonical route is:

```text
POST /ui/contributions/<id>
```

The shipped manager does not serve this mutating route yet; only the
read-only `GET /ui/contributions?host=...` registry is implemented
(docs/25 §2.8). The write contract below is the target for the host lane, not
available behavior.

The body carries the host (repeated for defense in depth):

```json
{"host": "tweaks", "value": true, "state_revision": "<last seen>"}
```

For an action: `{"host": "tweaks", "run": true, "state_revision": "<last seen>"}`.

### 6.1 The control route (WS1)

`scourged` serves the apply path on a **mode-0600 Unix socket** at
`/run/scourge/control.sock`. Qt 5.4 cannot POST to a Unix socket, so the
owning package daemon exposes the loopback-only HTTP bridge
`POST 127.0.0.1:<declared-port>/v1/apply`. The same route also accepts the
payload as a `GET ...?payload=<urlencoded JSON>` fallback: the car's stock QML
network stack has been observed to fail a cross-origin POST with status 0
while its GET path works. The body and the query carry the same JSON, the
manager still authorizes every apply, and the bridge never returns the
capability to QML. The fallback is limited to idempotent value applies; an
action is never replayed automatically, because it may already have run before
the response was lost. The page sends the registry generation from the
contributions document as `state_revision`; the core's `/control` read counter
is separate and travels only as `core_rev` in the capability mint. Sending the
read counter as `state_revision` is a stale/future-generation refusal. The Tweaks host's bridge is `tweaks-core` on
`127.0.0.1:8091`; the control plane itself never leaves loopback.

```text
QML POST /v1/apply {host,id,value|run,state_revision}
  (or GET /v1/apply?payload=<urlencoded same JSON>)
  -> bridge adds core_rev, POST /v1/control            (mint)
  -> bridge validates the capability for its own core_rev
  -> bridge POST /v1/control/redeem                    (consume)
  -> bridge applies locally, returns {ok,id,value,status,state_revision,core_rev}
```

Under the guard the manager re-resolves `(host, id)` against the committed
registry **and** the owning receipt, and refuses:

| Code | Meaning |
|---|---|
| `unregistered` | the `(host, id)` was never registered, or its tombstone expired. |
| `revoked` | the id was withdrawn, or it moved owner (a transfer) since the capability was minted. |
| `unowned` | the registry names a package whose receipt is missing, has a different manifest hash, or no longer declares the id. |
| `stale-generation` / `future-generation` | a counter is lower / higher than the committed one. |
| `replayed-nonce` / `expired-capability` | the single-use capability was already redeemed / outlived its 30-second lifetime. |
| `peer-mismatch` / `peer-unknown` | the dialer is not the socket owner, or `SO_PEERCRED` was unavailable. |

The capability binds `host, id, owner_package, owner_manifest_sha256,
registry_generation, core_rev, nonce, expiry` and a digest of the intended
`value`/`run`, so one capability authorizes exactly one intent.

**Two counters, bound separately and never compared to each other.** The
registry `state_revision` is an opaque string; the manager owns the committed
value, so both directions are refusals. The Tweaks `core_rev` is the core's
own integer; the manager binds the value it was given and refuses a value that
moved between mint and redeem, while the core itself — the only authority for
that counter — refuses a capability whose `core_rev` is not its current
revision. A missing or empty `state_revision` is rejected; a stale revision
returns `409` with **no side effects**. The UI drops pending edits and re-reads.

Rules:

- A missing or empty `state_revision` is rejected; a stale revision returns
  `409` with **no side effects**. The UI drops pending edits and re-reads.
- The server re-validates the exact host ABI, package ownership, control id,
  value schema, current revision and gear state at the actual mutation
  boundary. It re-checks after queueing, immediately before the write/commit;
  a state change while queued aborts instead of applying.
- The response returns the **confirmed** state and the new revision:
  `{host, id, state_revision, status, value?, error?}`. Never report success
  from the request alone.
- An ambiguous action result (timeout/connection loss after sending) is not
  auto-replayed. Re-read state/receipt and let the owner decide; the host must
  not silently duplicate a reboot-like or system-changing action.

## 7. Parked/gear gate and apply authorization

Mutating controls are parked-gated by default (`allow_driving: false`):

- `parked` → allowed;
- `driving` → `403`;
- `unknown` or unavailable vehicle state → `403`, fail closed with
  **“Vehicle state unknown — changes locked.”**

The check is enforced at the mutation boundary, not only when the page loads.
If the gear/vehicle source is unavailable, the legacy bridge is **read-only**;
it does not fall back to “probably parked.” `allow_driving: true` is an
explicit, reviewed exception. The Tweaks controls set it to `true`; the
Reboot tile also sets it for the platform page host. Reboot's restart service
keeps its own separate while-driving exception.

**Loopback is transport, not authorization.** A descriptor never supplies an
apply URL or redirect. It names a service; the control id names the endpoint;
the platform resolves the installed service package's declared HTTP port and
constructs:

```text
http://127.0.0.1:<declared-port>/control/<control-id>
```

The manager must supply each package's service grants, installed packages and
declared ports; `validate_apply` requires them, so a descriptor cannot target
an unrelated installed service. It must enforce loopback
`127.0.0.1` only, reject redirects, use a per-package capability token for the
package call, bound response size/time, and refuse an undeclared service/port.
The UI cannot point the manager at an arbitrary host, DNS name or port.

The WS1b route keeps that shape without overclaiming: the capability is a
one-shot registration token, **not** a credential that authenticates a
package. Two facts bound the claim — the socket is root-owned and mode 0600,
and every package daemon is root, so the token distinguishes *registrations*,
not *callers*. No signing, no trust store, no per-package uid.

## 8. Duplicate and ownership blocking

A duplicate `(host, id)` is a mechanical install block, whether it is a
control or a page, inside one descriptor or across packages. There is no
“last one wins” and no order-dependent override.

Also blocked:

- a package contributing to a host ABI it does not own;
- a host that is not installed or does not provide the exact capability;
- a package that is not installed;
- a descriptor whose `package` does not match its installed receipt, or whose
  `owner.package` is not the receipt that carries it;
- a transfer to a package that already declares the id, or while any other
  installed package declares it (docs/26 §3.3);
- a `control` descriptor on `network`, or a `page` descriptor on `tweaks`;
- a page path outside `scourge-packages/<package>/Page.qml`;
- more than one page per package, duplicate page ids, duplicate import paths
  or a page importing itself;
- a page/import hash that does not match the receipt (the manager checks
  the generation when publishing);
- a timezone not in the installed catalog;
- an apply service/port not declared by the installed service package.

## 9. Adapter and host contract

The HomeScreen adapter owns the viewport and input, not the package page:

- `open()`/`close()` are idempotent; repeated calls do not stack overlays.
- The adapter owns `y: 90`, `height: 630`, the input shield and focus. A page
  is clipped to that viewport and cannot draw under the status bar.
- Reload is **generation-based**. A `state_revision` change alone is not proof
  that executable QML changed; the adapter compares the contribution
  generation and reloads the whole page/import generation when it changes.
- Advanced and All Apps surfaces are supported separately at 1280 and 1920;
  Basic home remains unsupported for custom tiles per `docs/25`. A failed
  surface does not silently fall back to a different layout; it reports its
  own state.

## 10. Network host and repositories

The Network host consumes the same contract with `host: "network"` and
`type: "page"`. Each network subpackage is a SCOURGE package with its own
manifest and one `Page.qml` tab (the `networking` host package, the
`networking-ssh` override and `netbridge` are schema-2 bundles; the legacy
`wifi` package retains its USB lane). The Network host owns the tab bar,
visibility, focus, Exit, popup and error handling; the provider owns only its
page and backend. The shipped fixed-map host currently uses `GET /packages`
membership plus a reviewed catalog rather than the `ui.contributions@1`
registry; dynamic registry-driven pages remain blocked pending vendor Qt 5.4
evidence. See `docs/38-installation-and-migration.md` for the manager-first
install/migration flow.

Dynamic page loading is a **security boundary**, not a registry convenience:

- fixed package id to fixed `/app` path; never arbitrary registry URLs;
- validate the complete QML/JS/qmldir/plugin import closure, ownership,
  modes and non-writable ancestors;
- host-sized clipped viewport; only the active tab loads and polls;
- `Loader.Error` isolates load failure only, not runtime JS faults or native
  crashes;
- prove good load, relative imports, resize, switch/unload, missing/bad page,
  and same-path update on vendor Qt 5.4.1.

Until that spike PASSes, dynamic Network pages stay disabled and the host
uses its fixed component map. Mark the dynamic path **BLOCKED**, not PASS.

Repositories: the owner decision is **one repository, the main SCOURGE repo**.
It owns the contract, schema, validator, manager, adapter, shared validators
and integration tests, `docs/25` and this document, and the package sources
(listed in docs/25 §7). There are no dedicated per-package repositories and no
active step to create them; a future publish/split would be a separate owner
decision.

Every first-party package in this repo carries:

- `README.md`, `SPEC.md`, and a package `.gitignore`;
- the repository-level `AGENTS.md` contributor standards;
- `LICENSE` `AGPL-3.0-only` at the repo root and `NOTICE` for third-party
  components;
- SPDX headers on every first-party file;
- a schema-2 `manifest.json` (the manager implements schema 1 and 2;
  `docs/25` specifies the current contract), `ui/contributions.json` where
  applicable, build/test scripts, policy checks, and fetch-not-vendor scripts
  for any third-party/OEM input;
- no OEM/vendor binaries, firmware images, keys or personal data. Phase 1 is
  repo trust plus hash pinning: the build produces a `.scpkg` whose hashes are
  pinned, and the core manager consumes it unsigned with explicit owner consent
  (`--allow-unsigned`). Signing (`manifest.sig`) is external to this
  workstream; Package Management owns the signed release set;
- a pinned `ui.contributions@1` version and a pinned `docs/25`/`docs/26`
  contract revision. Do not fork the validator.

The package lane stays in the main repo: `tweaks-core`, the Tweaks host suite,
each tweak module, `reboot`, then the Network host and each provider. Each
package still needs its own review, license/provenance gate, signed bundle
(when Package Management supplies it) and integration test before it is
treated as release-ready.

## 11. Legacy split constraints (TS6 acceptance)

TS0 recorded these requirements for the later split; the split implements the
package side offline (docs/25 §6). They remain acceptance criteria for the car
run.

- **Two backup classes.** The pre-split monolith snapshot is separate from
  stock/prior-layer backups. Never use a pre-split patched QML/standby file as
  the stock restore point.
- **Quiesce and verify.** Stop/disable the old service, verify the process and
  port are gone, and release cluster/front overrides before starting the new
  core.
- **Config migration.** Migrate v2 → v3 preserving values and owner data.
- **Marker limitation.** The split marker is advisory, not a security
  boundary; a root legacy stick can still write. Guard the legacy installer
  and restore, and document the limitation.
- **Legacy restore removes `config.conf`.** The current monolith restore
  script deletes configuration. After a split, rollback must restore config
  from the snapshot and the old restore stick must be blocked or explicitly
  redirected.
- **Reboot independence.** Reboot has its own service/port/data. Prove
  removing Tweaks leaves Reboot working and removing Reboot leaves Tweaks
  working.
- **Legacy routes.** The legacy USB split/restore routes are deprecated for
  new installs; the migration decision matrix and retained restore/recovery
  tooling are in `docs/38-installation-and-migration.md`.

## 12. Validator and tests

`packages/common/ui_contributions.py` is the stdlib-only executable validator.
It validates contract/host ABI, host/type capability, control kinds, strict
types, duplicate `(host,id)`, platform-owned apply mappings, declared
service grants and installed-package/host membership, page path/hash/
generation and import closure, installed timezone catalog, `state_revision`,
the parked gate and the confirmed response. Receipt ownership and the exact
installed host ABI remain manager checks.

```sh
python3 packages/common/ui_contributions.py path/to/ui/contributions.json
python3 packages/common/ui_contributions.py descriptor.json \
    --ports ports.json --files files.json --timezones zones.txt
python3 packages/common/ui_contributions.py --registry \
    /rw_data/scourge/ui/registry/tweaks.json
python3 packages/common/test_ui_contributions.py
```

`--registry` validates a published document instead of a package descriptor:
the document fields, the descriptor `owner` blocks and the `tombstones` array
(§3.1, §3.2). `sh packages/manager/tests/test_contrib_ownership.sh` feeds
manager-published generations through the same validator end to end.

The JSON Schema is `packages/common/ui-contributions.schema.json`. The Python
validator is authoritative for cross-field rules the schema cannot express
(package ownership, service ports, duplicate keys, timezone catalog, gear
state).

## 13. Repository decision (owner, 2026-12)

The earlier dedicated-repository plan is retired. The owner decision is to
keep the package platform and all eight TS6 packages in the main SCOURGE
repo. There is no active "create a repo" step; the former `gh repo create`
sequence and per-package repository mapping are history, not instructions.

Consequences:

- One review/gate pipeline (`AGENTS.md`, `packages/common/test_*`,
  `scripts/policy_check.py`, the VM suite) covers docs, manager, adapter and
  packages.
- Package boundaries stay enforceable in-tree: one package directory, one
  schema-2 `manifest.json`, one source `ui/contributions.json`, one test entry
  point.
- Release bundles can still leave the repo as hash-pinned `.scpkg` artifacts;
  signed bundles are supplied externally by Package Management. Publication is
  a separate owner decision.
- A future split, if any, must start from a fresh owner decision and cannot
  cite this section as authorization.

## 14. Scope note

TS0 introduced only the contract, schema and validator. The Tweaks/Reboot
split, schema-2 manifests, manager registry publication and adapter host have
since landed separately and are tracked in docs/25 §7–§8. The Network page
loader remains out of scope here and is still WIP.

## 15. Out of scope for TS0 (historical)

TS0 does not implement the Tweaks host, core daemon, package manifests,
adapter registry, legacy migration, Reboot split, or Network page loader. It
defines and tests the contract those changes will consume.


> Writable controls use the **core's** revision, not the manager registry generation. The core re-checks a fresh Park before every mutation; a client-only acknowledgement is not authorization.
