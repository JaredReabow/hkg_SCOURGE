# Manager parser/planner/transaction check

Everything in this file was run offline on the builder host. There is no VM or
car evidence here.

## Merged tree (authoritative)

Base commit `0386bea`, branch `battery/l1-main` — the merged platform tree this
package is validated against. The table was re-run in this worktree after the
independent-review fixes (H1/H2/M1–M5/L1–L3) and the rebase onto main.

| Command | Observed result |
|---|---|
| `sh packages/manager/scripts/build.sh` | exit 0; five static musl binaries written to `packages/manager/out/bin/`; `manifest.sha256` verifies |
| `sh packages/manager/scripts/test.sh` | exit 0; **405 passed, 0 failed, 1 ignored** across 22 test binaries, plus `PASS: contract schema fixtures`, `PASS: update_gates.json matches patch_validators.py and 03b_patch_smack.py`, the source CLI suite and the manager update/healthcheck/rollback suites |
| `cargo test -p scourge-core --features test-hooks --lib failpoint` | exit 0; 3 passed (`every_declared_point_is_unique_and_named`, `selection_parses_point_occurrence_and_rejects_unknown_names`, `armed_agrees_with_the_compile_gate`) |
| `cargo test -p scourge-core --features test-hooks --test faults` | exit 0; 10 passed, 1 ignored (the child-process driver) |
| `python3 scripts/policy_check.py all` | `policy_check: clean [all, full]` |
| `git diff --check` | clean |
| `SCOURGE_PKG_BIN=…/scourge-pkg BATTERY_LEGACY_DAEMON=<released b16a daemon> sh packages/battery/package/tests/run_all.sh` | exit 0; manifest, bundle, adapter QML, plan/apply/remove/rollback and legacy adoption/remove fixtures PASS |

Earlier review rounds recorded 302 and then 307 tests on the pre-rebase tree;
the current tree runs **405 passed, 1 ignored** on `0386bea`, and the two
`test-hooks` runs above add 10 + 1 ignored and 3 passed. The VM package-manager
suite (`tests.test_package_manager`) also passes 23 cases against this build.

## Pre-merge branch evidence (`battery/l1-platform` @ `34bf19c`)

The table below was recorded before the platform branch was merged into
`battery/l1-main`. It is kept as history, not as current evidence: the numbers
and the base commit are the pre-merge ones.

| Command | Observed result |
|---|---|
| `sh packages/manager/scripts/build.sh` | exit 0; five static musl binaries written to `packages/manager/out/bin/`; `manifest.sha256` verifies |
| `sh packages/manager/scripts/test.sh` | exit 0; **141** tests: `126` core + `2` logd + `3` micomd + `2` term + `8` CLI (`scourged`), plus `PASS: contract schema fixtures` and `PASS: update_gates.json matches patch_validators.py and 03b_patch_smack.py` |
| `python3 scripts/policy_check.py all` | `policy_check: clean [all, full]` |
| `SCOURGE_PKG_BIN=…/scourge-pkg BATTERY_LEGACY_DAEMON=<released b16a daemon> sh packages/battery/package/tests/run_all.sh` | exit 0; manifest 13 tests OK, bundle 7 tests OK, adapter QML offscreen contract/render PASS, plan/apply/remove/rollback fixture PASS, legacy adoption/remove fixture PASS |

Before this round the same base ran **118** manager tests (`103` core + `2` +
`3` + `2` + `8`). The adoption module now carries 29 schema-2 tests in place of
the previous 8, a net +21, and the manifest module gained two schema/parser
contract tests; the 141 total above includes them.

## Contract schema fixtures

`packages/manager/tests/test_contract_schema.py` (run by
`packages/manager/scripts/test.sh` after the cargo tests) validates the shared
fixtures in `packages/manager/contract/fixtures/` against
`packages/manager/contract/manifest-v2.schema.json` and
`adoption-catalog-v2.schema.json` with a first-party JSON-Schema subset
validator — no third-party dependency, the gate stays offline. The Rust test
`adopt::tests::contract_fixtures_agree_with_the_parser` reads the *same* files
and asserts that `Manifest::from_json` and `LegacyCatalog::parse` accept the
valid fixtures and reject the invalid ones, then mutates the valid manifest and
catalog through the same concrete cases (id, lineage, data path, payload path,
destination, contribution import path, tile path, prior hash, owner-link
target, inventory path, external unit path, account path) so a schema and the parser cannot drift
apart on a fixture or on a rule. One rule per invalid fixture: where a fixture
carries a cross reference (a payload path, a declared file under an inventory),
both sides move together so the rule under test, not a dangling reference, is
what rejects the document.

The 33 fixtures are `manifest-valid.json`, `manifest-valid-contribution.json`,
`manifest-valid-tile.json`; `manifest-invalid-prior.json`,
`manifest-invalid-payload.json`, `manifest-invalid-payload-dot.json`,
`manifest-invalid-destination-dot.json`, `manifest-invalid-id.json`,
`manifest-invalid-lineage.json`, `manifest-invalid-data.json`,
`manifest-invalid-contribution.json`, `manifest-invalid-tile.json`;
`adoption-valid.json`, `adoption-valid-owner-link.json`,
`adoption-valid-id-dotted.json`, `adoption-valid-id-alnum.json`,
`adoption-valid-service-unit.json`; `adoption-invalid-inventory.json`,
`adoption-invalid-inventory-empty.json`,
`adoption-invalid-inventory-trailing.json`, `adoption-invalid-external.json`,
`adoption-invalid-external-dot.json`, `adoption-invalid-external-dotdot.json`,
`adoption-invalid-account-srv.json`, `adoption-invalid-account-media.json`,
`adoption-invalid-owner-link.json`, `adoption-invalid-owner-link-trailing.json`,
`adoption-invalid-id-dot.json`, `adoption-invalid-id-dotdot.json`,
`adoption-invalid-id-dotdot-substring.json`,
`adoption-invalid-id-leading-dash.json`, `adoption-invalid-id-separator.json`,
`adoption-invalid-service-unit.json`.
Prior pins stay uppercase-tolerant (`^[0-9a-fA-F]{64}$`) for schema-1/2
compatibility. Observed: `PASS: contract schema fixtures`.

Rules the two sides now share, each with a fixture or a matrix case on both
sides: a raw `.`/`..`/empty component is rejected in every catalog and manifest
path (never normalized away); a contribution path rejects any `..` anywhere in
the string, so `scourge-packages/fixture/a..b.qml` fails while
`scourge-packages/fixture/Page.qml` passes, **except** a relative tile path,
which runs the payload rule: `scourge-packages/fixture/a..b.qml` is a legal
tile and `scourge-packages/fixture/../x.qml` is not; an external file is exactly
`/etc/systemd/system/<name>`, where the name is neither `.` nor `..` but may
contain dots (`a..b.service`); an account `path` uses the managed allowlist
(`/etc/passwd` yes, `/srv/x` and `/media/x` no); managed files, owner data,
owner links and the inventory root are under `/rw_data`, so `/etc/legacy`,
`/app/share/legacy` and `/usr/bin/legacy` are rejected everywhere; a
`restore_source` (package or host variant) is under the inventory or on
`/media` (`/media` and `/media/legacy-backup` yes, `/media/../x` and
`/medias/x` no). Catalog `legacy_id`/`package` are one path component each
(`battery.legacy` and `wifi1b` yes; `.`, `..`, `a..b`, `-x`, `x/../y`, `x.`,
`x-`, `x/y`, `Battery` and a 65-character id no), and `service` is a plain
unit name (`battery-daemon.service` yes; `--now`, `../../evil.service`,
`x.service/../y`, `.service`, `battery-daemon`, `battery daemon.service` no,
empty meaning "no unit").

## Parser

The generated package manifest is parsed by the real manager, not a mock: the
apply fixture builds the bundle and `scourge-pkg plan` accepts it. Observed
synthetic-vendor plan `plan-ba60fdb316ed4939`, consent
`ed191876762727ad79d40aeaba948c7fdee62ffd1e0e9c2a387b31be86d3fb06`; the
matching remove plan is `plan-2113dbaeeca8011a`, consent
`7586ed77f3ec3a5e492831870094e87ef835386e9953dad8c0c8e9017d05f701`; the forced
`enable` failure rolls back under the initial plan (`rc=1`). The fresh-install
manifest still has no `adopt` object and declares the package-owned
vendor-copy system change (`tests/test_manifest.py`,
`tests/test_apply_fixture.py`).

The package manifest contract is unchanged by this round; the documented
schema-2 contract lives at
`packages/manager/contract/manifest-v2.schema.json`.

## Legacy adoption

The catalog is now **schema 2** (contract:
`packages/manager/contract/adoption-catalog-v2.schema.json`). A set is a
complete captured file list matched by exact sha256/size/mode; exactly one set
may match, and a set's external files are checked against every other set so a
mixed inventory cannot pass. `inventory_path` must be a directory under
`/rw_data` (`/app` host QML is A2 `migrate`, never A1 adoption); `external_files`
are only exact `/etc/systemd/system/<unit>` paths. Every symlink in the
inventory must be a declared `owner_link`, including under `owner_data`, and no
declared path may sit under a symlinked parent. `owner_links` store the symlink
itself, and prior service active/enabled state is captured — enablement as
`Option<bool>`, because a receipt written before it was captured (or an
adoption with the service seams off) must never turn "unknown" into an active
disable on removal. Schema 1 (`any_of`) catalogs are rejected, not upgraded.

Catalog ids are a security boundary, not a formatting rule. `legacy_id` and
`package` are one path component each (`^[a-z0-9][a-z0-9.-]{0,63}$`, no `..`,
no leading or trailing `.`/`-`, never `.` or `..`), a duplicate
`(legacy_id, package)` pair is rejected like any other duplicate, and the
deletion side is guarded independently: `backups/<id>` and
`backups/<package>/<txn>` are only built when the tail is a single path
component and the result is a direct child of `backups/`, so a crafted receipt
id cannot widen a `remove` beyond the package's own backup tree. The `service`
field and every external file must be a plain unit name
(`^[A-Za-z0-9:_.@-]+\.service$`, no leading `-`, no separator), and a set's
adopted external unit must be the declared service. Removal also fails closed
when an owner link's parent became a symlink after adoption: nothing is
created outside the inventory and the receipt is kept for the retry.

`tests/test_adopt_fixture.py` runs the real `scourge-pkg adopt` / `remove` with
the released legacy daemon (`b16ad049…0082b0b`, `1165576` bytes, mode `0755`)
from `BATTERY_LEGACY_DAEMON`, the schema-2 catalog in
`legacy_catalog.example.json`, a fake systemctl and a disposable FS root. It
verifies the complete `s2-b16a` set, the dry-run fields (`set_id`, `verified`,
`service_active`, `service_enabled`, `snapshot_bytes`, `snapshot_inodes`),
stops the legacy unit, writes a `legacy-adopted` receipt with the captured
active/enabled state, removes the receipt, restores the unit and preserves
owner data. Observed: `legacy_daemon_sha256=b16ad049cbc277d823ef9e7ae989f634b605623cba9cf824c1cda9d6c0082b0b`,
`adopted=battery.legacy`, `PASS: Battery legacy adoption/remove fixture`.

Slack in the fixture is deliberate: the example catalog pins the owner-provided
released daemon as its one captured asset (`set_source:
owner-asset:<b16a sha256>`). The generated catalog with the installer-manifest
pin, `legacy_priors.json` and `adopt_inventory.json` belong to L2 and are not
regenerated here.

The manager's catalog inventory is single-root. The legacy Battery QML/unit at
`/app` and `/etc` cannot be adopted in the same receipt as `/rw_data/battery`;
their exact hashes remain in `legacy_priors.json` for the adapter/migration
lane. This is the remaining platform limitation, not a missing Battery hash.
Schema-2 `external_files` can carry the exact unit once the catalog declares
it; `/app` host QML stays A2 `migrate`, never A1 adoption.

## Known limitations (A1, offline)

- **A1 removal is not crash-safe (WIP).** `apply` drops the installed record as
  part of the remove commit, before the post-commit restore runs. A restore that
  *fails* writes the record back, so a retry still has the snapshot and the
  captured service flags; a **crash** between the commit and that write loses
  the receipt. The A2 inverse (`remove_migrated`) does not change this path: it
  is a separate ordered dispatch for a receipt a migration wrote, and it keeps
  the migrated receipt until its own commit record is durable — the migration
  marker is removed only after that record lands, so a crash between the two
  leaves the receipt and its marker together for recovery to roll back. Do not
  describe A1 removal as crash-safe.
- **Owner-link object xattrs are out of scope for A1.** A managed or external
  file carries its `security.SMACK64*` labels into the snapshot and back; a
  symlink object's own xattrs are neither captured nor restored, and no claim
  says otherwise. A catalog that needs them must add a separate field with its
  own fail-closed rule.
- The unprivileged suite runs the fail-closed SMACK branch only. The positive
  round-trip **was** proven separately by running the already-built test
  binary as root (no build as root, no build-output ownership change):
  `sudo -n env TMPDIR=/tmp <target>/debug/build/scourge-core/<hash>/out/scourge_core-<hash> adopt::tests::smack_xattrs_round_trip_or_fail_closed --exact --nocapture`
  → `1 passed` with no `SKIP` line, i.e. the declared `System::Shared` label was
  snapshotted and restored after a `System::Local` overwrite. The label set/read
  path is therefore proven on this host; the plugin-level A1 flow on the car is
  still unproven.
- Service stop, restart and the two-direction restore run against a fake
  `systemctl`, not real systemd. The inverse proves every unit it services is
  inactive before the first file is deleted, and a fake `systemctl` that ignores
  `stop` stops it.
- The inverse restores each file's mode, owner and `security.SMACK64*` labels
  from the migration snapshot entry, before `daemon-reload` and before the
  legacy unit starts; the unprivileged suite exercises the fail-closed branch
  when a declared label cannot be applied.
- `host_variants`, `restore_source`, `migration` and `provides` are consumed
  by A2 `migrate` (implemented offline, car-pending); the shipped Battery
  catalog example still has `host_variants: []` pending an owner capture, and
  `remove_migrated` remains WIP/internal (`docs/25` §4.1–4.2). 2.0.0 has only
  a 2026-12-16 car deployment smoke (basic status/feed checks); 1.0.2 was
  never deployed or car-validated, and the 2026-12-08 preheat run in
  READY/gear 5 is the only car-validated battery behaviour (Park and opt-in
  countdown not validated).

## P0.2 — tracked Battery QML/icon provenance audit

Evidence used: in-file SPDX headers, `legacy_priors.json` exact pins, and
`packages/battery/scripts/make_icons.py` reproducibility (regenerating both
icons in a temp dir produced the tracked hashes exactly).

| Path | Provenance | Evidence | Disposition |
|---|---|---|---|
| `packages/battery/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/BatteryPage.qml` | first-party | SPDX header + `BATTERY_PAYLOAD_260128` marker | keep |
| `packages/battery/artifacts/qml/AppHomeScreen/qml_eco3.0/component/BatteryTile.qml` | first-party | SPDX header + payload marker | keep |
| `packages/battery/artifacts/qml/AppHomeScreen/qml_eco3.0/component/BatterySwitch.qml` | first-party | SPDX header + payload marker | keep |
| `packages/battery/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml` (`d8271348…`) | **OEM-derived** (stock QHMI Advanced patched by `scripts/patch_advanced.py`) | no SPDX header; hash matches the `Advanced.qml` prior | never-carry in the B repo/release; still built into the legacy USB installer media by `scripts/build_payload.sh` |
| `packages/battery/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.hello.qml` (`918b86a5…`) | **OEM-derived** | no SPDX header; hash matches the `Advanced.qml` prior | never-carry; legacy installer media only |
| `packages/battery/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.hello_wifi.qml` (`a9583587…`) | **OEM-derived** | no SPDX header; hash matches the `Advanced.qml` prior | never-carry; legacy installer media only |
| `packages/battery/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.wifi.qml` (`6cadb980…`) | **OEM-derived** | no SPDX header; hash matches the `Advanced.qml` prior | never-carry; legacy installer media only |
| `packages/battery/backup/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml` (`6ae95ac5…`) | **OEM-derived** (stock backup layer) | no SPDX header, no payload marker | never-carry; legacy installer backup payload |
| `packages/battery/backup/hello/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml` (`48415e94…`) | **OEM-derived** (Hello-layer backup) | no SPDX header; `HELLO_PAYLOAD` marker | never-carry; legacy installer input to `hello_base.md5` |
| `packages/battery/artifacts/assets/battery/battery_icon_d.png`, `battery_icon_n.png` | first-party | regenerated byte-identically by `scripts/make_icons.py`; hashes match the installer priors | keep |
| `packages/battery/package/HomeScreen/scourge-packages/battery/Page.qml` | first-party | SPDX header; listed in `payload_sources.json` | keep |
| `packages/battery/package/component/scourge-packages/battery/Tile.qml`, `packages/battery/package/component/scourge-packages/battery/BatterySwitch.qml` | first-party | SPDX headers; listed in `payload_sources.json` | keep |
| `packages/battery/package/systemd/battery-daemon.service` (`2f07316f…`, 1451 bytes) | first-party | listed in `payload_sources.json`; the packaged unit, distinct from the legacy installer unit prior | keep |
| `packages/battery/artifacts/systemd/battery-daemon.service` (`89a35bd4…`, 1271 bytes) | first-party | matches the legacy installer unit prior in `legacy_priors.json` | keep; legacy installer media |

The managed package bundle (`build_bundle.py` + `payload_sources.json`) carries
only the first-party rows above; no OEM QML, screenshot or capture is carried
by the A2 package payload. The OEM-derived rows remain in the legacy USB
installer path until the un-publish decision. No OEM bytes, captures or
screenshots were added in this round.
