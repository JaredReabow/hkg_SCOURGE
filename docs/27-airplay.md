# 27 — AirPlay mirroring receiver (WIP)

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware 260128 (EU).

**Status: WIP. Offline/host validated; the historical Rust receiver's video
mirror is car-observed, audio was car-observed silent (FAIL) and its
ALSA/decoder isolation is pending, and the structured car round is pending.**
The work is a WIP checkpoint on `airplay/wip-m1-m3`, not merged to `main`; it
must not be treated as a finished release before the structured car round
completes and the remaining blockers close. The primary install lane is the
schema-2 `.scpkg` draft in `packages/airplay/docs/PACKAGE.md`: the normal
`airplay` package is park-only, default Off, registers no standalone tile, and
provides the **AirPlay tab** in the split Networking host; the separate
`airplay-owner-override` package is the explicit unsafe video-while-driving
variant and keeps the old Rust receiver and standalone tile. The package
plans successfully with manager 0.9.0. Runtime Start/Stop uses the manager's
receipt-authoritative `/service` with `approve:true`; Start is
Park/verify-gated, Stop is receipt/guard/systemd gated, actions are bounded
and unknown state is never rendered as On. A temp-FS lifecycle test covers
apply/remove, default Off, owner H1 and rollback, while car apply/rollback
remains pending. The legacy USB lane remains for old builds.
See `packages/airplay/docs/STATUS.md`, `CAR-VALIDATION.md` and `TODO.md`.

Offline evidence at this checkpoint: manager 0.9.0 with 344 core, 33 scourged
and 24 harness checks; 14 plan-evidence checks; 23 package checks; 16 packaged
QML checks; 15 adapter-host checks; Networking 13 QML cases; 3 temp-FS
lifecycle tests; 23 Python + 28 Rust netpolicy tests; 15 audio-parser tests
(P5a). The full `tools/vm` suite is 774 tests with the reviewed 4F+2E
(environment-dependent). None of this is a car result.

## Why this shape

The head unit already has the pieces a receiver needs:

- Intel Atom with the vendor `mfxdecode`/`mfxsink` GStreamer path used by
  CarPlay, GStreamer 1.8.3 with `avdec_aac`, `alsasink` and the
  `media_mixer`/`default` ALSA PCMs from `/etc/asound.conf`.
- The vendor mDNSResponder (`mdnsd`) already owning UDP 5353 for CarPlay. Both
  the UxPlay receiver (via `dlopen("libdns_sd.so")`) and the historical helper
  register through the vendor client instead of starting a second responder.
- The ivi window manager's `iwm_request_fg` exported by
  `libivi-window-manager-api.so.1`.

The normal package therefore wraps UxPlay 1.73.7 under a small static-musl
first-party supervisor and a loopback display child, rather than shipping a
protocol implementation of its own. The historical Rust protocol receiver
remains in the owner-override and legacy lanes.

## Architecture

```
normal airplay package (UxPlay 1.73.7, Networking tab provider)
airplay-supervisor (static musl; unit default disabled/inactive)
  ├─ park policy from Battery status.json + /status /set 127.0.0.1:8096
  ├─ status.json mirror + manager /service start/stop life cycle
  ├─ airplay-receiver = UxPlay 1.73.7 (dynamic vendor glibc/GStreamer;
  │    vendor libdns_sd.so via dlopen; RTSP 7100-7102; optional -pin)
  └─ separate vendor gst-launch-1.0 display child:
       udpsrc 127.0.0.1:5000 caps=application/x-rtp,...H264 payload=96
       ! rtph264depay ! h264parse ! video/x-h264,stream-format=byte-stream
       ! mfxdecode live-mode=true ! videoconvert ! videoscale add-borders=true
       ! video/x-raw,width=1920,height=720 ! mfxsink display=2
         ivi-surface-id=4020 ... fullscreen=true
airplay-firewall.sh: iptables WL_DYNAMIC_IN TCP/UDP 7100-7102 on wlan0 only
  while the unit is started; ExecStopPost removes them; vendor mdnsd untouched
```

```
owner-override / legacy Rust lane (rust-airplay)
airplay-receiver (static musl)
  ├─ rust-airplay: discovery/pairing/FairPlay/RTSP/mirror/HLS
  ├─ park policy from Battery status.json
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
is exercised in temp FS (not the car), and the adapter host plus Networking
page host are offline Qt 6 only. Vendor Qt 5.4 evidence and car execution
remain pending.

The Cargo source is pinned in `config/third_party.lock` (`rust-airplay`
commit `e14c9dd...`, `uxplay` 1.73.7 commit `df67c21...`, plus OpenSSL,
libplist and CMake pins) and vendored/fetched under gitignored `third_party/`.
The helper links the unit's `libc` 2.25, `libdns_sd` and
`libivi-window-manager-api`; the build gates symbols newer than GLIBC 2.25.

## Install

Copy `packages/airplay/out/usb/` to the root of a FAT/exFAT stick and plug it
into the car (parked, owner present) for the legacy lane. The failsafe runs
`run_stuff.sh`. The schema-2 bundles under `packages/airplay/out/scpkg/` are
applied through the manager; the normal package is default Off and exposes the
AirPlay tab in Networking.

Restore by copying `run_stuff_restore.sh` over the loader name (legacy lane).
Data/config/logs under `/rw_data/airplay` are preserved unless
`AIRPLAY_PURGE=1`. The schema-2 normal package's supervisor owns the loopback
status API; the page controls Start/Stop only through manager `/service`.

## Configuration

See `packages/airplay/package/config/airplay.json` (schema-2 bundle) and the
legacy `packages/airplay/artifacts/config/airplay.json.example`. Defaults:

- name `IONIQ5 AirPlay`, port `7100`, ivi surface `4020`, no PIN; optional
  `/rw_data/airplay/pin` (exactly four digits) is passed to UxPlay as `-pin`
  for legacy-raw desktop senders such as `tvpipe`.
- video policy `park_only` (fail closed on missing/stale Battery status).
- the package page reads `http_bind`/`data_dir` from the installed example
  config and embeds no status port; the main path runs UxPlay with a separate
  vendor `gst-launch-1.0` display child (`-vrtp` on loopback UDP 5000) always
  fitted to 1920×720; the historical Rust owner/legacy path keeps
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
stop. The status/policy API stays on `127.0.0.1:8096`; the supervisor/daemon
refuses a non-loopback `http_bind` and a `POST` without a loopback `Host`
header. Offline/VM-validated only — car reachability from the AP is pending.

`POST /set?policy=always` (or `park_only`) changes the policy at runtime and
persists it; the normal package refuses `always` (`allow_policy_override` is
false). Only the separate owner-override package enables it. The endpoint is
bound to a loopback address, requires a loopback `Host` header, and carries no
secrets. It has no authentication: any local process is already root-equivalent
on this unit, so the QML confirmation card is a safety prompt, not a security
boundary.

## Policy and safety

The normal package is fixed to park-only. The stock head unit locks video while
driving; the separate `airplay-owner-override` package deliberately bypasses
that. It is an explicit owner override, is reported in `/status`, and should be
enabled only after checking local law and the safety implications. Tests and
installs are performed parked and off-road.

## Troubleshooting

| Symptom | Check |
|---|---|
| Receiver not in the iPhone list | `/var/run/mdnsd`, UxPlay/helper log, `_airplay._tcp` registration, firewall TCP/UDP 7100-7102 on `wlan0`, AP/client mode |
| Discovered but no picture | display log (`/rw_data/airplay/logs/display.log`), receiver log, `/tmp/WindowManager.log`, `iwm_request_fg`, surface id collision, park gate |
| Picture but no sound | UxPlay/audio log, `aplay -l`, `media_mixer` volume, AudioManager routing |
| Service will not start | manager `/service` status, `airplay-supervisor`/`receiver.log`, `/rw_data/airplay/config.json` |
| Legacy raw sender pairing fails | write a four-digit PIN to `/rw_data/airplay/pin` (for `tvpipe` set `1234`); iPhone pair-setup needs no PIN |
| Install fails on SMACK | installer must run from the normal USB failsafe (`_` label) |
| After firmware update | reinstall from the USB tree; `/rw_data` data is preserved |

## Car validation

The structured round is in `packages/airplay/docs/CAR-VALIDATION.md`: read-only
inventory, local H.264 pipeline/FG, real iPhone mirror/audio, then reconnect,
ignition, Home/standby/camera, thermal and restore. Every step is parked and
needs explicit owner confirmation. For the main package the round also checks
that Off means no AirPlay process/listener/firewall rule/mDNS change, that
flipping the Networking AirPlay tab On/Off leaves CarPlay undisturbed while
Off, and that the UxPlay supervisor/display/firewall start/stop cleanly. Do
not merge this branch to `main` until the round is complete and the gaps are
fixed.

## References

- `UxPlay` 1.73.7: <https://github.com/FDH2/UxPlay> (GPL-3.0-or-later)
- `rust-airplay`: <https://github.com/rust-airplay/rust-airplay> (GPL-3.0-or-later)
- UxPlay / PlayFair / OpenSSL / libplist provenance: see
  `packages/airplay/docs/THIRD_PARTY_NOTICES.md`
- `packages/airplay/README.md` and `SPEC.md`
