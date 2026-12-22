> **Status / lane:** build and run manager-first packages with
> `docs/38-installation-and-migration.md`. Battery/WiFi/Tweaks legacy
> installers remain the historical build-5 USB lane (maintenance/recovery only);
> legacy standalone/flat/combo new installs are deprecated. Schema-2 manager
> packages and migrations are WIP except where a specific artifact records its
> own validation. TOCTOU V0.7, Unsigned V0.3 and current-tree **build 6** are
> not car-validated; only historical **build 5** is the car-validated firmware
> reference. No arbitrary "fresh image" is claimed validated.

# 07 — The packages (Battery, WiFi, Tweaks, Java, Rust)

TARGET: Ioniq 5 Gen5W_L (Linux), firmware 260128 (EU), theme
`qml_eco3.0`. Legacy packages deploy through the failsafe (docs/06);
manager-first schema-2 packages deploy through the package manager
(`docs/38`, `docs/25`). Neither lane flashes firmware or touches the
updater/bootloader/partitions. **Status is marked per feature — these are
research-quality packages under active development, not finished products.**
The supported car-validated firmware/install baseline remains historical
stage-1 build 5 (`docs/03`–`docs/05`); a current-tree build is build 6 WIP.

## Status matrix (2026-12, refreshed)

| Package | Feature | Status |
|---|---|---|
| Tweaks | **Safety-disclaimer auto-accept** (1–10 s delay, touch cancels, confirms last driver) | **Working reliably** |
| Tweaks | Cluster + infotainment amber/night-mode fixes (follow the vehicle's blue-light setting, Hyundai's own gamma table) | WIP — almost working |
| Tweaks | Automatic DST (IANA zone → `APP_SETTING_CLOCK_DAYLIGHTSAVETIME`) | WIP — almost working |
| Tweaks | Hyundai OTA block (vendor `setOFFlineMode`, keeps USB updates) | WIP — off by default |
| Reboot | **Managed Reboot package** — own `RebootTile`/`RebootPage` and an independent daemon on `127.0.0.1:8092`; clean `systemctl reboot` with a micom `SetETCCPUWDTReset` fallback after 20 s; update interlock; own `/rw_data/reboot`; driving allowed with a warning; no settings-package dependency | WIP — offline plan/apply and host daemon tests only; VM/car pending. The legacy build-5 Tweaks installer still bundles the old Reboot endpoint at 8091; that bundle is historical, not the package-platform shape |
| Battery | Tile + full-screen Sol-High overlay: 384/960/504 wide and 720/500 narrow, battery/SoC/outside cards, Canvas DC charge curve with red X (now) and red ring (21 °C), preheat ETA + Start/Stop, charge door, warnings; no main-page console | WIP — rewritten page passes host Qt Quick tests and vendor Qt 5.4 qmllint; on-car layout pending |
| Battery | Local stats/models: sparse 1 °C x 5 % SoC DC charge histograms (two-session support, nearest-cell fallback, durable sequence dedupe, torn-tail recovery), 1 °C preheat buckets up to 21 °C split by ambient band, battery-care watt proxy trusted only while preheating at <=21 °C, compact journal + aggregate, periodic on-device model, `/model`/`/stats`, background USB stats export | WIP — host model tests pass; `0x30E` can1 decode and on-device model not yet car-validated |
| Battery | Preconditioning start/stop — full WiCAN sequence mimicry: conditioning-mode enable/settle, `0x4ED` nav override at 5 Hz, `0x0C7` burst at 40 ms pacing + optional `0x4E8`/`0x4CC` cluster countdown; blocked at ≥ 21 °C min-cell temp; a no-status start is reported `requested_unconfirmed` after the 70 s timeout (never assumed active; `precond_confirmed` in `/status`); exhausted retries end with a cleanup stop burst | WIP — preheat car-validated 2026-12-08 in READY/gear 5 (0x2AD 0x10, 18 → 21 °C); Park and opt-in cluster countdown not car-validated |
| Battery | Cluster preheat countdown (WiCAN `0x4E8`+`0x4CC` layout) + “Show preheat countdown” toggle; off by default to avoid destination flicker | WIP — opt-in host-validated; car countdown test pending |
| Battery | Charge door open/close with the factory `0x4A2` arm frames (all-FF then `DF` open, `EF` close; `0x4C5` is not a door command; per-child status tracking; gear/Park gate disabled while `0x036` is unreliable; observed-cable veto, unknown cable advisory) | WIP — frames dbus-1.8-validated in the VM |
| Battery | Micom sender whitelist workaround: the vendor service only accepts CAN sends from `AppHomeScreen`/`TmsRemoteApp`/`micommanager_userspace`/`CANService`; the installer copies the vendor `dbus-send` to `CANService` and a wrapper keeps it alive for the `/proc/<pid>/exe` check. Documented in `packages/battery/docs/MICOM_WHITELIST.md` | WIP — decompiled check and VM message validated; on-car `--micom-check`/`--micom-test` pending |
| Battery | `0x2FC` min-cell temp: byte2 (Gen3High) default, byte4 (Gen2) via `--temp-byte 4`, transient-zero hold; `0x152` fallback removed; `batt_b2`/`batt_b4`/`batt_age_ms` in `/status` and footer | WIP — host-tested; on-car byte selection pending |
| Power Telemetry | **Single passive reader**: `power-telemetryd` reads I-CAN/M-CAN cached frames and navigation compass, publishes a fixed 1 Hz Unix feed + loopback HTTP 8098 snapshot/status, no file logs. Provides `scourge.power-telemetry@1`; requires no UI. See `docs/35-power-telemetry.md` | WIP — host decode + vcan feed tests pass; manager plan passes; on-car split pending |
| Battery | **2.0.0 feed consumer**: `battery_daemon` consumes `power-telemetry` feed for SoC/temp/charge/gear/READY/precondition; retains preheat/door micom TX, stats/curve logs, QML 8088; declares requires `scourge.power-telemetry@1` | WIP — vcan feed integration + installer/restore tests pass; the only car-validated battery behaviour is the 2026-12-08 preheat run in READY/gear 5; 1.0.2 is offline/VM-only and not car-validated; 2.0.0 has only 2026-12-16 WIP status/feed smoke checks; formal validation pending |
| ABRP | **Telemetry forwarder**: Rust static-musl `abrp-forwarder` 0.1.1, rooted config at `/rw_data/abrp/config.json` (0600), ABRP `/1/tlm/bulk` (≤10 points/POST), 3 s driving cadence, memory→spool append-only outage buffer on `/log_data/scourge/abrp` (25 MiB cap), coverage metrics on loopback 8099, no file logger. See `docs/36-abrp-forwarder.md` | WIP — mock + vcan tests pass; 0.1.0 live-verified on car 2026-12-16; 0.1.1 deployed and storage/version verified; boot-ordering fix re-verified active/enabled 2026-12-18; car-validated signoff pending |
| Battery | `0x25D` battery-conditioning status (`EV_BatteryConditioning`) and raw `0x036` gear frame with both factory byte decodes, shown in the footer | WIP — settles the gear byte offset on-car |
| Battery | Steering-wheel Home/Star closes the overlay (session-bus monitor → `home_seq`); micom send health + daemon version in the footer | dbus 1.8.20-validated in the VM; pending on-car |
| Battery | Privileged daemon/helpers run in the installer's own SMACK context (`_` in the normal USB flow): `SMACK64EXEC` hard readback gate, `CANService`/`micom-send`/`dbus-monitor` helpers, live `/proc/<pid>/attr/current` check, `smack_*` fields in `/status` | WIP — mirrors the WiFi `_`-daemon pattern; `SmackProcessLabel` is unusable on this kernel |
| Battery | Logging and details: modal Details sheet with Daemon/Install live log, debug footer, countdown toggle, **Export drive statistics** (separate from **Save diagnostic logs**), `GET /logs` + `POST /logs/dump` + `POST /stats/export`, timestamped USB bundles/dirs; error dumps on micom/preheat/door failures, persisted 10-minute throttle, newest 5 kept | WIP — bundle/console/stats-export host- and VM-validated; on-car USB dump pending |
| WiFi | WLAN client + AP modes on the onboard Broadcom radio; USB detection scans real mount points (no fstype whitelist — the car's exFAT reports as `texfat`, docs/02); ConnMan agent-flow client connect; command forms verified against the shipped binaries | WIP — VM-validated on the vendor kernel/Qt; on-car retest pending |
| WiFi | SSH server (static dropbear, `car`/`electric`, port 2222) + `wifi.txt`/`authorized_keys` import; daemon/dropbear carry the SMACK floor label | WIP — VM-validated; on-car retest pending |
| WiFi | Wireless CarPlay AP (ConnMan tether with `--appinfo 1` + CarPlay IE + iAP2/mdns); Home/Star closes the overlay via the session-bus `home_seq` watcher | VM-validated up to the radio; needs on-car iPhone validation |
| Wifi1b | Standalone or side-by-side CarPlay AP/client app: static `wpa_supplicant`, own DHCP server/client, key-only dropbear on 2224, separate `/rw_data/wifi1b`, service and HTTP :8093; additive `Wifi1bPage`/`Wifi1bTile` on the canonical Battery/Tweaks/Reboot base | WIP — installed and key-only SSH path exercised on the car 2026-12-08; install/restore flow and CarPlay/iPhone still unvalidated |
| Wifi1b | Wireless CarPlay research (C1–C3): bounded wire codec, bootstrap state machine, SPP RX hook and native/OEM auth probes | WIP — unit-tested source only; not activated by the installer, live ABI pending |
| Scourge-shot | **Live car UI screenshots (devloop)**: schema-2 manager package; on-car `weston-screenshooter` CLI + `scourge-shot-put` desktop puller | Car-validated 2026-12-15 on 260128 for the 0.2.0→0.2.1 upgrade install/capture/pull and log_data storage/100 MiB rotation is limited to the **upgrade-bundle** manifest sha256 `381cc679e31d0f62e2d9a5d463ad81678f229246cec873436adb41f251f25d23` (v0.2.1; exact prior hash; single package; discloses owner unsigned-H1 devloop consent, root-mode H1 and CLI use of the issue-#10 `SCOURGE_ASSUME_PARKED=1` dev override). The committed fresh-install manifest sha256 `0b28af28…` (`prior: absent`) still declares `validation: offline-only`, was not car-tested, and its plans must keep that disclaimer; it is not car-validated. Not fresh-install, signed-release or general manager validation — see `packages/scourge-shot/docs/STATUS.md` and `docs/38` §5 |
| Network tools | **SCP/SFTP/Wget**: legacy live installer (schema-2 is blocked because manager `files` may only write package-owned paths, not `/usr/bin` or `/usr/libexec`); `scp`/`dbclient` are the wifi core's dropbearmulti applets, with static OpenSSH `sftp`/`sftp-server`/`ssh` and GNU wget; no daemon, listener, account or service; rides the existing key-only SSH listener | Car-validated 2026-12-15 on 260128 for install, SFTP, modern/legacy SCP, HTTP/HTTPS with CA rejection; ro-remount retry fix offline only (re-run pending); 11/11 host tests incl. fake-root install/rerun, symlink/destination refusal, tamper, uninstall; sftp client↔server, scp sink — `packages/net-tools/` |
| All | Install/restore/diag through the failsafe, base detection, coexistence | Historical build-5 legacy pattern (combo v4 flow: install order battery → wifi → tweaks, reverse restore; Wifi1b standalone is battery → tweaks → wifi1b). Deprecated for new installs; see `docs/38` for manager-first lifecycle and migration matrix. |
| Java | **Headless Temurin 25 runtime** for JAR apps/daemons; `/rw_data/java`, app JARs in `/rw_data/java-apps`, no GUI, no `javac` default | WIP — VM-validated (vendor + compat kernel); car-pending — `packages/java/` |
| AirPlay | **Experimental AirPlay mirroring receiver**: UxPlay 1.73.7 under static-musl `airplay-supervisor` (or historical Rust receiver in owner-override), vendor `mfxdecode`/`mfxsink`, AAC-ELD `media_mixer` audio, `libdns_sd` mDNS and ivi foreground helper; default Off, park gating removed, no PIN, rightmost Networking tab | WIP — offline/host validated; 2026-12-16 parked-car bench observed portrait video/start/stop/firewall but foreground, return-Home, rotation and silent-audio issues were found; follow-up fixes offline-only pending car re-test; audio still car-observed silent (FAIL). See `docs/27-airplay.md` and `packages/airplay/docs/STATUS.md` |

Per-package detail: `packages/<pkg>/README.md` + `SPEC.md` + `docs/`.

For the verified provider→consumer capability graph, install/remove order and
package caveats, use `docs/38` §2.5. In particular, `tweaks-dlt` and the
debloat plugins are WIP/potentially unstable, and
`tweaks-debloat-systemd-tune` is **BREAKS UI LOAD — DO NOT USE**
(`docs/25` §2.6.1).

## What each package installs

| | Battery | WiFi | Tweaks |
|---|---|---|---|
| QML | `BatteryTile` + Sol-High `BatteryPage` overlay (z 2000, y 90/h 630) with charge curve, preheat ETA and Details sheet | `WifiTile` + `WifiPage` (4 tabs) | `TweaksTile` + `TweaksPage`; AppStandbyClock disclaimer patches. The legacy bundle also carries `RebootTile` + `RebootPage`; the managed split ships those in the independent `reboot` package |
| Daemon | `battery_daemon` (static 2.0 feed consumer of `power-telemetryd`; compact stats + on-device models, micom D-Bus commands incl. the WiCAN preheat sequence; HTTP :8088 + `status.json` mirror; `home_seq` watcher for steering-wheel Home/Star; version + send-health in `/status`) | `wifi_daemon` (static; WLAN/AP state machine; HTTP :8090) | `tweaks_daemon` (static; legacy gamma/projection/DST/OTA/reboot; HTTP :8091; `home_seq` watcher) + `tweaks_persist` (vendor-dynamic) + `wrandr` wrapper; managed split: `tweaks-core` on 8091 and the independent `reboot` daemon on 8092 |
| Service | `battery-daemon.service` | `wifi-daemon.service` | `tweaks-daemon.service` |
| Extras | icons (generated) | static `dropbearmulti`, `car` user (UID 0), firewall rule, `wifi.txt`/`authorized_keys` import | IANA tzdata (fetched at build), `zoneinfo` tree |

Tiles are placed by the shared first-empty-slot allocator with a fixed
install ordinal (Battery=1, WiFi=2, Tweaks=3, Reboot=4) so they never fight
over a page; installers detect the current base (stock / each other's previous
installs) and pick the matching QML variant. That ordinal and the shared QML
shape are the legacy installer path. The managed package split ships Reboot as
the independent `reboot` package with its own tile/page and an 8092 daemon;
the legacy build-5 Tweaks installer still bundles the old Reboot endpoint at
8091 and is historical.

The optional **Java** package is a legacy base runtime, not a UI app and not
yet a schema-2 manager package. It installs
`/rw_data/java/{runtime-25.0.5.1+2,current,env.sh}`, creates
`/rw_data/java-apps/` for user JARs, and installs an example systemd unit
under the runtime's `examples/`; it does not add a tile, a service or a
rootfs file. Restore removes the runtime but preserves the app directory.
The runtime is headless (the vendor rootfs has no X11 libraries) and the
default build has no `javac`. Full runbook: `docs/21-java-runtime.md`;
package detail: `packages/java/README.md`.

## Build + install (manager-first)

The canonical manager-first build, install, verify, rollback and recovery
runbook is `docs/38` §2; per-package READMEs/`SPEC.md` own the exact bundle
target and contents. Car runs require signed bundles and the provisioned trust
key (`docs/33`); validation boundaries are in `docs/38` §5. Recovery is
`scourge-pkg recover` or the documented factory/reflash path (`docs/30`,
`docs/31`), never a bypass. Migrations are separate hash-gated paths in
`docs/38` §3.

The Java runtime is still a legacy USB payload (not schema-2 yet): the build
fetches the pinned Temurin tarball into gitignored `third_party/temurin/` and
verifies its sha256. For an offline build, pass
`TEMURIN_TARBALL=/path/to/OpenJDK25U-jdk_x64_linux_hotspot_*.tar.gz` to
`sh packages/java/scripts/build_payload.sh`. It is WIP, VM-validated and
car-pending; use it only in the legacy build-5 maintenance/bench lane.

## Legacy build-5 USB lane (deprecated for new installs)

> **Deprecated for new installs.** The standalone installer builders and
> `packages/compose.sh` (including the `build_flat.sh` standalone Battery +
> Tweaks/Reboot + Wifi1b bundle) are retained for existing historical
> build-5 maintenance/recovery, migration prerequisites and host tests. They
> are not the manager-first path; see `docs/38`. Legacy builders have their
> own owner prerequisites (for example `SCOURGE_ROOTFS` for Tweaks/legacy
> WiFi and `SCOURGE_DROPBEAR` for legacy WiFi/Wifi1b); see package READMEs.

```sh
# legacy build-5 example: one package tree (not for a new manager install)
sh packages/battery/scripts/build_payload.sh packages/battery/out/usb  # output dir required (fresh)
sh packages/java/scripts/build_payload.sh      # -> packages/java/out/usb

# legacy combo stick (deprecated for new installs; build selection without brackets)
sh packages/compose.sh /path/to/stick battery,wifi,tweaks,java
```

Copy the contents to the root of a FAT/exFAT stick, plug it in, read
`run_stuff_result.txt`. Restore: `MODE=restore` (combo) or rename
`run_stuff_restore.sh` over `run_stuff.sh` (single package). The combo order
and standalone layout are described in `docs/06`.

Installers keep a bounded backup history: `backup/latest` is the restore
point, and the two newest timestamped snapshots are kept next to it — older
ones are pruned at the start of the next install (`prune:` line in the
install log). A stick left in the car re-runs on every power-on (the
loader's md5 gate lives in `/run`), so this bound is what keeps `/rw_data`
from filling up. The Wi-Fi daemons likewise cap `daemon.log` and
`wpa_supplicant.log` at 1 MiB each. Retention and the log caps are
offline-validated (installer sandbox for retention; daemon smoke tests);
car validation is pending.

## Validating without the car

These gates catch most package regressions before anything reaches the
vehicle; none replaces owner manual parked-car acceptance:

1. **Manager lane (schema-2).** Run the package's own tests plus
   `python3 packages/common/test_manifest_conformance.py` and the relevant
   `packages/common/test_*` plan/apply/remove fixtures in the VM or on the
   host; use `scourge-pkg plan` on a signed bundle when the manager binary is
   available. This validates manifests, hashes and transactions offline only;
   it is not a car claim (`docs/25`, `docs/38`).
2. **Vendor QML parser.** The head unit ships its own Qt `/usr/bin/qt5/qmllint`;
   run it over every generated QML file (the page, tiles, and each patched
   host variant). A modern host Qt `qmlscene` accepts constructs the car's
   Qt 5.4 does not.
3. **Vendor kernel/binary checks.** The daemons are static and run on the
   vendor kernel in any firmware VM/rootfs for one-shot and HTTP smoke tests
   and failure-path soaks. For CLI forms (`connmanctl`, `wpa_cli`,
   `wpa_supplicant`), run the car's own binaries with their loader
   (`ld-2.25.so` + firmware libraries) or in the VM and check the parser
   output, not just `--help`. This is how the tether option form, the
   no-`config --wifi` agent flow, and the `int32` Home/Star parsing were
   verified without a car.
4. **Legacy install/restore round-trip in the VM.** Run `run_stuff.sh` against the
   real `/app/share/AppHomeScreen` tree: base detection, SMACK label
   preservation, the passwd/shadow templates, unit masking, and the
   no-systemd manual-start fallback all get exercised. Then
   `run_stuff_restore.sh` must return the stock hashes exactly.
5. **Java runtime scenario.** `packages/java/tests/run_vm_test.sh` (or
   `make -C packages/java vm-test`) runs `java-runtime` in Mode V and Mode C:
   real installer, manifest/SHA-256 copy checks, `java -version`, a
   headless self-test, an HTTP daemon with a second JVM client, `jcmd`
   attach, reinstall/prune and restore. Mode V is the car-compatibility
   evidence; Mode C is supporting evidence only.

## Binary toolchain policy

The head unit runs kernel 4.1.27 with **glibc 2.25** — a dynamically linked
binary built on a modern host dies on-car. Policy:

| Binary | Build | Gate |
|---|---|---|
| `dropbearmulti` | **static musl** (pinned Alpine container or musl-gcc; `packages/wifi/scripts/build_dropbear.sh`) | `file` must report statically linked; sha256 recorded; `--help` smoke test |
| battery/wifi/tweaks daemons | static via host gcc (validated on the vendor kernel in the VM; no NSS-dependent calls by design) | same static gate |
| `tweaks_persist` | **deliberately dynamic** against vendor glibc 2.25 + `libpersistence_client_library.so.7` (it must call the vendor PCL); links against the extracted vendor rootfs (`SCOURGE_ROOTFS`) | vendor-interpreter check; pinned to 260128 |
| Rust apps/daemons | **static musl** via the pinned host toolchain and `tools/rust/scripts/package_app.sh`; the unit gets only the binary + unit, never rustc/cargo | `readelf`: no `PT_INTERP`/`DT_NEEDED`; VM `rust-app` scenario |
| Java runtime | **pinned third-party** Temurin `25.0.5.1+2`, `jlink` headless SE image (upstream glibc 2.17 baseline), fetched at build and never committed | `readelf` max `GLIBC <= 2.25`, non-GUI `NEEDED` resolution against `work/rootfs`, no symlinks, Mode V `java-runtime` scenario |

## Rust apps/daemons (WIP)

Rust is a host-build language, not a head-unit runtime. The unit receives a
self-contained static-musl binary and a systemd unit through the legacy USB
installer (not yet a schema-2 manager package); there is no Cargo or `libstd`
package on the car. The sample `scourge-statusd` and the `rust-app` VM
scenario are WIP/VM-validated on the vendor kernel; car validation is
pending. Build/package quickstart and the static-vs-shared rationale:
`docs/19-rust-apps.md`. Legacy standalone USB installs are deprecated for new
installs (`docs/38`).

## Networking notes (WiFi package)

- Default SSH: user `car` (UID 0), password `electric`, port 2222 (falls
  back 2223+ if busy). **Change the password after first login**; import
  `authorized_keys` and prefer key-only.
- `wifi.txt` at the stick root: `ssid=`, `psk=`, `carplay_ssid=`,
  `carplay_psk=`, `carplay_band/channel`, `ssh=`, `ssh_port=`. Sample:
  `packages/wifi/wifi.txt.sample`. The PSK is never logged; config is 0600.
- The installer stops and **masks** the OEM `supplicantmanager.path`/`.service`
  (it is `Restart=always` and otherwise reclaims the wpa_supplicant control
  socket), removes `/tmp/no_unece`, and the watchdog holds `wlan0`. Restore
  unmasks and restarts the path unit.
- `wifi_daemon` and `dropbearmulti` carry the SMACK floor label `_`
  (`chsmack -e _`) — the label the Battery daemon proved for D-Bus/socket
  access. `Privileged` has no ConnMan/wpa_supplicant rule and produces
  "Permission denied" on tethering and a dead control socket.
- Tethering uses the option form
  `connmanctl tether wifi on <ssid> <psk> --hidden no --frequency <MHz>
  --maxsta <n> --appinfo 1`. The positional form is rejected with
  `unknown option` on this vendor build.
- Client connect uses the ConnMan **agent** flow (`agent on` → `connect
  <service>` → passphrase on stdin) — this `connmanctl` has no
  `config --wifi`. Every `wpa_cli` call passes `-p /var/run/wpa_supplicant`
  explicitly.

## Deployment models (where a package's UI can live)

Read `docs/ui/deployment-modes.md` — the full A–L catalog with recipes.
The "proven on-car" notes below are legacy-lane evidence; managed schema-2
packages use the platform-owned HomeScreen adapter and never rewrite the
shared host QML (`docs/25` §3, `docs/26`, `docs/38`). Summary for package
authors:

- **Mode A — tile + overlay** (all three legacy packages): proven on-car.
- **Mode B — card/swipe page**: proven on-car (earlier Battery design).
- **Mode H — basic-home tile**: proven (Hello payload).
- **Mode C — official separate-process app: blocked by default.** AppLauncher
  RSA-verifies every spawned app's `.sign` ELF section (SHA256 with the
  section zeroed, then RSA vs `/tmp/app_normal.key`); the private key is
  not in the firmware. On-demand `request.launch` spawns skip the check on
  the stock binary; only startup-group/preload spawns verify. A sigstub
  patch now ships as part of the signatureless-update chain
  (`tools/update-debug/applauncher_sigstub.sh` for already-rooted cars,
  baked into the build-5 stage-1 rootfs — VM-validated and car-validated,
  docs/08 and docs/17); the normal-USB chain is confirmed, so custom apps
  can rely on the patched launcher. The alternative route to a separate-process app is
  **Mode G** (own Wayland process outside AppLauncher, where no `.sign`
  check applies — high confidence per the research, with a hard safety
  rule: never crash weston, its death triggers a MICOM watchdog reset of
  the whole unit).

## Vehicle/version/region specificity

Everything above is pinned to 260128 EU (`config/firmware_locks.env`):
QML base hashes, `.qm` keys, micom command IDs, CAN IDs (`0x2FC`, `0x326`,
`0x036`), wrandr behavior, PCL version. On another firmware or vehicle,
re-derive per docs/09 before installing anything.
