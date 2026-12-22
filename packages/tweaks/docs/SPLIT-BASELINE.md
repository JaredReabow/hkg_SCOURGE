# Monolith freeze and split baseline (TS1; historical)

**Status: historical TS1 checkpoint, frozen at the TS0-landed base.** The
split packages have since landed as WIP schema-2 sources under their own
directories (`tweaks-core`, `tweaks-host` id `tweaks`, modules, `reboot`);
see `docs/38` and `docs/25` for current status. This baseline records why the
legacy monolith must not receive new features during the split.

The existing `packages/tweaks/` monolith is frozen for behavior. It remains the
source of truth for the daemon primitives until `tweaks-core`, the host,
modules, Reboot and migration land in their own checkpoints.

## Frozen surface

- legacy USB installer/restore/diagnostic scripts;
- `tweaks_daemon` API on 8091 and `/rw_data/tweaks`;
- `wrandr` wrapper and `tweaks_persist`;
- Tweaks/Reboot QML and AppStandbyClock disclaimer patches;
- tzdata and OTA/disclaimer runtime files.

## Split target (later checkpoints)

| Package | Role |
|---|---|
| `tweaks` | settings host; one tile; standard contribution delegates |
| `tweaks-core` | shared backend; port 8091; sole `/rw_data/tweaks` writer |
| `tweaks.night-mode` | cluster/infotainment controls |
| `tweaks.deep-red` | deep-red toggle |
| `tweaks.disclaimer` | auto-accept slider + StandbyClock patch |
| `tweaks.auto-dst` | timezone select + tzdata |
| `tweaks.ota-block` | OTA toggle |
| `reboot` | independent tile/page/daemon on 8092 |

## Rules

- Do not add features to the monolith during the split.
- Keep the pre-split monolith snapshot separate from stock/prior-layer backups.
- The current legacy restore removes `config.conf`; migration must preserve and
  restore configuration from the split snapshot.
- The split marker is advisory, not a security boundary.
- Reboot must remain independent in both directions.
- No package-manager path is car-validated; label evidence honestly.

## Known gaps (historical TS1)

- `tweaks-core` is currently a copied daemon scaffold; Reboot and monolithic
  configuration are still inside it.
- No managed manifest/signed bundle/installer for the split packages yet.
- No host contributions, module packages, Reboot package or migration tooling
  in this checkpoint.

Current WIP status is in `docs/38` and the split package READMEs; none of it
is car-validated, and `tweaks-debloat-systemd-tune` is BREAKS UI LOAD — DO
NOT USE.
