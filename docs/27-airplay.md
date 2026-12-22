# 27 — AirPlay mirroring receiver (WIP)

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware 260128 (EU).

**Status: WIP. Offline/host validated; a 2026-12-16 parked-car bench session
exercised the normal package (owner observation, package removed afterward)
and observed portrait video but found foreground, return-Home, landscape-rotation
and silent-audio failures. Audio remains honestly unasserted (no audible car
audio was heard); the follow-up fixes are offline-validated only and need a car
re-test; the structured car round is still pending.** The work is a WIP
checkpoint merged into `main`/`origin/main` (from `airplay/wip-m1-m3`), not
car-validated. The primary install/migration path is the manager lane described
in `docs/38-installation-and-migration.md` and the schema-2 `.scpkg` draft in
`packages/airplay/docs/PACKAGE.md`: the normal `airplay` package is default
Off, ungated (Park gating removed by owner order 2026-12-16), registers no
standalone tile, and provides the rightmost **AirPlay tab** in the split
Networking host; the separate `airplay-owner-override` package keeps the
historical Rust receiver and standalone tile. The package plans with manager
0.9.0. Runtime Start/Stop uses the manager's receipt-authoritative `/service`
with `approve:true`; actual behavior after owner order 2026-12-16 is that
Start no longer requires a fresh Park state for `airplay` and
`airplay-owner-override` (other package Starts remain Park-gated; Stop is not
Park-gated but still requires receipt/guard/systemd), actions are bounded, and
unknown state is never rendered as On. That exemption is not permission for
in-motion use: installs/tests are parked and off-road and AirPlay must not be
used while driving. Stop requires positive Off/stopped status evidence
(XHR status 0/network errors and `ok:false` documents are not confirmation) or
reports a 20 s timeout; Streaming requires media progress. The supervisor
reports video evidence only from fresh RTP media on the current connection,
drops non-RTP datagrams, and closes on stall/disconnect. A temp-FS lifecycle
test covers apply/remove, default Off, owner H1 and rollback; car
install/removal was exercised on 2026-12-16, while owner apply/rollback and
reboot behavior remain pending. The legacy USB lane is deprecated for new
installs and retained for old builds/recovery. See
`packages/airplay/docs/STATUS.md`, `CAR-VALIDATION.md`,
`CAR-SESSION-20261216.md` and `TODO.md`.

Offline evidence at this checkpoint: manager 0.9.0 with 345 core, 33 scourged
and 24 harness checks; 14 plan-evidence checks; 23 package checks; 19 packaged
QML checks; 17 production-adapter Qt checks (and the separate 15-check adapter
spike); Networking 15 QML cases; 3 temp-FS lifecycle tests; 23 Python + 28 Rust
netpolicy tests; 15 audio-parser tests; AirPlay Rust unit tests 14 lib + 14
receiver + 11 supervisor (including RTP SPS/marker parsing, replay/rotation
state and fresh-media/stall evidence). None of the follow-up fixes is claimed
as a fresh car result.

## Why this shape

The head unit already has the pieces a receiver needs:

- Intel Atom with the vendor `mfxdecode`/`mfxsink` GStreamer path used by
  CarPlay, GStreamer 1.8.3 with `avdec_aac`, `alsasink` and the
  `media_mixer`/`default` ALSA PCMs from `/etc/asound.conf`.
- The vendor mDNSResponder (`mdnsd`) already owning UDP 5353 for CarPlay. Both
  the UxPlay receiver (via `dlopen("libdns_sd.so")`) and the historical helper
  register through the vendor client instead of starting a second responder.
- The ivi window manager's `iwm_request_fg` exported by
  `libivi-window-manager-api.so.1`. On the car, the mfxsink surface 4020 is
  found with display index `-1` (all windows), not `1`.

The normal package wraps UxPlay 1.73.7 under a small static-musl first-party
supervisor and a loopback display child. The historical Rust protocol receiver
remains in the owner-override and legacy lanes.

## Architecture

```
normal airplay package (UxPlay 1.73.7, Networking tab provider)
airplay-supervisor (static musl; unit default disabled/inactive)
  ├─ loopback /status 127.0.0.1:8096; Park gate removed
  ├─ status.json mirror + manager /service start/stop life cycle
  ├─ airplay-receiver = UxPlay 1.73.7 (dynamic vendor glibc/GStreamer;
  │    vendor libdns_sd.so via dlopen; RTSP 7100-7102; optional -pin;
  │    -vsync no -> alsasink sync=false)
  ├─ loopback RTP proxy 127.0.0.1:5000 -> 127.0.0.1:5001
  │    tracks RTP marker frames + H264 SPS; buffers from latest SPS;
  │    replays buffer after display (re)start
  ├─ airplay-helper fg 4020 (iwm_request_fg(-1, 4020), retried)
  ├─ airplay-helper home AppHomeScreen on disconnect/stop/unexpected exit
  └─ separate vendor gst-launch-1.0 display child (only while connected):
       udpsrc 127.0.0.1:5001 caps=application/x-rtp,...H264 payload=96
       ! rtph264depay ! h264parse ! video/x-h264,stream-format=byte-stream
       ! mfxdecode live-mode=true ! videoconvert ! videoscale add-borders=true
       ! video/x-raw,width=1920,height=720 ! mfxsink display=2
         ivi-surface-id=4020 ... fullscreen=true
       (restarted on SPS change/rotation or 2.5 s RTP stall, then replayed)
airplay-firewall.sh: iptables WL_DYNAMIC_IN TCP/UDP 7100-7102 on wlan0 only
  while the unit is started; ExecStopPost removes them; vendor mdnsd untouched
```

```
owner-override / legacy Rust lane (rust-airplay)
airplay-receiver (static musl)
  ├─ rust-airplay: discovery/pairing/FairPlay/RTSP/mirror/HLS
  ├─ HTTP status/policy 127.0.0.1:8096
  ├─ airplay-helper mdns ... (libdns_sd registration)
  ├─ airplay-helper fg 4020 / home (libivi)
  ├─ gst-launch video:
       fdsrc ! h264parse config-drain=1 ! mfxdecode live-mode=true
       ! videoconvert ! videoscale add-borders=true
       ! video/x-raw,width=1920,height=720 ! mfxsink display=2
         ivi-surface-id=4020 ... 1920x720
  └─ airplay-audio (vendor GStreamer appsrc):
       raw AAC-ELD AUs ! queue ! avdec_aac ! audioconvert
       ! audioresample quality=10 ! volume ! alsasink sync=false
         device=media_mixer
```

The Rust daemon and supervisor are static musl. The helper is the only dynamic
first-party binary, linked against the owner's firmware at build time; UxPlay
is dynamically linked against the vendor GStreamer/GLib only (static OpenSSL
1.1.1w and libplist 2.3.0, GLIBC <= 2.25). Nothing is flashed and no `/app`
file is patched by the package.

## Build

```sh
bash scripts/00_fetch_rust.sh
bash packages/airplay/scripts/build_uxplay.sh              # pinned UxPlay, container
bash packages/airplay/scripts/build_rust.sh --fetch         # supervisor + owner receiver
SCOURGE_ROOTFS=/path/to/work/rootfs bash packages/airplay/scripts/build_helper.sh
SCOURGE_ROOTFS=/path/to/work/rootfs bash packages/airplay/scripts/build_payload.sh

# draft schema-2 package (normal + owner override), host smoke only
python3 packages/airplay/scripts/build_scpkg.py --allow-unsigned
```

`build_uxplay.sh` fetches the pinned UxPlay 1.73.7, OpenSSL 1.1.1w,
libplist 2.3.0 and CMake 3.16.8 archives by sha256 into gitignored
`third_party/uxplay/`, builds in the pinned Ubuntu 16.04 (glibc 2.23) builder
image, applies `packages/airplay/patches/0002-uxplay-1.73.7-vendor-build.patch`
and gates GLIBC <= 2.25, forbidden DT_NEEDED entries and vendor-rootfs
DT_NEEDED presence. Licences and source availability are in
`packages/airplay/docs/THIRD_PARTY_NOTICES.md`.

The package lane is documented in `packages/airplay/docs/PACKAGE.md`. Manager
0.9.0 produces a successful `plan` for both variants (normal: unsigned-smoke
hard/H1 and soft warnings; owner also package-UI hard and the
`airplay-owner-override` hard/H1). `/service` Start/Stop, removal safety,
wants sweep and service state have offline manager tests; apply/remove/rollback
is exercised in temp FS, and the adapter host plus Networking page host are
offline Qt 6 only. Vendor Qt 5.4 evidence and the structured car round remain
pending.

The Cargo source is pinned in `config/third_party.lock` (`rust-airplay`
commit `e14c9dd...`, `uxplay` 1.73.7 commit `df67c21...`, plus OpenSSL,
libplist and CMake pins) and vendored/fetched under gitignored `third_party/`.
The helper links the unit's `libc` 2.25, `libdns_sd` and
`libivi-window-manager-api`; the build gates symbols newer than GLIBC 2.25.

## Install

See `docs/38-installation-and-migration.md` for the manager-first
install/migration flow. The schema-2 bundles under `packages/airplay/out/scpkg/`
are applied through the manager; the normal package is default Off and exposes
the AirPlay tab in Networking.

**Legacy USB lane (deprecated for new installs; old builds/recovery only).**
Copy `packages/airplay/out/usb/` to the root of a FAT/exFAT stick and plug it
into the car (parked, owner present). The failsafe runs `run_stuff.sh`. Keep
the restore path for existing legacy installs: copy `run_stuff_restore.sh` over
the loader name. Data/config/logs under `/rw_data/airplay` are preserved unless
`AIRPLAY_PURGE=1`. The schema-2 normal package's supervisor owns the loopback
status API; the page controls Start/Stop only through manager `/service`.

## Configuration

See `packages/airplay/package/config/airplay.json` (schema-2 bundle) and the
legacy `packages/airplay/artifacts/config/airplay.json.example`. Defaults:

- name `IONIQ5 AirPlay`, port `7100`, ivi surface `4020`, no PIN; optional
  `/rw_data/airplay/pin` (exactly four digits) is passed to UxPlay as `-pin`
  for legacy-raw desktop senders such as `tvpipe`.
- video policy `always` and `allow_policy_override=true`; Park gating is
  removed in actual runtime behavior (installs/tests remain parked and
  off-road; never enable or use AirPlay while driving). `/set` remains as a
  legacy status field and does not block the display.
- the package page reads `http_bind`/`data_dir` from the installed example
  config and embeds no status port; the main path runs UxPlay with a separate
  vendor `gst-launch-1.0` display child via loopback proxy ports 5000/5001,
  always fitted to 1920×720; the historical Rust owner/legacy path keeps
  `airplay-audio`/AAC-ELD to `media_mixer` and `cn=3` (AAC-ELD only).
- vendor mDNS registration; the built-in responder is an explicit
  `mdns_fallback=true` opt-in because a second responder can disturb CarPlay's
  mdnsd. The main unit only orders after the vendor `carplay_mdnsd.service`
  and never starts or stops it.

Network policy (`docs/28`): the main package is granted TCP/UDP 7100-7102 on
`wlan0` for its UxPlay receiver, and its `airplay-supervisor` has the loopback
row `127.0.0.1:8096`; the owner-override receiver keeps `tcp/7100` on `wlan0`
plus loopback 8096. Manager `netpolicy::authorize` requires every port in a
grant to be covered, and `airplay-firewall.sh` opens exactly those TCP/UDP
7100-7102 rules on `wlan0` only while the unit is started and removes them on
stop. The status API stays on `127.0.0.1:8096`; the supervisor/daemon refuses
a non-loopback `http_bind` and a `POST` without a loopback `Host` header.
Car reachability from the AP was exercised in the 2026-12-16 bench session.

`POST /set?policy=always` (or `park_only`) remains as a stored legacy field;
Park gating is removed in actual runtime behavior (safe use remains
parked/off-road only; never while driving) and it does not gate the display.
The endpoint is bound
to a loopback address, requires a loopback `Host` header, and carries no
secrets. It has no authentication: any local process is already root-equivalent
on this unit.

## Policy and safety

Actual behavior (owner order, 2026-12-16): config defaults are
`video_policy=always` and `allow_policy_override=true`, the page has no
Park/policy controls, the supervisor does not consult Battery state, and
manager `/service` Start skips the fresh Park check for `airplay` and
`airplay-owner-override` (other package Starts remain Park-gated; Stop is not
Park-gated but still requires receipt/guard/systemd). Safe use is unchanged:
installs and tests are performed parked and off-road, and AirPlay must not be
enabled or used while driving. Removing the software gate is not permission
for in-motion use.

## Troubleshooting

| Symptom | Check |
|---|---|
| Receiver not in the iPhone list | `/var/run/mdnsd`, UxPlay/helper log, `_airplay._tcp` registration, firewall TCP/UDP 7100-7102 on `wlan0`, AP/client mode |
| Discovered but no picture | display log (`/rw_data/airplay/logs/display.log`), receiver log, `iwm_request_fg(-1, <surface>)`, surface id collision; the helper now uses display `-1` |
| Picture behind Home | `airplay-helper fg 4020` (must use `-1`); supervisor retries foreground after display spawn |
| Black screen after Stop/disconnect | `airplay-helper home AppHomeScreen` restores the window with app_id `AppHomeScreen` (not `11`); supervisor requests it on disconnect/stop |
| Landscape rotation stalls | supervisor restarts the display child on SPS change/stall and replays buffered RTP from the latest SPS; check display.log/receiver.log |
| Picture but no sound | UxPlay/audio log, `aplay -l`, `media_mixer`/`lge_sv_volume`, SSP/route switches; the 2026-12-16 car session heard no audible audio (FAIL, unasserted); `-vsync no` (`sync=false`) is offline-only pending car re-test; confirm a direct `alsasink device=media_mixer` tone is audible before blaming the decoder |
| Service will not start | manager `/service` status, `airplay-supervisor`/`receiver.log`, `/rw_data/airplay/config.json` |
| Legacy raw sender pairing fails | write a four-digit PIN to `/rw_data/airplay/pin` (for `tvpipe` set `1234`); iPhone pair-setup needs no PIN |
| Install fails on SMACK | legacy installer must run from the normal USB failsafe (`_` label); manager packages use their recorded install path |
| After firmware update | reinstall the package through the manager (`docs/38-installation-and-migration.md`); old legacy builds retain the USB tree; `/rw_data` data is preserved |

## Car validation

The structured round is in `packages/airplay/docs/CAR-VALIDATION.md`: read-only
inventory, local H.264 pipeline/FG, real iPhone mirror/audio, then reconnect,
ignition, Home/standby/camera, thermal and restore. Every step is parked and
needs explicit owner confirmation. The 2026-12-16 bench session is recorded in
`packages/airplay/docs/CAR-SESSION-20261216.md`: it exercised the normal
package on the car (manager route start/stop, rightmost tab, default Off,
exact firewall rules, portrait video after manual `iwm_request_fg(-1, 4020)`),
found the black-screen return-Home gap, landscape stall and silent audio, and
removed the test package. The follow-up fixes still need car re-validation
before this work is treated as finished; audio remains unasserted.

## References

- `UxPlay` 1.73.7: <https://github.com/FDH2/UxPlay> (GPL-3.0-or-later)
- `rust-airplay`: <https://github.com/rust-airplay/rust-airplay> (GPL-3.0-or-later)
- UxPlay / PlayFair / OpenSSL / libplist provenance: see
  `packages/airplay/docs/THIRD_PARTY_NOTICES.md`
- `packages/airplay/README.md` and `SPEC.md`
