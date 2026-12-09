# Manager parser/planner check

The Phase 1B model/planner is branch `e05e38e`. To check the generated
fresh-install manifest:

1. Use a manager tree containing `e05e38e` with the pinned toolchain
   (`RUST_TOOLCHAIN_DIR`, `CARGO_HOME`, `CARGO_TARGET_DIR` as for
   `packages/manager/scripts/test.sh`).
2. Add a temporary test under `crates/scourge-core/tests/`:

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

3. Run `cargo test --offline --locked -p scourge-core --test battery_manifest`.

Observed with the fresh-install manifest (no `adopt`, `manager_min: 0.7.0`):
`Manifest::from_json` **passes**. The read-only vendor source
`/usr/bin/dbus-send -> /rw_data/battery/bin/CANService` is accepted.

The next Phase 1B gate is the planner:

```text
ERROR: package battery has scope package but declares system_changes; system changes require scope: system
```

That is a scope-policy blocker, not a Battery hash/shape error. A temporary
copy with only `scope: system` and the single vendor-copy entry plans
successfully on `e05e38e` (`plan_id: plan-b14945fb4db7091d`), isolating the
remaining issue to the scope policy. The committed manifest keeps the docs/25
Battery shape (`class: app`, `scope: package`); either the planner must allow
package-owned system changes or the owner must explicitly choose
`scope: system`. Adoption is still explicitly refused by Phase 1B, so the
fresh profile omits `adopt` and keeps `adopt_inventory.json` for Phase 4.

The Phase 1B workspace suite at `e05e38e` passes 56 tests (`48` core + `1` +
`2` + `3` + `2`).
