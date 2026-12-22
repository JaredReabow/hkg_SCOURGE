# AirPlay car bench session — 2026-12-16

Status: **owner-observed parked bench session, not the structured R1–R4
round.** Vehicle parked/off-road, owner present and operating the head unit.
The normal `airplay` package (manager 0.9.0, networking 0.1.5) was installed,
exercised, and removed at the end of the session. The work is merged into
`main`/`origin/main` as WIP. The follow-up source fixes listed at the bottom
are **offline-validated only** and need a car re-test; audio remains honestly
unasserted (no audible car audio was heard). See
`docs/38-installation-and-migration.md` for the manager-first install/migration
flow; the legacy USB lane is deprecated for new installs.

## What was verified on the car

- Manager 0.9.0 was upgraded onto the car and exposes the receipt-authoritative
  `/service` route. The normal package applied through the manager, stayed
  default Off at boot/install, and the Networking page's rightmost AirPlay tab
  (after SSH) started/stopped it through `/service` with `approve:true`.
- While started, the unit's firewall opened only TCP/UDP 7100-7102 on `wlan0`;
  after stop/removal no AirPlay process, listener, or 7100–7102 rule remained.
- UxPlay accepted the iPhone 16 Pro mirror session and forwarded H.264 over
  loopback RTP. The vendor `gst-launch-1.0` display child decoded through
  `mfxdecode` and rendered a portrait video image centred on surface 4020.
- **Foreground:** `airplay-helper fg 4020` (display index 1) returned success
  but left the video behind Home. Manual `iwm_request_fg(-1, 4020)` brought
  the portrait video to the foreground; indexes 0/2/3/4 did not.
- **Return Home:** stopping/removing the unit while surface 4020 was foreground
  left the whole screen black. `iwm_request_fg_with_app_id(1,
  "AppHomeScreen")` restored Home; using app id `"11"` did not (env
  `APPID=11` is an ApplicationManager id, while the window `app_id` string is
  `AppHomeScreen`).
- **Rotation:** rotating the iPhone to landscape stalled the displayed feed;
  returning to portrait restored it. The display child stayed alive, so a
  stale pipeline rather than a process crash was responsible.
- **Audio (FAIL, silent):** UxPlay logged `start audio connection, format
  AAC-ELD 44100/2` and `raop_rtp starting audio`, opened `/dev/snd/pcmC0D2p`
  (the shared dmix `main_48k`/SSP1 path), and the mixer controls were at
  `lge_sv_volume` 255/100%, SSP0/SSP1 Speaker on, `codec0_out mo media0_in mi`
  on. Direct `gst-launch audiotestsrc ! alsasink device=media_mixer sync=false`
  exited 0; audibility of that tone was not independently confirmed. No
  audible AirPlay audio was heard with the original supervisor arguments
  (`-vsync`, which made UxPlay's audio sink `sync=true`).
- **Status honesty:** the page showed `Audio active · Frames N / 0`; the
  supervisor never incremented `audio_frames` for the UxPlay path and
  `video_frames` counted supervisor ticks rather than real frames.

## Cleanup

The test package was removed before shutdown via the factory-side CLI
(`scourge-pkg remove airplay --approve --json`); the manager 0.9.0 generation's
own remove path was blocked on the car by systemd 225 returning `unknown` for
`systemctl is-active` on an inactive static unit. Manager 0.9.0 and networking
0.1.5 remain installed. Local evidence (logs, screenshots, strace, summary) is kept outside the repo
and is not committed.

## Fixes from this session (offline-validated, car re-test pending)

- `airplay-helper fg` now calls `iwm_request_fg(-1, surface)`; `home` defaults
  to the `AppHomeScreen` window app id.
- `airplay-supervisor` starts the display child only while a client is
  connected, schedules foreground requests with retries after surface
  creation, restores Home after stop/disconnect/unexpected display exit, and
  forwards RTP through a loopback proxy (5000 → 5001). The proxy tracks SPS
  changes and RTP marker frames, restarts the display child on rotation/SPS
  change or a 2.5 s stall, and replays the RTP packets buffered from the latest
  SPS so the new decoder starts on config/keyframe data.
- UxPlay is launched with `-vsync no` so `alsasink` uses `sync=false`; the
  display `udpsrc` uses a 1 MiB socket buffer. Both need a car re-test,
  including a phone-tone audibility check on `media_mixer` and rotation tests;
  audible audio is not claimed.
- The page no longer displays a fabricated `audio_frames` denominator; video
  frame counts come from fresh RTP media marker frames on the current
  connection (non-RTP datagrams dropped, close on stall/disconnect), and audio
  stays unasserted.
- Later 2026-12-22 offline fixes require positive Off/stopped status evidence
  before Stop returns Home (20 s timeout; XHR status 0/network errors and
  `ok:false` rejected), reject `ok:false` status documents, and require media
  progress for Streaming.
