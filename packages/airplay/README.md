# SCOURGE AirPlay receiver — experimental

**Status: WIP. Offline/host validated; video mirror is car-observed, audio was
car-observed silent (FAIL) with ALSA/decoder isolation pending, and the
structured car round is pending.** This
WIP checkpoint is on `airplay/wip-m1-m3`, not merged to `main`; it is not a
finished release and must not be presented as car-validated. The primary
install lane is the schema-2 `.scpkg` package (draft; see
`docs/PACKAGE.md`); the legacy USB installer remains for old builds.

The receiver mirrors an iPhone/iPad screen to the Gen5W front display using the
vendor hardware decoder and ivi surface. It is a Rust protocol daemon, two
vendor-side helpers and a video GStreamer child:

- `airplay-receiver` — static-musl Rust, owns discovery, pairing, FairPlay,
  RTSP, mirror/HLS framing, the park policy, status and logs.
- `airplay-helper` — a small C helper built against the owner's firmware;
  registers `_airplay._tcp`/`_raop._tcp` through the vendor mDNSResponder and
  requests/releases the ivi foreground.
- `airplay-audio` — a vendor-GStreamer `appsrc` helper that feeds raw AAC-ELD
  access units to `avdec_aac ! alsasink`; the legacy AAC-LC path still uses
  `gst-launch`.
- `gst-launch-1.0` video child — `mfxdecode ! videoscale ! mfxsink`, always
  fitted to 1920x720.

No firmware is flashed and no `/app` file is patched by the headless M1/M2
package. M3 adds an optional status tile/overlay and is marked WIP.

## Requirements

- Rooted Ioniq 5 Gen5W (260128 EU) with the normal USB failsafe.
- `work/rootfs` (the owner's extracted firmware) on the builder for the C
  helper; never committed.
- Network reachable by the phone: the WiFi package client mode or the CarPlay
  AP. The receiver does not create an access point itself.
- For the default park-only policy, the Battery package's
  `/rw_data/battery/status.json`. Unknown/missing means video is blocked; set
  `video_policy` to `always` only in the separate owner-override package.

## Build

```sh
# once, network
bash scripts/00_fetch_rust.sh
bash packages/airplay/scripts/build_rust.sh --fetch

# helper: links the unit's glibc/libdns_sd/libivi, no OEM code shipped
SCOURGE_ROOTFS=/path/to/work/rootfs \
  bash packages/airplay/scripts/build_helper.sh

# draft schema-2 package bundles (host smoke, unsigned)
python3 packages/airplay/scripts/build_scpkg.py --allow-unsigned

# legacy USB tree for old builds
SCOURGE_ROOTFS=/path/to/work/rootfs \
  bash packages/airplay/scripts/build_payload.sh
```

Package outputs: `packages/airplay/out/scpkg/`. Legacy outputs:
`packages/airplay/out/usb/`.

## Install

### Package (primary, WIP)

Build a draft schema-2 bundle with `scripts/build_scpkg.py`. The normal
`airplay` package is park-only and default Off; the separate
`airplay-owner-override` package is the explicit unsafe video-while-driving
variant. Manager 0.9.0 supports schema-2 plan/apply/remove; a temp-FS lifecycle
test applies/removes both real variants, checks default Off and owner H1 and
rolls back a failed apply (not the car). The manager also provides the
receipt-authoritative `/service` Start/Stop route (explicit `approve`, Start
Park/verify, bounded deadline). The adapter host and real-registry gate run
offline Qt 6; vendor Qt 5.4 evidence and car runtime remain pending. See
`docs/PACKAGE.md`.

### Legacy USB lane (old builds)

Copy the contents of `out/usb` to the root of a FAT/exFAT stick and plug it
into the car while parked. The failsafe runs `run_stuff.sh` as root. Read
`run_stuff_result.txt`.

Restore: copy `run_stuff_restore.sh` over the loader name. The restore
verifies `manifest.md5` before disabling/removing anything, restores the QML
backup only if it passes `qmllint` and is not already patched, and preserves
app data/config/logs unless `AIRPLAY_PURGE=1`.

The installer backs up the previous binary/helper/unit/config under
`/rw_data/airplay/backup/<timestamp>/`, verifies `manifest.md5`, checks the
vendor components, hard-gates the SMACK `_` exec label and the running process
label, and starts the service. There is no automatic rollback beyond the USB
restore script.

## Configuration

`/rw_data/airplay/config.json` is created from
`payload/config/airplay.json.example` only when absent. Important keys:

| Key | Default | Meaning |
|---|---|---|
| `name` | `IONIQ5 AirPlay` | iPhone discovery name |
| `port` | `7100` | control port; the OEM CarPlay listener uses 7000 |
| `surface_id` | `4020` | free ivi surface in the GStreamer pool |
| `pin` | `null` | no PIN; the WPA2 AP is the gate. A number selects a fixed PIN |
| `video_policy` | `park_only` | `park_only` (fail closed) or `always` (owner-override package only) |
| `allow_policy_override` | `false` | `true` only in the owner-override package; normal package refuses `always` |
| `audio` | `true` | `media_mixer` audio path |
| `hls` | `false` | non-DRM HLS video experiment |
| `mdns` | `vendor` | `vendor` (libdns_sd), `builtin` (mdns-sd), `off` |
| `video_sink` | `mfxsink` | vendor ivi sink; `fakesink` for host tests |
| `video_decoder` | `mfxdecode` | vendor hardware decoder |
| `audio_sink` | `media_mixer` | ALSA PCM; `default`/`main_mixer` are diagnostics |
| `audio_helper_path` | package `bin/airplay-audio` | raw AAC-ELD appsrc helper |
| `http_bind` | `127.0.0.1:8096` | local status/policy endpoint |

The receiver reloads the file on a network restart; policy changes through the
HTTP endpoint take effect immediately. Changing name/port/surface requires a
service restart.

## Status and policy endpoint

```sh
curl -s http://127.0.0.1:8096/status
curl -s -X POST 'http://127.0.0.1:8096/set?policy=park_only'
# `policy=always` returns 403 unless the owner-override package installed its
# marker and allow_policy_override is true.

The endpoint is loopback-only and requires a loopback `Host` header. It has no
authentication: any local process is already root-equivalent on this unit. The
QML confirmation card is a safety prompt, not a security boundary.
```

`status.json` is mirrored to `/rw_data/airplay/status.json` for the QML
overlay. The status has no PIN or key material.

## iPhone use

1. Join the phone to the same network as the car (CarPlay AP or home/client
   Wi-Fi).
2. Control Center > Screen Mirroring > **IONIQ5 AirPlay**.
3. With no PIN the phone may pair using the legacy flow; with a fixed PIN the
   phone prompts once and stores the pairing.

## Status tile and overlay (M3, WIP)

The installer also adds an **AirPlay** tile to the Advanced home and a
full-screen status overlay. The overlay shows the receiver state, active
streams, frame counters, park signal, mDNS state, the current policy and the
last error. In the normal package it is fixed to `park_only`. The separate
owner-override package exposes `always`, with an explicit confirmation card
because it overrides the stock driving lockout.
The installer accepts only the stock hash or a known Hello/Battery/WiFi/Tweaks
marker as the pre-patch base; anything else fails closed as `ui=failed:unknown-base`.

The tile is inserted into the **current** Advanced QML at install time by
`payload/lib/patch_advanced.sh`, so it follows whatever Hello/Battery/WiFi/
Tweaks base is already present. The patcher uses only shell/awk/sed (the unit
has no Python). `AIRPLAY_UI=0` installs the headless receiver only. Restore
puts the backed-up Advanced QML back, removes the AirPlay QML files/assets and
restarts AppHomeScreen.

Host evidence: the patcher and vendor Qt 5.4 `qmllint` pass over the stock,
Hello, Battery/WiFi and Battery-tile variants; the installer/restore sandbox
also exercises the tile and restore. **Runtime behavior on the car is not
validated yet.**

## Diagnostics

`run_stuff_diag.sh` collects `gst-inspect`, ALSA, network, mDNS, ivi and receiver
logs to `airplay_diag.txt` on the stick. Review it before sharing: it contains
local addresses and process listings, never the PIN/keys.

The Rust logs are under `/rw_data/airplay/logs/`; child GStreamer stderr is in
`video-gst.log` and `audio-gst.log`. Logs are capped best-effort at service
start for the child logs.

## Limitations / known TODO

- No structured car round yet. Video mirror and mfxdecode/mfxsink are
  car-observed; the `media_mixer` audio path was car-observed silent (FAIL)
  and its ALSA/decoder isolation is still open.
- **ALAC/audio-only AirPlay is deliberately not supported.** The pinned
  advertisement now publishes `cn=3` (AAC-ELD) only. Mirroring audio uses
  AAC-ELD; Apple Music/audio-only AirPlay is out of scope.
- Volume changes from the phone apply to the next audio stream, not the live
  one; the car's amplifier volume remains the primary control.
- HLS is non-DRM only; FairPlay Streaming content is refused.
- The M3 tile/overlay is WIP and not car-validated. The packaged page controls
  the receiver through manager `/service`; the adapter host and real-registry
  gate are offline Qt 6 only, vendor Qt 5.4 evidence is pending, and runtime
  control is offline-tested only.
- Video-while-driving exists only in the separate, clearly labelled
  `airplay-owner-override` package. The normal package is park-only. Check
  local law and safety before enabling it.

See `docs/STATUS.md`, `docs/CAR-VALIDATION.md` and `TODO.md`.
