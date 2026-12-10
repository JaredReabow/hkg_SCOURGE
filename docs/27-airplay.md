# 27 — AirPlay mirroring receiver (WIP)

TARGET: Ioniq 5 Gen5W_L (Linux x86-64), firmware 260128 (EU).

**Status: WIP. Offline/host validated; video mirror is car-observed, audio
was car-observed silent (FAIL) and its ALSA/decoder isolation is pending, and
the structured car round is pending.** The work
is a WIP checkpoint on `airplay/wip-m1-m3`, not merged to `main`; it must not
be treated as a finished release before the structured car round completes and
the remaining blockers close.
The primary install lane is the schema-2 `.scpkg` draft in
`packages/airplay/docs/PACKAGE.md`: normal `airplay` is park-only; the separate
`airplay-owner-override` package is the explicit unsafe video-while-driving
variant. The package is default Off and plans successfully with manager 0.9.0;
it ships adapter QML rather than patching the shared HomeScreen. Runtime
Start/Stop uses the manager's receipt-authoritative `/service` with
`approve:true`; Start is Park/verify-gated, Stop is receipt/guard/systemd
gated, actions are bounded and unknown state is never rendered as On. The
adapter host and real manager-registry gate are now exercised offline (Qt 6,
not vendor Qt 5); a temp-FS lifecycle test covers apply/remove, default Off,
owner H1 and rollback, while car apply/rollback remains pending. The legacy USB
lane remains for old builds.
See `packages/airplay/docs/STATUS.md`, `CAR-VALIDATION.md` and `TODO.md`.

Offline evidence at this checkpoint: manager 0.9.0 with 337 core, 31 scourged
and 24 harness checks; 14 plan-evidence checks; 23 package checks; 15 packaged
QML checks; 15 adapter-host checks; 1 real-registry test plus 6 QML cases;
Networking 24 QML / 23 fixtures; 3 temp-FS lifecycle tests; 15 audio-parser
tests (P5a). The full `tools/vm` suite is 774 tests with the reviewed 4F+2E
(environment-dependent). None of this is a car result.

## Why this shape

The head unit already has the pieces a receiver needs:

- Intel Atom with the vendor `mfxdecode`/`mfxsink` GStreamer path used by
  CarPlay. `AppProjection` uses:
  `h264parse config-drain=1 ! mfxdecode live-mode=true ! mfxsink display=2
  ivi-surface-id=4010 ... 1920x720`.
- GStreamer 1.8.3 with `avdec_aac` (AAC-ELD/LATM strings), `alsasink`, and the
  `media_mixer`/`default` ALSA PCMs from `/etc/asound.conf`.
- The vendor mDNSResponder (`mdnsd`) already owning UDP 5353 for CarPlay. We
  register through its `libdns_sd` client instead of starting a second
  responder.
- The ivi window manager's `iwm_request_fg` exported by
  `libivi-window-manager-api.so.1`.

The receiver is therefore a Rust protocol daemon plus a thin vendor-side helper,
not a replacement head unit.

## Architecture

```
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

The Rust daemon is static musl. The helper is the only dynamic first-party
binary, linked against the owner's firmware at build time. Nothing is flashed
and no `/app` file is patched by the headless package.

## Build

```sh
bash scripts/00_fetch_rust.sh
bash packages/airplay/scripts/build_rust.sh --fetch
SCOURGE_ROOTFS=/path/to/work/rootfs bash packages/airplay/scripts/build_helper.sh
SCOURGE_ROOTFS=/path/to/work/rootfs bash packages/airplay/scripts/build_payload.sh

# draft schema-2 package (normal + owner override), host smoke only
python3 packages/airplay/scripts/build_scpkg.py --allow-unsigned
```

The package lane is documented in `packages/airplay/docs/PACKAGE.md`. Manager
0.9.0 produces a successful `plan` for both variants (package-UI and
unsigned-smoke hard warnings, plus the owner bundle's
`airplay-owner-override` hard/H1). `/service` Start/Stop, removal safety,
wants sweep and service state have offline manager tests; apply/remove/rollback
is exercised in temp FS (not the car), and the adapter host plus real-registry
gate are offline Qt 6 only. Vendor Qt 5.4 evidence and car execution remain
pending.

The Cargo source is pinned in `config/third_party.lock` (`rust-airplay`
commit `e14c9dd...`) and vendored under gitignored `third_party/`. The helper
links the unit's `libc` 2.25, `libdns_sd` and `libivi-window-manager-api`; the
build gates symbols newer than GLIBC 2.25.

## Install

Copy `packages/airplay/out/usb/` to the root of a FAT/exFAT stick and plug it
into the car (parked, owner present). The failsafe runs `run_stuff.sh`.

Restore by copying `run_stuff_restore.sh` over the loader name. Data/config/logs
under `/rw_data/airplay` are preserved unless `AIRPLAY_PURGE=1`.

## Configuration

See `packages/airplay/artifacts/config/airplay.json.example`. Defaults:

- name `IONIQ5 AirPlay`, port `7100`, ivi surface `4020`, no PIN.
- video policy `park_only` (fail closed on missing/stale Battery status).
- the package page reads `http_bind`/`data_dir` from the installed example
  config and embeds no status port; audio `media_mixer` through the raw
  AAC-ELD helper; video
  `mfxdecode`/`mfxsink` with an always-fitted 1920×720 output; HLS off.
- ALAC/audio-only AirPlay is deliberately unsupported; the RAOP `cn` record is
  `3` (AAC-ELD) only.
- vendor mDNS registration; the built-in responder is an explicit
  `mdns_fallback=true` opt-in because a second responder can disturb CarPlay's
  mdnsd.

Network policy (`docs/28`): the media listener `tcp/7100` on `wlan0` is the
only LAN exception the platform grants, pinned to this package, unit and
executable. The status/policy API stays on `127.0.0.1:8096`; the daemon refuses
a non-loopback `http_bind` and a `POST` without a loopback `Host` header.
Offline/VM-validated only — car reachability from the AP is pending.

`POST /set?policy=always` (or `park_only`) changes the policy at runtime and
persists it; the normal package refuses `always` (`allow_policy_override` is
false). Only the separate owner-override package enables it. The endpoint is bound to a
loopback address, requires a loopback `Host` header, and carries no secrets. It
has no authentication: any local process is already root-equivalent on this
unit, so the QML confirmation card is a safety prompt, not a security boundary.

## Policy and safety

The normal package is fixed to park-only. The stock head unit locks video while
driving; the separate `airplay-owner-override` package deliberately bypasses
that. It is an explicit owner override, is reported in `/status`, and should be
enabled only after checking local law and the safety implications. Tests and
installs are performed parked and off-road.

## Troubleshooting

| Symptom | Check |
|---|---|
| Receiver not in the iPhone list | `/var/run/mdnsd`, helper log, `_airplay._tcp` registration, firewall/multicast, AP/client mode |
| Discovered but no picture | `video-gst.log`, `/tmp/WindowManager.log`, `iwm_request_fg`, surface id collision, park gate |
| Picture but no sound | `audio-gst.log`, `aplay -l`, `media_mixer` volume, AudioManager routing |
| Service will not start | `systemctl status airplay-receiver`, `/rw_data/airplay/receiver.log` |
| Install fails on SMACK | installer must run from the normal USB failsafe (`_` label) |
| After firmware update | reinstall from the USB tree; `/rw_data` data is preserved |

## Car validation

The structured round is in `packages/airplay/docs/CAR-VALIDATION.md`: read-only
inventory, local H.264 pipeline/FG, real iPhone mirror/audio, then reconnect,
ignition, Home/standby/camera, thermal and restore. Every step is parked and
needs explicit owner confirmation. Do not merge this branch to `main` until the
round is complete and the gaps are fixed.

## References

- `rust-airplay`: <https://github.com/rust-airplay/rust-airplay> (GPL-3.0-or-later)
- UxPlay / PlayFair provenance: see `packages/airplay/docs/THIRD_PARTY_NOTICES.md`
- `packages/airplay/README.md` and `SPEC.md`
