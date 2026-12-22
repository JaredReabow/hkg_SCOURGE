# SPEC — AirPlay mirroring receiver (WIP)

TARGET: Ioniq 5 Gen5W_L (x86-64 Linux), firmware 260128 (EU).

**Status: WIP. Offline/host validated; car validation pending (a 2026-12-16
parked-car bench session observed portrait video and silent audio — audio
remains honestly unasserted). This work is merged into `main`/`origin/main`
(from `airplay/wip-m1-m3`) as WIP and must not be released or presented as
finished before the car round and the required reviews.**

This document retains the historical M1-M3 Rust-receiver specification. The
current primary `airplay` package wraps UxPlay 1.73.7 under
`airplay-supervisor`, registers no standalone tile, and appears as the AirPlay
tab in the split Networking host; the Rust receiver remains in the
`airplay-owner-override` and legacy USB lanes. See `docs/PACKAGE.md` for the
current package shape and validation status.

## 1. Goal

Receive an iPhone/iPad AirPlay mirroring session on the Gen5W head unit and play
the H.264 mirror and AAC-ELD audio on the 1920×720 front display and the
vehicle's media audio path.

## 2. Non-goals

- No firmware flash, updater, bootloader, partition or OEM binary patching.
- No replacement of the OEM CarPlay/AirPlay stack.
- No second mDNS responder unless the vendor registration path fails and the
  owner explicitly enables the fallback.
- No DRM/FairPlay Streaming video content.
- No ALAC/audio-only AirPlay. The receiver advertises `cn=3` (AAC-ELD) only.
- No claim of car validation from host or VM evidence.

## 3. Components

| Component | Language | Linkage | Role |
|---|---|---|---|
| `airplay-receiver` | Rust 2021 | static musl | protocol, pairing, FairPlay, policy, status, child supervision |
| `airplay-helper` | C11 | vendor glibc 2.25 + libdns_sd + libivi | mDNS registration and ivi foreground |
| `airplay-audio` | C11 | vendor glibc 2.25 + vendor GStreamer | raw AAC-ELD appsrc helper |
| `gst-launch-1.0` | vendor | vendor | video decode/sink and AAC-LC fallback |

The Rust daemon never links vendor libraries. The helper is the only dynamic
first-party binary; it contains no OEM code.

## 4. Data flow

```
phone --mDNS/_airplay._tcp--> vendor mdnsd --> libdns_sd helper
phone --RTSP/FairPlay-----> Rust receiver
phone --mirror TCP--------> rust-airplay --> Annex-B frames --> gst-launch
                                                               fdsrc
                                                               ! h264parse config-drain=1
                                                               ! mfxdecode live-mode=true
                                                               ! mfxsink display=2
                                                                 ivi-surface-id=4020 ...
```

AAC-ELD is delivered as one raw access unit per `appsrc` buffer to the vendor
GStreamer helper (`airplay-audio`), with `codec_data=f8e85000`; the LOAS path
is not used. AAC-LC HLS remains ADTS/`aacparse` and is disabled by default.
ALAC is explicitly unsupported.

## 5. Policy (Park gating removed)

- Park gating is removed from AirPlay (owner order, 2026-12-16). Actual
  behavior: the normal package config defaults to `video_policy=always` and
  `allow_policy_override=true`; the supervisor does not read Battery state
  before starting/retaining video, the packaged page has no Park/policy
  controls, and manager `/service` Start skips the fresh Park check for
  `airplay` and `airplay-owner-override` (other package Starts remain
  Park-gated; Stop still requires receipt/guard/systemd). Safe use is not
  changed by this exemption: installs/tests are parked and off-road, and
  AirPlay must not be enabled or used while driving.
- `video_policy`/`allow_policy_override` and the legacy `/set` endpoint remain
  as compatibility fields/config plumbing for the historical Rust receiver;
  they do not gate the main UxPlay/supervisor path. The separate
  `airplay-owner-override` package keeps its historical marker and hard/H1
  platform classification; the two variants conflict with each other.

## 6. Identity and pairing

- 32-byte seed and a generated locally-administered device id are stored in
  `/rw_data/airplay/identity.json` (0600).
- Paired client keys are persisted in the same file through the `on_client`
  callback.
- Default PIN: none (`PinMode::Disabled`, legacy pairing only). A fixed
  four-digit PIN is available by setting `pin`.
- The helper's `pk`/`pi`/features TXT records are generated from the same seed
  and defaults as `rust-airplay`'s `/info`, so discovery and `/info` agree.

## 7. Install layout

The primary lane is the manager-first flow in
`docs/38-installation-and-migration.md` and the schema-2 `.scpkg` draft
(`docs/PACKAGE.md`), with package-owned binaries under
`/app/share/scourge/packages/airplay/bin/`, the adapter QML under
`.../scourge-packages/airplay/`, and `/rw_data/airplay` for owner
config/identity/logs. The unit is disabled/inactive; the manifest sets
`runtime_control:true` and the page uses the manager's receipt-authoritative
`/service` with `approve:true`. Start requires the stored grant (AirPlay is
exempt from the fresh Park check), Stop requires the receipt/guard/systemd, and
each action is bounded. The default state is Off and runtime Start does not
enable the unit. Stop requires positive Off/stopped status evidence or times
out at 20 s; `ok:false` status documents are rejected and Streaming requires
media progress. The 2026-12-16 parked-car bench session installed, started
and removed the normal package; the follow-up foreground, return-Home, rotation
and audio fixes are offline-validated only and need a car re-test. Audio
remains unasserted after the silent-audio FAIL.

The legacy USB lane is deprecated for new installs (see
`docs/38-installation-and-migration.md`); it still installs:
`/rw_data/airplay/bin/{airplay-receiver,airplay-helper}`,
`/rw_data/airplay/config.json`, identity/status/logs, and
`/etc/systemd/system/airplay-receiver.service` (legacy unit). It is not used by
the package bundle; keep its restore path for existing installs.

The installer and restore both verify `manifest.md5`; restore does so before
sourcing payload code or removing the working receiver. The installer checks
vendor paths and free space,
backs up existing files, installs with verified copies, sets/read-backs the
SMACK `_` exec label, starts the unit, and verifies the running process label.
Restore removes the binary/helper/unit and preserves data unless
`AIRPLAY_PURGE=1`.

## 7a. Networking tab / owner tile

The main package registers no standalone HomeScreen tile (`ui.tiles: []`). Its
`Page.qml` is loaded as the AirPlay tab by the split Networking host's curated
fixed catalog; the host sets `embedded=true`, width and height and owns the
tab strip/title/chrome. The owner-override bundle keeps the adapter-owned
standalone `Tile.qml`/`Page.qml`; neither patches the shared HomeScreen. The
page shows Off/Starting/On/Streaming/Stopping/Error and controls the receiver
through the manager's `POST /service` with `approve:true`. Start requires the
stored grant and skips the fresh Park check for `airplay`/`airplay-owner-override`
only (safe use remains parked/off-road; never use while driving); Stop
requires receipt/guard/systemd; the manager bounds the action and a timeout is
503
`service_start_timeout`/`service_stop_timeout` ("not confirmed"). The page
currently renders any non-200 as "Package manager control unavailable"; its
own 20 s bound says "Start/Stop timed out". Missing or
unknown receiver state renders **Unknown**, never On, and a missing/refusing
route reports "Package manager control unavailable"; the page never calls
`systemctl`. Offline evidence covers the Networking host (15 Qt 6 QML cases;
AirPlay rightmost after SSH, car-observed 2026-12-16), the packaged page/owner
tile contract (19 Qt 6 checks), the production adapter gate (17 Qt 6 checks;
the separate adapter spike is 15) and the 3
temp-FS lifecycle tests (apply/remove/default-Off/H1/rollback); the real
manager registry test covers main's Tweaks/Battery/Reboot packages rather
than AirPlay. The vendor Qt 5 host, real systemd behavior and the structured
car round remain pending. The legacy lane still uses
`AirPlayTile.qml`/`AirPlayPage.qml` and the install-time patcher for old
builds; that path is not in the `.scpkg`.

The installer stores the pre-patch Advanced QML under
`/rw_data/airplay/backup/<stamp>/HomeScreen/`; restore puts it back and removes
the AirPlay QML/assets. `AIRPLAY_UI=0` skips the UI. The overlay/tile is WIP and
must not be presented as car-validated.

## 8. Failure behavior

| Failure | Behavior |
|---|---|
| `mfxdecode`/`mfxsink` missing | the child exits after `Pipeline::start`; the stream reports failure asynchronously (the element is not pre-probed) |
| AAC-ELD decode missing | UxPlay/audio logs report the pipeline error; video continues. The 2026-12-16 car session opened the media_mixer pipeline but heard no audio (FAIL, unasserted); `-vsync no` is the offline fix awaiting car re-test; audible audio is not claimed |
| vendor mdnsd fails | the helper readiness handshake fails; fallback to `mdns-sd` only if `mdns_fallback=true`, else no discovery |
| network address changes | receiver restarts, status updates |
| weston/ivi helper fails | video may be behind Home; `fg` uses display index `-1` and the supervisor retries; log/status |
| landscape rotation / H264 SPS change | proxy detects the SPS change (or 2.5 s RTP stall), restarts the display child and replays packets buffered from the latest SPS |
| phone disconnects / unit stops | display child is killed and supervisor requests `AppHomeScreen` via `iwm_request_fg_with_app_id(1, "AppHomeScreen")`; previously this left a black screen. The supervisor reports video evidence only from fresh RTP media on the current connection, drops non-RTP datagrams and closes on stall/disconnect; audio remains unasserted |

## 9. Validation

- Rust unit tests: 14 lib (config, identity persistence, legacy policy
  plumbing, LOAS/ADTS framing, HTTP/Host, pipeline writer) + 14 receiver +
  11 supervisor (RTP payload/SPS/marker parsing, replay/rotation state,
  UxPlay/display argument vectors, fresh-media/stall evidence).
- Static-musl gate: no `PT_INTERP`/`DT_NEEDED`.
- Helper gate: dynamic, no symbols newer than GLIBC 2.25.
- Vendor decode: AAC-LC ADTS through the rootfs `aacparse ! avdec_aac`.
- VM: installer/restore, service, status, mDNS helper where available.
- Car: see `CAR-VALIDATION.md`; all items currently unchecked.

## 10. Security

- The HTTP endpoint binds 127.0.0.1; the legacy `/set` field does not gate the
  main AirPlay display after Park gating was removed in actual runtime
  behavior; safe use remains parked/off-road and never while driving.
- No PIN/keys are logged; `status.json` carries no secrets.
- The helper takes a config path from the daemon and validates the fields.
- The receiver opens no shell; GStreamer arguments are fixed (no config-supplied
  arbitrary commands).
