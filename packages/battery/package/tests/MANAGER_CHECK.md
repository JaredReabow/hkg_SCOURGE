# Manager parser/planner/transaction check

The current model/planner is main `1263a56`. The fresh-install manifest has no
`adopt` object and declares the package-owned vendor-copy system change.

## Parser

A temporary `crates/scourge-core/tests/battery_manifest.rs`:

```rust
use scourge_core::manifest::Manifest;

#[test]
fn battery_manifest_parses() {
    let bytes = std::fs::read("path/to/generated/manifest.json").unwrap();
    let manifest = Manifest::from_json(&bytes).expect("battery manifest must parse");
    assert_eq!(manifest.id, "battery");
    assert!(manifest.adopt.is_empty());
}
```

`cargo test --offline --locked -p scourge-core --test battery_manifest` passes.
The read-only vendor source
`/usr/bin/dbus-send -> /rw_data/battery/bin/CANService` is accepted.

## Real plan

`scourge-pkg plan` against a disposable filesystem root containing the pinned
260128 `/usr/bin/dbus-send`, with `vehicle.json` set to a fresh P:

```text
plan_id: plan-abe5b142a24e5f3a
consent_fp: 37aef1327d136382184825f353c848c07ec01f1d9518b5fcbb50a82533f982a9
```

Expected hard warnings: multi-step, package UI code, unsigned bundle (H1), and
vendor/OEM copy. The unsigned warning is a local-preview fact, not an install
claim.

## Apply/remove/rollback fixture

`tests/test_apply_fixture.py` runs the real `scourge-pkg apply` and `remove`
against a temporary `SCOURGE_FS_ROOT` with a fake `systemctl`:

- apply writes the daemon, helpers, adapter QML/assets, unit and CANService;
- the unit is enabled and started;
- remove removes all package files and stops/disables the unit;
- `/rw_data/battery` owner data survives;
- a second fixture forces `enable` to fail and verifies every package file is
  rolled back.

Observed synthetic-vendor fixture plan: `plan-5bc5eeb518c21cf2`
consent `7adae4f068b2248521e15c849dff011421ef3cfcd68dfdbfde52dd19b40ce6a4`.
Run against the real vendor pin (`BATTERY_APPLY_REAL_BUNDLE` +
`BATTERY_VENDOR_SOURCE`), the same apply/remove/rollback fixture passes with
apply plan `plan-abe5b142a24e5f3a` and remove plan
`plan-7c9825c0942b0079`.

## Legacy adoption

`tests/test_adopt_fixture.py` uses the exact released legacy daemon prior
`b16ad049…0082b0b` / `1165576` bytes from
`BATTERY_LEGACY_DAEMON`, the catalog in `legacy_catalog.example.json`, a fake
systemctl and a disposable FS root. It verifies the exact daemon variant,
stops the legacy unit, writes a `legacy-adopted` receipt, removes the receipt,
restores the unit and preserves owner data.

The manager's catalog inventory is single-root. The legacy Battery QML/unit at
`/app` and `/etc` cannot be adopted in the same receipt as `/rw_data/battery`;
their exact hashes remain in `legacy_priors.json` for the adapter/migration
lane. This is the remaining platform limitation, not a missing Battery hash.

The main `1263a56` manager suite passes 102 tests (`87` core + `2` logd +
`3` micomd + `2` term + `8` CLI) plus update-gates parity.
