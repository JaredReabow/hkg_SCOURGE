# AirPlay validation status

Updated: 2026-12-22. Branch: `airplay/wip-m1-m3`, merged into
`main`/`origin/main` as WIP (not car-validated as a finished package).

Evidence levels: **offline** (unit/build checks), **host** (builder-side run),
**VM** (vendor kernel/rootfs harness), **car** (parked vehicle). A blank car
cell means not run, not "pass".

## UxPlay conversion and Networking tab (2026-12-15, WIP)

The main `airplay` bundle now runs UxPlay 1.73.7 (GPL-3.0-or-later) as
`airplay-receiver` under the first-party static-musl `airplay-supervisor`
(`airplay-receiver.service`, default disabled/inactive). The supervisor owns
the loopback `127.0.0.1:8096` `/status` API, UxPlay, and a separate vendor
`gst-launch-1.0` display child fed by `-vrtp` on loopback UDP 5000
(`mfxdecode live-mode=true ! ... ! mfxsink`, fixed 1920x720). Park gating is
removed from AirPlay in actual runtime behavior: the display child runs
regardless of Battery/vehicle state, the page has no Park/policy controls, and
manager `/service` Start skips the Park check for `airplay` and
`airplay-owner-override` only. Safe use remains parked and off-road only;
never enable or use AirPlay while driving. It
reads an optional validated `/rw_data/airplay/pin` (four digits) for legacy-raw
senders such as `tvpipe`. The unit's `airplay-firewall.sh` opens exactly
TCP/UDP 7100-7102 on `wlan0` only while the unit starts and removes those
rules in `ExecStopPost`; the vendor `mdnsd` (UDP 5353) is never touched and is
only ordered after. While Off, no receiver process, listener, firewall rule or
mDNS/WiFi-mode change exists. The package page is the `airplay` provider for
the split Networking tab host (`ui.tiles: []`, no standalone HomeScreen tile),
as the rightmost tab after SSH; the host loads `../airplay/Page.qml` with
`embedded=true` and drives one On/Off control through the manager's `/service`
route. The separate
`airplay-owner-override` bundle keeps the historical Rust receiver and its
standalone tile with the explicit `always` policy. The rust-airplay rows below
describe that historical receiver and remain relevant only to the owner
override/legacy USB lanes.

| Area | Evidence | Notes |
|---|---|---|
| UxPlay 1.73.7 pinned build | Host PASS | `build_uxplay.sh` in pinned Ubuntu 16.04/glibc 2.23 container; GLIBC <= 2.25; static OpenSSL 1.1.1w + libplist 2.3.0; vendor GStreamer 1.8.3 dynamic; vendor `libdns_sd.so` via dlopen, no libdns_sd/libdbus DT_NEEDED; rootfs DT_NEEDED gate passed |
| Supervisor host smoke | Host PASS | ungated display child starts with supervisor; `/status` live, `/health` OK, status mirror removed on SIGTERM with no children left |
| UxPlay chroot smoke | Host PASS | starts with the vendor libs; vendor `mdnsd` registration; `_airplay._tcp` visible |
| UxPlay chroot tvpipe session | Host PASS | 343 appsrc pushes over 11.3 s (30.3 fps); 131 decoded 1280x720 RGB frames; legacy raw pair-verify requires `-pin` |
| UxPlay `-vrtp` forwarding | Host PASS | 2.92 MB / 280 decodable frames; `-vp 'h264parse config-interval=1'` + `-vrtp '! udpsink ...'`; byte-stream caps for the display parser |
| UxPlay desktop-sender PIN | Host PASS | optional `/rw_data/airplay/pin`; the iPhone's pair-setup-then-verify needs no PIN |
| Networking AirPlay tab | Offline PASS (Qt 6 offscreen) | main manifest `ui.tiles: []` and page exposes `embedded`; curated host maps `airplay` to `../airplay/Page.qml` and sets `embedded`/geometry (fixture tests); owner override keeps its standalone tile; not vendor Qt 5 or car |
| Package lifecycle | VM PASS (3) | real bundle apply/remove/default Off/owner H1/rollback with fake systemctl |
| Netpolicy grant | VM PASS (23 Python + 28 Rust) | pinned AirPlay grant is TCP/UDP 7100-7102 with all grant ports required; supervisor has loopback 8096 row; owner override keeps tcp/7100 |
| UxPlay iPhone discovery/pairing | Car observed (informal) | Pi bridge advertised the service; iPhone connected to 7101; legacy pairing; 30 fps `-FPSdata`; `fakesink` only |
| UxPlay display (`mfxsink`) | Car observed (2026-12-16) | portrait video visible after manual `iwm_request_fg(-1, 4020)`; display indexes 0..4 did not raise surface 4020; follow-up foreground/Home/rotation fixes are offline-only pending car re-test |
| UxPlay audio (`media_mixer`) | Car observed silent (FAIL, unasserted) | UxPlay logged AAC-ELD audio start and opened PCM2 dmix; `lge_sv_volume` 255, SSP0/SSP1 on, codec0/media0 route on, but no audible audio; `-vsync no` (`alsasink sync=false`) fix is offline-only pending car re-test; audio remains unasserted |
| UxPlay package apply on car | Car observed (2026-12-16) | manager 0.9.0 applied/started/stopped normal package; default Off, rightmost Networking tab and exact firewall verified; removed via factory CLI (0.9.0 CLI remove hit systemd 225 `is-active=unknown` on inactive static unit) |

| Area | Offline | Host | VM | Car | Notes |
|---|---|---|---|---|---|
| Rust unit tests | PASS (39: 14 lib + 14 receiver + 11 supervisor) | — | — | — | config/variant first start, identity, renderer gate, exact ELD marker, always-fit video args, LOAS/ADTS, HTTP/Host, mDNS readiness, pipeline writer; supervisor RTP SPS/marker, replay/rotation state, fresh-media/stall evidence and UxPlay/display args |
| Schema-2 plan | PASS (14 plan-evidence checks; both variants, manager 0.9.0) | — | — | — | Phase 1B `scourge-pkg plan`; 13 files normal / 12 owner; owner has hard/H1 `airplay-owner-override`; plan evidence only, lifecycle row covers offline apply/remove |
| `/service` runtime control | PASS (manager core/route tests) | — | — | — | receipt-authoritative exact unit; `approve:true`; AirPlay Start exempt from fresh Park check (`airplay`/`airplay-owner-override` only; safe use remains parked/off-road only); Stop receipt/guard/systemd; bounded deadline |
| Removal safety | PASS (manager core/fault/VM tests) | — | — | — | running declared unit refuses 409; file-only stop; journaled wants sweep; state record lifecycle; no car |
| Manager test counts | PASS (manager 0.9.0; 345 core, 33 scourged, 24 harness) | — | — | — | targeted manager core/route/removal tests plus the Python harness |
| Full VM suite | — | PASS (gate; 774, known 4F+2E) | — | — | host-run `tools/vm` unittest discovery; the 4 failures + 2 errors match the reviewed `scripts/known_test_failures.txt`, 88 skipped (environment-dependent); not a clean pass and not a car run |
| Static-musl link | PASS | — | — | — | receiver and supervisor: no `PT_INTERP`, no `DT_NEEDED`; receiver 8,989,352 B, supervisor 3,804,760 B |
| Vendor rootfs inventory | PASS | — | — | — | GStreamer 1.8.3, mfx 1.3.3, libdns_sd, libivi, asound.conf |
| Vendor AAC-LC decode | PASS (manual) | — | — | — | manual `aacparse ! avdec_aac` under the vendor loader; not yet an in-repo test |
| Helper build | PASS | — | — | — | dynamic, GLIBC <= 2.25 gate |
| Helper mDNS registration | PASS (readiness handshake) | — | — | — | fake helper ready/exit tests; helper now waits for both registration callbacks before writing ready |
| Helper ivi foreground | Car manual (2026-12-16) | — | — | — | `iwm_request_fg(-1, 4020)` raised video; `iwm_request_fg(1, 4020)` and 0/2/3/4 did not. Helper source updated to `-1`; car re-test pending |
| Helper home restore | Car manual (2026-12-16) | — | — | — | after stop surface removal left screen black; `iwm_request_fg_with_app_id(1, "AppHomeScreen")` restored Home, `"11"` did not. Supervisor cleanup added offline; car re-test pending |
| Rust HTTP status/policy | PASS | PASS | — | — | ephemeral-port test + host smoke |
| Receiver bind/serve/idle | — | PASS | — | — | 127.0.0.1 smoke, SIGTERM clean |
| LOAS AAC-ELD frame | PASS (structure) | — | — | — | structural only; P5a parses host dumps, but a real ELD frame is still needed for P5b |
| `mfxdecode ! mfxsink` | — | — | — | PASS (car-observed) | portrait mirror visible on surface 4020 with UxPlay lane after manual `iwm_request_fg(-1, 4020)` (2026-12-16); formal R1 round pending |
| iPhone discovery/pairing | — | — | — | — | host spike planned for Rust lane |
| iPhone mirror video | — | — | — | PASS (car-observed) | >2600 frames, 0 steady drops; owner observation, not the full structured round |
| Audio through media_mixer | — | — | — | FAIL (silent) | helper accepted frames but no audible audio; ALSA/decoder isolation pending |
| Park gate with Battery status | REMOVED in actual runtime (owner order 2026-12-16) | — | — | — | AirPlay runtime/display/page and manager Start (`airplay`/`airplay-owner-override` only) no longer gate on Park; `airplay_start_is_not_park_gated` covers manager Start; safe use remains parked/off-road only, never while driving |
| Installer/restore | PASS (host sandbox, manual) | — | — | — | `tests/test_installer.sh` incl. tampered-manifest refusal and effective config; VM pending |
| M3 tile/overlay patcher | PASS | — | — | — | stock/Hello/battery/wifi variants + vendor qmllint; base hash/marker guard; install/restore sandbox PASS (legacy lane) |
| Compose order | PASS | — | — | — | AirPlay after Wifi1b/migrate; `packages/common/test_combo.py` |
| HTTP policy trust | PASS | — | — | — | loopback-only bind + loopback Host check; local API is root-equivalent |
| M3 tile/overlay runtime | — | — | — | — | car-pending |
| Schema-2 package scaffold | PASS (23) | — | — | — | draft manifests, two variants, build/sign scripts, unsigned smoke bundles |
| Networking tab host | PASS (Qt 6 offscreen, 15 QML cases); car-observed (2026-12-16) | — | — | — | fixed reviewed catalog reads `GET /packages`; tests load fixture providers including the `airplay` fixture as `../airplay/Page.qml` (rightmost tab, after SSH) and assert `embedded`/geometry on the WiFi component fixture; car observed rightmost AirPlay tab/default Off; not vendor Qt 5 |
| Packaged AirPlay page | PASS (Qt 6 offscreen, 19) | — | — | — | 1280/630 and 1920/630 render, Start/Stop `approve:true` bodies, Stop-wait/positive-Off/goHome, dead-port and 20 s timeout honesty, `ok:false` rejection, Streaming progress, cold-page cached-mirror regression, owner tile contract; not vendor Qt 5 |
| Adapter host contract | PASS (Qt 6 offscreen, production 17; spike 15) | — | — | — | production gate covers optional metadata overrides and clearing restoration, subtitle/glyph preservation, manifest-owned `qml_generation`, page host/close and adapter-owned tile geometry; not vendor Qt 5 |
| Real manager registry | PASS (1 test / 5 QML; temp FS) | — | — | — | covers main's Tweaks/Battery/Reboot packages, not AirPlay; AirPlay main page is a Networking tab provider and the owner tile markers are checked by `test_scpkg.py`; not the car |
| Package lifecycle | PASS (3; temp FS) | — | — | — | real bundles apply/remove, default Off, owner H1 and rollback in a throwaway FS with fake systemctl; manager does not create/record declared data dirs; no car apply/rollback |
| Audio isolation parser (P5a) | PASS (15) | — | — | — | strict u32-LE dump walk, exact marker exclusion, truncation/size rejects; synthetic fixtures only |
| P5b decode/ALSA | — | — | — | — | blocked on an owned ELD capture and vendor VM audio; the decode/alsa hooks report blocked, never pass from the host |
| ALAC/audio-only AirPlay | PASS (not advertised) | — | — | — | owner-override Rust receiver: `cn=3` via pinned vendored patch; explicitly out of scope |
| HLS non-DRM | — | — | — | — | code path enabled by config; unvalidated |

## 2026-12-16 parked-car bench notes

The normal package was exercised with manager 0.9.0 and networking 0.1.5,
then removed before shutdown. The full findings, cleanup details and the
follow-up fix list are in `CAR-SESSION-20261216.md`. Follow-up fixes in this
tree (helper `fg -1`/`home AppHomeScreen`, display-only-while-connected
supervisor lifecycle, return-Home cleanup, RTP proxy/SPS-change rotation
restart with replay, `-vsync no`, real RTP marker video frame count and
removal of the fake audio-frame denominator) are offline-validated only;
rotation recovery, audible audio, CarPlay coexistence and a fresh car round
remain pending. Evidence from the session is kept local-only outside the repo.

## 2026-12-22 offline stop/media-evidence fixes

Stop no longer treats XHR status 0/network errors as confirmation; it waits for
explicit Off/stopped evidence or times out honestly at 20 s, and rejects
`ok:false` status documents. Streaming requires media progress. The supervisor
reports video evidence only from fresh RTP media on the current connection,
drops non-RTP datagrams and closes on stall/disconnect; audio remains honestly
unasserted. These fixes are offline/Qt-tested only and need a car re-test.

## Known evidence limits

- The host has no Intel MFX, no vendor ivi socket and no vehicle audio, so the
  host can only prove build, protocol, HTTP and framing behavior.
- The VM harness may prove the installer/service/mDNS/ALSA path, but not the
  hardware decoder or the real phone.
- The full `tools/vm` suite is 774 tests with the reviewed 4F+2E
  (environment-dependent, 88 skipped), not a clean pass and not a car run.
- The adapter, Networking host and packaged-page rows are Qt 6 offscreen
  evidence; the lifecycle row is temp-FS evidence. The real-registry test
  covers the main Tweaks/Battery/Reboot packages rather than AirPlay. None of
  this is vendor Qt 5 or the car; the table's car column remains the only car
  evidence.
- The car rows above are the owner’s informal observations on the parked bench,
  not the structured R1–R4 round; the audio failure is recorded as a failure
  and remains unasserted, not a pass.
- The legacy USB route is deprecated for new installs; use the manager-first
  flow in `docs/38-installation-and-migration.md` and retain the legacy restore
  path for existing installs.
