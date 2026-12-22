# AirPlay TODO

The feature branch was merged into `main`/`origin/main` as WIP. Nothing here
is a claim that the feature works on the car; it is not car-validated.
Car-blocked items are the P0 list for the structured validation round. The
legacy USB route is deprecated for new installs; see
`docs/38-installation-and-migration.md` and retain the legacy restore path.

## P0 — car / real-device validation (blocked)

- [ ] Host spike: iPhone discovers `IONIQ5 AirPlay`, pair (no PIN), mirror.
- [ ] Replay captured AAC-ELD frames through the vendor raw `appsrc` path to
      PCM (`--sink pcm`) and then through the exact ALSA route. If PCM is good
      and the tone is silent, investigate AudioManager/source focus before the
      decoder. `fakesink` and AAC-LC success are not enough. **P5b is blocked on
      an owned ELD capture and vendor VM audio.**
- [ ] Always-fit video: confirm the `videoscale add-borders=true` path keeps the
      hardware buffer path and creates a 1920x720 surface 4020; measure CPU and
      rotation/reconfiguration behaviour.
- [ ] Car re-test the 2026-12-16 foreground/home fixes: `iwm_request_fg(-1,
      4020)` raises surface 4020 (display indexes 0..4 did not); `home` uses
      app_id `AppHomeScreen` (not `11`) and restores Home after stop.
- [ ] `_airplay._tcp`/`_raop._tcp` via the vendor mdnsd are visible to an
      iPhone; CarPlay's 7000 record remains intact.
- [ ] Confirm AP/client firewall permits TCP 7100 and UDP 5353 (and multicast
      output); `airplay-firewall.sh` now owns exact TCP/UDP 7100-7102 rules on
      `wlan0` only while the normal unit is started and removes them on stop;
      car verification remains pending.
- [ ] Car re-test audio with `-vsync no` (`alsasink sync=false`); the
      2026-12-16 session opened the `media_mixer`/PCM2 dmix path and heard no
      audio. Confirm audibility of a direct `alsasink device=media_mixer` tone
      and of a real AAC-ELD mirror; see `docs/CAR-SESSION-20261216.md`.
- [x] Park gating removed in actual runtime behavior by owner order
      (2026-12-16): `video_policy=always`, `allow_policy_override=true`, page
      has no Park/policy controls, manager `/service` Start skips the Park
      check for `airplay`/`airplay-owner-override` only (other Starts remain
      Park-gated). Legacy Rust owner-override plumbing remains historical.
      This is not permission for in-motion use: safe use stays parked/off-road
      only; never enable or use AirPlay while driving.
- [ ] Reconnect, long session, ignition cycle, Home/standby/camera.
- [ ] Latency, CPU, dropped frames, thermal.
- [ ] Restore after a firmware update; `/rw_data` preservation.
- [ ] Car re-test the 2026-12-16 foreground, return-Home, rotation and audio fixes and
      CarPlay coexistence while Off/On; the session verified the rightmost tab,
      one On/Off manager `/service` control, default Off, exact firewall rules
      and clean stop/removal. The 0.9.0 CLI remove quirk (`systemctl is-active`
      returns `unknown` on systemd 225 for an inactive static unit) is handled
      in the current manager's Stop/removal down predicate; Start stays strict
      and all probes are bounded.
- [x] Offline stop/media-evidence hardening (2026-12-22): Stop requires
      positive Off/stopped evidence or a 20 s timeout (XHR status 0/network
      errors and `ok:false` are not confirmation); Streaming requires media
      progress; supervisor reports video evidence only from fresh RTP media on
      the current connection, drops non-RTP datagrams and closes on
      stall/disconnect; audio remains honestly unasserted.
- [x] Car (2026-12-16 bench): manager 0.9.0 applied the normal package,
      stayed default Off, started/stopped through `/service`, opened only
      TCP/UDP 7100-7102 on `wlan0`, and removed cleanly via the factory CLI.
      Portrait video worked after manual `iwm_request_fg(-1, 4020)`. Still
      pending: owner apply/rollback, reboot behavior, rotation and audio fixes and
      structured validation.
- [ ] Owner-override car classification: the platform emits the offline hard/H1
      warning, but the car-specific classification and consent path remain
      unvalidated.

## P1 — offline / harness work

- [x] Pin `rust-airplay` and vendor the crate tree.
- [x] Static-musl receiver build and link gate.
- [x] Vendor dynamic helper build and GLIBC 2.25 gate.
- [x] Park gate unit tests (legacy plumbing retained for the owner/legacy
      lane; Park gating removed from the main AirPlay path 2026-12-16).
- [x] LOAS/ADTS unit vectors and vendor AAC-LC decode.
- [x] HTTP status/policy endpoint and host smoke.
- [x] Host installer/restore sandbox, including manifest-tamper refusal, effective-config reporting, and the QML tile/overlay patch.
- [x] `qmllint` against the vendor Qt 5.4 build over stock/Hello/Battery/WiFi
      Advanced variants and the AirPlay QML.
- [x] Schema-2 package scaffold, two variants, build/sign and 23 offline checks.
- [x] Pinned UxPlay 1.73.7 build script (`build_uxplay.sh`): Ubuntu 16.04
      container, static OpenSSL/libplist, vendor GStreamer, GLIBC <= 2.25 and
      rootfs DT_NEEDED gates; notices/source availability recorded.
- [x] AirPlay supervisor (`airplay-supervisor`) host smoke: loopback status,
      status mirror, clean SIGTERM/no children; Rust unit tests added for RTP
      SPS/marker parsing, rotation and replay state and UxPlay/display args.
- [x] Main package Networking tab provider (`ui.tiles: []`, `embedded` page)
      and owner-override standalone tile preserved.
- [x] Chroot + `tvpipe` protocol session with UxPlay (30.3 fps, 131 decoded
      720p frames) and `-vrtp` loopback forwarding (280 decodable frames).
- [x] Manager 0.9.0 receipt-authoritative `/service` Start/Stop, removal
      safety/wants/state (offline manager tests: 345 core, 33 scourged,
      24 harness).
- [x] Networking curated fixed-catalog host: 15 QML cases over fixture
      providers; catalog maps `airplay` to `../airplay/Page.qml` and sets
      `embedded`/geometry. Main package manifest has `ui.tiles: []`; packaged
      page/owner tile suite covers the real QML (offline Qt 6; not vendor Qt 5).
- [x] Packaged AirPlay page/owner tile/control Qt 6 offscreen suite (19 checks).
- [x] Adapter contract: production adapter gate 17 checks; separate adapter
      spike 15 checks. Covers optional metadata override/clearing restoration,
      subtitle/glyph preservation, manifest-owned `qml_generation`, page
      host/close and adapter-owned tile geometry.
- [x] Main real manager-registry adapter gate: 1 Python test / 5 QML cases
      over main's Tweaks/Battery/Reboot packages (temp FS); not an AirPlay
      claim; owner tile markers are checked by `test_scpkg.py`.
- [x] Package lifecycle: real bundles apply/remove, default Off, owner H1 and
      rollback in temp FS (3 tests, fake systemctl).
- [x] Audio isolation parser (P5a): 15 host tests over synthetic dumps.
- [ ] VM installer/restore scenario in a booted VM. (The schema-2 apply/remove
      path is covered offline in temp FS by the 3 lifecycle tests; it is not a
      VM-boot or car run.)
- [ ] Vendor mdnsd registration test in the VM (if multicast is available).
- [x] Package manifest/SPDX/OEM/refs/ignore gates.
- [x] Restore manifest gate and writable-root ordering; tampered-manifest test.
- [x] Composer order after Wifi1b/migrate; combo regression test.
- [x] Legacy Park gate in flush/resume; focus retry after mfxsink surface
      creation. Main AirPlay foreground now uses display index -1 and restores
      `AppHomeScreen`; see `docs/CAR-SESSION-20261216.md`.
- [x] mDNS readiness handshake, helper-exit status, default fallback off.
- [x] QML stock-hash/known-marker guard; UI refresh and headless removal.
- [x] Loopback-only HTTP bind + loopback Host check; config mode 0600.
- [ ] Test sender (`tvpipe`) e2e harness; pin as test-only.
- [ ] Independent DeepSeek V4.1 Flash-Max review at each checkpoint.
- [x] Rename `docs/22-airplay.md` to `docs/27-airplay.md` and update links.
- [x] Rebase/cherry-pick onto `package-platform/exec` after Phase 1/3
      (rebased onto main; branch at `airplay/wip-m1-m3`).
- [ ] Replace the draft `data.seed`/manifest field names with the final schema-2
      contract; do not ship a schema-1 bridge.

## P2 — M3 extension

- [ ] Non-DRM HLS + AAC-LC/H.265 end-to-end.
- [x] AirPlay status tile/overlay QML and install-time base handling.
- [x] Policy warning modal / legacy always-policy status (historical QML;
      superseded by the 2026-12-16 owner order removing the runtime Park gate;
      safe use remains parked/off-road and never while driving).
- [ ] Tile/overlay runtime behavior on the real QML base (car).
- [ ] Docs/status matrix updated with the car results.

## P3 — adapter host (offline complete)

- [x] Adapter preserves tile-authored subtitle/glyph when the entry is empty
      and restores tile values when metadata is cleared (production adapter
      gate 17).
- [x] `qml_generation` is manifest-owned and published through the registry
      (P3b; both bundles at 1, plan evidence regenerated).
- [x] Main real manager-registry gate (P3c; 1 test / 5 QML over
      Tweaks/Battery/Reboot, not AirPlay); AirPlay main page is the Networking
      tab provider and owner tile markers are checked by `test_scpkg.py`.
- [ ] Vendor Qt 5.4 evidence on the real HomeScreen base; all adapter and
      registry runs are Qt 6 offscreen only.
- [ ] Car runtime: tile/page load, Start/Stop, default Off after reboot, Home.

## P4 — package lifecycle (offline complete)

- [x] Real AirPlay bundles apply/remove, default Off, owner H1 and rollback in
      a throwaway FS with fake systemctl (3 tests).
- [ ] Car apply/rollback and reboot behavior; no car claim from the temp-FS
      exercise.

## P5 — audio

- [x] P5a host-side isolation parser: 15 tests over synthetic dumps; exact
      marker handling, truncation/size rejects; decode/alsa hooks report
      `blocked`, never `pass` from the host.
- [ ] P5b decode/ALSA: blocked on an owned ELD capture and vendor VM audio.

## P7 — Networking (offline complete)

- [x] Networking curated fixed-catalog host reads `GET /packages`, intersects installed ids with a
      curated fixed catalog, and loads only `../<catalog-page>/Page.qml`; main
      AirPlay is the `airplay` tab provider, rightmost after SSH (15 QML cases; offline Qt 6).
- [x] Networking docs updated to the registry host.
- [ ] Vendor mDNS/registry behavior on the car (P0).

## P8 — repository decision

- [x] Keep the AirPlay lane in the monorepo for now; re-evaluate on
      release-cadence, public-distribution, external-contributor, licensing,
      CI or size triggers.
- [ ] Owner license decision: AGPL-3.0-only vs AGPL-3.0-or-later for
      first-party AirPlay code.

## Explicitly out of scope

- DRM/FairPlay Streaming video.
- A second Wi-Fi AP implementation; use the WiFi package or the OEM network.
- Replacing AppProjection/CarPlay or driving the OEM `libAirPlay`.
- Merging this branch to `main` before the car round and reviews.
