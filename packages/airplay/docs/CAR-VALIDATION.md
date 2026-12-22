# AirPlay car-validation round (structured)

The 2026-12-16 parked bench session is recorded in `CAR-SESSION-20261216.md`;
it is owner-observed, not this structured round, and its follow-up fixes still
need re-validation here. Audio remains honestly unasserted after the silent
FAIL; the legacy USB payload is deprecated for new installs (see
`docs/38-installation-and-migration.md`) but the validation round is retained
for existing builds.

**Entry criteria:** owner present; vehicle parked and off-road; rooted head unit
with SSH; an iPhone/iPad; a test install (current schema-2 package through the
manager, or the legacy USB payload only for old builds), and `airplay_diag.txt`
from a read-only probe. Every step needs explicit owner confirmation. No step
here is to be performed while driving.

## R0 — read-only inventory

Run the package diagnostic script (or `run_stuff_diag.sh`) and record:
`uname`, GStreamer version and the `mfxdecode`/`mfxsink`/`avdec_aac`/`alsasink`
properties, `/proc/asound/cards`, `/etc/asound.conf`, `ip -4 addr`, the vendor
mdnsd state, `/tmp/WindowManager.log` tail and the airplay service state.

Stop if a required vendor element/library is missing or the display session is
not the expected 1920×720/ivi configuration.

## R1 — local pipeline and ivi

1. Copy a short H.264 clip to `/tmp` (do not commit it).
2. Run the vendor pipeline with surface 4020:
   `gst-launch-1.0 -q -e filesrc location=/tmp/test.h264 ! h264parse
   config-drain=1 ! mfxdecode live-mode=true ! mfxsink display=2
   ivi-surface-id=4020 window-x-coord=0 window-y-coord=0
   window-width=1920 window-height=720 force-aspect-ratio=true fullscreen=true
   full-color-range=true sync=false`
3. Confirm `app_surface_created`/`wm_window_created` in the WM log, then call
   `airplay-helper fg 4020` (uses `iwm_request_fg(-1, 4020)`; display indexes
   0..4 did not expose the gstreamer-pool window on 2026-12-16). Expected: the
   clip is visible and `airplay-helper home AppHomeScreen` returns Home.
4. Stop if the WM wedges or the pipeline cannot create the ivi surface; reboot
   rather than experimenting with weston.

## R2 — iPhone mirror and audio

1. Start the service while parked/off-road (actual runtime does not gate on
   Park; config defaults to `video_policy=always`, `allow_policy_override=true`;
   this does not permit in-motion use).
2. iPhone: Screen Mirroring > IONIQ5 AirPlay. Pair with no PIN (or the fixed
   PIN if configured).
3. Record: discovery time, pairing result, picture, audio, A/V sync, dropped
   frames, latency, CPU/thermal.
4. Stop the mirror, reconnect, and confirm the surface returns Home (the
   supervisor requests `AppHomeScreen`; check no black screen remains).

## R2.5 — audio isolation and always-fit video

1. Play a known tone through the exact `media_mixer` route, then through
   `default`/`main_mixer`/`hw:0,2`; record negotiated caps and audibility.
2. Replay captured AAC-ELD frames through `airplay-audio --sink pcm` and check
   PCM rate/channels/duration/signal; then `--sink alsa` and listen.
3. Start a real mirror with sound; test silence-to-sound, flush, drift and
   reconnect.
4. Confirm surface 4020 is 1920x720, the content is letterboxed (not stretched),
   and portrait<->landscape rotation restarts the display child (`iwm_request_fg`
   retries; proxy replays from the changed SPS) without leaving the old size or
   stealing focus. The 2026-12-16 session saw landscape stall before this fix.
5. Record CPU/thermal/frame-drop budgets before accepting the always-fit path.

## R3 — policy and lifecycle

- Actual runtime behavior has no AirPlay Park gate (owner order 2026-12-16):
  the page has no Park/policy controls and `/status` keeps the legacy
  compatibility fields without blocking video; manager Start skips the fresh
  Park check for `airplay`/`airplay-owner-override` only. Safe use remains
  parked and off-road only: do not enable or use AirPlay while driving.
- Verify `AppHomeScreen` returns after Stop/disconnect and never leaves a black
  screen; check Steering-wheel Home, standby/display-off and camera activation
  do not leave a wedged surface.
- Ignition cycle and service restart; long-session soak.

## R4 — fixes and re-run

Record every gap in `TODO.md`, fix on a follow-up branch, re-run R0–R3 and
update `STATUS.md`. The WIP checkpoint was merged into `main`/`origin/main`
by owner decision and remains WIP pending car re-test; follow-up R4 work and
this structured round remain open/car-pending, with no automatic merge or
finished-release claim.

## Stop conditions

- Any weston or ivi-window-manager crash/wedge.
- Missing `mfxdecode`/`mfxsink`/`avdec_aac` or unexpected GLIBC/SMACK failure.
- The service cannot be restored; keep the USB restore tree.
- Anything requires interacting with the vehicle while moving.
