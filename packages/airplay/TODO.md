# AirPlay TODO

The branch is local-only. Nothing here is a claim that the feature works on the
car. Car-blocked items are the P0 list for the structured validation round.

## P0 — car / real-device validation (blocked)

- [ ] Host spike: iPhone discovers `IONIQ5 AirPlay`, pair (no PIN), mirror.
- [ ] Replay captured AAC-ELD frames through the vendor raw `appsrc` path to
      PCM (`--sink pcm`) and then through the exact ALSA route. If PCM is good
      and the tone is silent, investigate AudioManager/source focus before the
      decoder. `fakesink` and AAC-LC success are not enough.
- [ ] Always-fit video: confirm the `videoscale add-borders=true` path keeps the
      hardware buffer path and creates a 1920x720 surface 4020; measure CPU and
      rotation/reconfiguration behaviour.
- [ ] `iwm_request_fg(1, 4020)` brings the surface forward; `home` returns.
- [ ] `_airplay._tcp`/`_raop._tcp` via the vendor mdnsd are visible to an
      iPhone; CarPlay's 7000 record remains intact.
- [ ] Confirm AP/client firewall permits TCP 7100 and UDP 5353 (and multicast
      output); add package-owned rules only if the stock/WiFi rules block it.
- [ ] Audio through `media_mixer` (or `default`); establish volume/sync. Current
      helper path is silent; see the PCM/tone isolation above.
- [ ] Park gate reads a trusted vehicle state; fail-closed. The normal package
      has no override; the owner-override package exposes `always` only after
      the platform Park contract is defined.
- [ ] Reconnect, long session, ignition cycle, Home/standby/camera.
- [ ] Latency, CPU, dropped frames, thermal.
- [ ] Restore after a firmware update; `/rw_data` preservation.
- [ ] Package tile/page Start/Stop, default Off after reboot, and Home-key
      behavior on the real QML base.
- [ ] Schema-2 manager apply/rollback of these bundles; manager 0.9.0 already
      provides plan/install/remove and receipt-authoritative `/service`
      Start/Stop, offline-tested only.

## P1 — offline / harness work

- [x] Pin `rust-airplay` and vendor the crate tree.
- [x] Static-musl receiver build and link gate.
- [x] Vendor dynamic helper build and GLIBC 2.25 gate.
- [x] Park gate unit tests.
- [x] LOAS/ADTS unit vectors and vendor AAC-LC decode.
- [x] HTTP status/policy endpoint and host smoke.
- [x] Host installer/restore sandbox, including manifest-tamper refusal, effective-config reporting, and the QML tile/overlay patch.
- [x] `qmllint` against the vendor Qt 5.4 build over stock/Hello/Battery/WiFi
      Advanced variants and the AirPlay QML.
- [x] Schema-2 package scaffold, two variants, build/sign and 23 offline checks.
- [x] Manager 0.9.0 receipt-authoritative `/service` Start/Stop, removal
      safety/wants/state (offline manager tests).
- [x] Networking tab host prototype (10 Qt 6 offscreen checks).
- [x] Packaged AirPlay page/adapter/control Qt 6 offscreen suite (15 checks).
- [ ] VM installer/restore scenario, including the schema-2 package apply/remove.
- [ ] Vendor mdnsd registration test in the VM (if multicast is available).
- [x] Package manifest/SPDX/OEM/refs/ignore gates.
- [x] Restore manifest gate and writable-root ordering; tampered-manifest test.
- [x] Composer order after Wifi1b/migrate; combo regression test.
- [x] Park gate in flush/resume; focus retry after mfxsink surface creation.
- [x] mDNS readiness handshake, helper-exit status, default fallback off.
- [x] QML stock-hash/known-marker guard; UI refresh and headless removal.
- [x] Loopback-only HTTP bind + loopback Host check; config mode 0600.
- [ ] Test sender (`tvpipe`) e2e harness; pin as test-only.
- [ ] Independent DeepSeek V4.1 Flash-Max review at each checkpoint.
- [x] Rename `docs/22-airplay.md` to `docs/27-airplay.md` and update links.
- [ ] Rebase/cherry-pick onto `package-platform/exec` after Phase 1/3.
- [ ] Replace the draft `data.seed`/manifest field names with the final schema-2
      contract; do not ship a schema-1 bridge.

## P2 — M3 extension

- [ ] Non-DRM HLS + AAC-LC/H.265 end-to-end.
- [x] AirPlay status tile/overlay QML and install-time base handling.
- [x] Policy warning modal / always-while-driving status.
- [ ] Tile/overlay runtime behavior on the real QML base (car).
- [ ] Docs/status matrix updated with the car results.

## Explicitly out of scope

- DRM/FairPlay Streaming video.
- A second Wi-Fi AP implementation; use the WiFi package or the OEM network.
- Replacing AppProjection/CarPlay or driving the OEM `libAirPlay`.
- Merging this branch to `main` before the car round and reviews.
