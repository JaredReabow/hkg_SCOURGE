# SCOURGE AirPlay receiver — experimental

**Status: WIP. Offline/host validated, plus a 2026-12-16 parked-car bench
session on the normal package (owner observation; test package removed). The
session observed portrait video and the manager lifecycle, and found
foreground, return-Home, landscape-rotation and silent-audio issues. Follow-up
fixes are offline-validated only and need a car re-test; the structured car
round is pending.** This WIP work is merged to local `main` (from `airplay/wip-m1-m3`; not pushed)
and must not be presented as car-validated. The primary install lane
is the schema-2 `.scpkg` package (draft; see `docs/PACKAGE.md`); the legacy USB
installer remains for old builds.

The receiver mirrors an iPhone/iPad screen to the Gen5W front display using the
vendor hardware decoder and ivi surface. The main (`airplay`) package runs
UxPlay 1.73.7 as `airplay-receiver` under a first-party static-musl
`airplay-supervisor`; it registers no standalone tile and appears as the
rightmost **AirPlay tab** in the split Networking host (after SSH). The
historical Rust receiver remains in the `airplay-owner-override` bundle and
the legacy USB lane:

- `airplay-supervisor` — normal package: loopback `127.0.0.1:8096` `/status`,
  manager `/service` lifecycle, launches UxPlay and (only while a client is
  connected) a separate vendor `gst-launch-1.0` display child. It runs a
  loopback RTP proxy (5000 → 5001), buffers packets from the latest H264 SPS,
  restarts the display child on SPS/rotation change or a 2.5 s stall and
  replays the buffer, raises surface 4020 via `airplay-helper fg` (display
  index `-1`) and restores `AppHomeScreen` on disconnect/stop. It reads
  optional `/rw_data/airplay/pin` (four digits) for legacy-raw senders such as
  `tvpipe`.
- `airplay-receiver` — in the normal package, pinned UxPlay 1.73.7 (dynamic
  vendor GStreamer, static OpenSSL 1.1.1w + libplist 2.3.0, vendor
  `libdns_sd.so` via `dlopen`, GLIBC <= 2.25), launched with `-vsync no` so
  `alsasink device=media_mixer` uses `sync=false`; in the owner-override
  package, the static-musl Rust protocol daemon. `airplay-firewall.sh` opens
  exactly TCP/UDP 7100-7102 on `wlan0` only while the normal unit is started.
- `airplay-helper` — a small C helper built against the owner's firmware;
  registers `_airplay._tcp`/`_raop._tcp` through the vendor mDNSResponder,
  requests the ivi foreground (`fg` uses `iwm_request_fg(-1, surface)`) and
  restores Home (`home` uses app_id `AppHomeScreen`).
- `airplay-audio` — a vendor-GStreamer `appsrc` helper that feeds raw AAC-ELD
  access units to `avdec_aac ! alsasink` (Rust owner/legacy lane).
- vendor `gst-launch-1.0` display child — fed by the supervisor's loopback
  proxy on 127.0.0.1:5001 (UxPlay `-vrtp` sends to 5000):
  `rtph264depay ! h264parse ! mfxdecode live-mode=true ! videoconvert !
  videoscale add-borders=true ! mfxsink`, always fitted to 1920x720. The
  owner/legacy Rust lane keeps its `fdsrc ! h264parse ! mfxdecode ! mfxsink`
  pipeline.

No firmware is flashed and no `/app` file is patched by the package. The main
package is default Off and its unit is disabled/inactive: while Off there is no
AirPlay process, listener, firewall rule or mDNS/WiFi-mode change at boot.

## Requirements

- Rooted Ioniq 5 Gen5W (260128 EU) with the normal USB failsafe.
- `work/rootfs` (the owner's extracted firmware) on the builder for the C
  helper; never committed.
- Network reachable by the phone: the WiFi package client mode or the CarPlay
  AP. The receiver does not create an access point itself.
- Park gating is removed from AirPlay: config defaults are `video_policy=always`
  and `allow_policy_override=true`; the Battery status file is not required.
  Check local law and safety before enabling video while driving.

## Build

```sh
# once, network
bash scripts/00_fetch_rust.sh

# pinned UxPlay 1.73.7 (container runtime; downloads pinned archives)
bash packages/airplay/scripts/build_uxplay.sh

# static-musl supervisor + owner-override Rust receiver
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
`airplay` package is default Off and ungated; the separate
`airplay-owner-override` package keeps the historical Rust receiver and its
standalone tile. Manager 0.9.0 supports schema-2 plan/apply/remove; a temp-FS
lifecycle test applies/removes both real variants, checks default Off and owner
H1 and rolls back a failed apply. The manager also provides the
receipt-authoritative `/service` Start/Stop route (explicit `approve`, bounded
deadline; AirPlay Start is exempt from the fresh Park check). The adapter host
and packaged page/tile suite run offline Qt 6; the main real-registry gate
covers the Tweaks/Battery/Reboot packages rather than AirPlay; vendor Qt 5.4
evidence and structured car runtime remain pending. See `docs/PACKAGE.md` and
`docs/CAR-SESSION-20261216.md`.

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
| `pin` | `null` | no PIN; the WPA2 AP is the gate. A number selects a fixed PIN. The normal UxPlay supervisor also accepts optional `/rw_data/airplay/pin` (four digits) for legacy-raw senders |
| `video_policy` | `always` | legacy compatibility field; Park gating is removed and AirPlay is available when started |
| `allow_policy_override` | `true` | legacy compatibility field; no Park gate is enforced |
| `audio` | `true` | `media_mixer` audio path |
| `hls` | `false` | non-DRM HLS video experiment |
| `mdns` | `vendor` | `vendor` (libdns_sd), `builtin` (mdns-sd), `off` |
| `video_sink` | `mfxsink` | vendor ivi sink; `fakesink` for host tests |
| `video_decoder` | `mfxdecode` | vendor hardware decoder |
| `audio_sink` | `media_mixer` | ALSA PCM; `default`/`main_mixer` are diagnostics |
| `audio_helper_path` | package `bin/airplay-audio` | raw AAC-ELD appsrc helper |
| `http_bind` | `127.0.0.1:8096` | local status endpoint |

The receiver reloads the file on a network restart. Changing
name/port/surface requires a service restart. Park gating and the page policy
controls are removed; legacy `/set` remains only as a stored config field and
does not gate AirPlay.

## Status endpoint

```sh
curl -s http://127.0.0.1:8096/status
```

The endpoint is loopback-only and requires a loopback `Host` header. It has no
authentication: any local process is already root-equivalent on this unit.
`status.json` is mirrored to `/rw_data/airplay/status.json` for the QML page.
The status has no PIN or key material. `video_frames` counts RTP marker frames
observed by the supervisor proxy; UxPlay decodes audio in-process, so the
supervisor has no honest audio-frame counter and the page shows only the audio
state without a `/ 0` denominator.

## iPhone use

1. Join the phone to the same network as the car (CarPlay AP or home/client
   Wi-Fi).
2. Control Center > Screen Mirroring > **IONIQ5 AirPlay**.
3. With no PIN the phone may pair using the legacy flow; with a fixed PIN the
   phone prompts once and stores the pairing.

## Networking tab and owner/legacy tile (WIP)

The main `airplay` manifest registers no standalone HomeScreen tile
(`ui.tiles: []`). Its `Page.qml` is loaded as the rightmost **AirPlay tab**
(after SSH) by the split Networking host
(`packages/scourge-ui/.../networking/Page.qml`), which queries
`GET /packages`, matches the reviewed fixed catalog entry
`{id: "airplay", package: "airplay", page: "airplay"}`, loads
`../airplay/Page.qml`, and sets the page's `embedded` property plus geometry;
the host owns the tab strip/title/chrome. The page shows
Off/Starting/On/Streaming/Stopping/Error and controls the receiver through the
manager's `POST /service` with `approve:true`; it never calls `systemctl`. The
owner-override package keeps its standalone adapter tile.

The legacy USB installer adds the old **AirPlay** tile to the Advanced home and
full-screen status overlay via `payload/lib/patch_advanced.sh`; the installer
accepts only the stock hash or a known Hello/Battery/WiFi/Tweaks marker as the
pre-patch base and otherwise fails closed as `ui=failed:unknown-base`. The
patcher uses only shell/awk/sed (the unit has no Python). `AIRPLAY_UI=0`
installs the headless receiver only. Restore puts the backed-up Advanced QML
back, removes the AirPlay QML files/assets and restarts AppHomeScreen.

## Diagnostics

`run_stuff_diag.sh` collects `gst-inspect`, ALSA, network, mDNS, ivi and receiver
logs to `airplay_diag.txt` on the stick. Review it before sharing: it contains
local addresses and process listings, never the PIN/keys.

The Rust logs are under `/rw_data/airplay/logs/`; UxPlay and display child
stderr are in `receiver.log` and `display.log`. Logs are capped best-effort at
service start for the child logs.

## Limitations / known TODO

- No structured car round yet. The 2026-12-16 parked-car bench session
  observed portrait video, manager start/stop and the rightmost tab on the
  normal package, and recorded foreground, return-Home, landscape-rotation and
  silent-audio failures. The follow-up helper/supervisor/UI fixes are
  offline-validated only; audio audibility and rotation recovery on the car,
  CarPlay coexistence while Off/On, and long-session behavior remain pending.
- **ALAC/audio-only AirPlay is deliberately not supported.** The advertisement
  publishes `cn=3` (AAC-ELD) only. Mirroring audio uses AAC-ELD; Apple
  Music/audio-only AirPlay is out of scope.
- HLS is non-DRM only; FairPlay Streaming content is refused.
- The Networking AirPlay tab/owner tile and the UxPlay supervisor/display
  pipeline are WIP. The packaged page controls the receiver through manager
  `/service`; the adapter host and Networking page tests are offline Qt 6
  only, vendor Qt 5.4 evidence is pending.
- Park gating is removed from AirPlay by owner order (2026-12-16); the legacy
  owner-override bundle keeps its historical classification, and local law and
  safety remain the owner's responsibility.

See `docs/STATUS.md`, `docs/CAR-VALIDATION.md`, `docs/CAR-SESSION-20261216.md`
and `TODO.md`.
