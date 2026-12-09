# Manager parser/planner check

The Phase 1B model/planner is main `9c2bc34`. The fresh-install manifest has no
`adopt` object and only the package-owned vendor-copy system change.

## Parser

Add a temporary test under `crates/scourge-core/tests/`:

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

Run `cargo test --offline --locked -p scourge-core --test battery_manifest`.
The fresh manifest **passes**; the read-only vendor source
`/usr/bin/dbus-send -> /rw_data/battery/bin/CANService` is accepted.

## Planner

Prepare a disposable filesystem root containing the pinned 260128
`/usr/bin/dbus-send`, then run the Phase 1B `scourge-pkg plan` with
`--allow-unsigned` for the locally generated manifest:

```text
Battery 1.0.0 (battery)
  write /app/share/scourge/packages/battery/bin/battery_daemon [absent] ...
  ...
  write /rw_data/battery/bin/CANService [absent] -> a7f3eb2b5cde
  warning [hard]: Multi-step plan
  warning [hard]: Installs package UI code
  warning [hard,h1]: Unsigned bundle
  warning [hard]: Copies a vendor/OEM file
  warning [soft]: No car evidence recorded
  warning [soft]: Service may remain inactive
  warning [soft]: Not car-validated
plan_id: plan-1ee10c7cfdc00b66
consent_fp: f389c766d1135a5041d9dc3289752f03802a40b9e6741327219fcb2da25e15af
```

The plan succeeds. It is a local preview only: the unsigned-bundle warning is
expected, no install was applied, and no car/adoption validation is claimed.
Adoption is still refused by Phase 1B; the fresh profile deliberately omits it
and keeps `adopt_inventory.json` for Phase 4.
