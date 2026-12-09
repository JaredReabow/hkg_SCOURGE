# AirPlay validation status

Updated: 2026-12-09. Branch: `airplay/wip-m1-m3` (WIP checkpoint, not merged
to `main`; not car-validated).

Evidence levels: **offline** (unit/build checks), **host** (builder-side run),
**VM** (vendor kernel/rootfs harness), **car** (parked vehicle). A blank car
cell means not run, not "pass".

| Area | Offline | Host | VM | Car | Notes |
|---|---|---|---|---|---|
| Rust unit tests | PASS (28) | — | — | — | config/variant first start, identity, park gate, renderer gate, exact ELD marker, always-fit video args, LOAS/ADTS, HTTP/Host, mDNS readiness, pipeline writer |
| Schema-2 plan | PASS (both variants, manager 0.8.0) | — | — | — | Phase 1B `scourge-pkg plan`; 11 files normal / 12 owner; owner has hard/H1 `airplay-owner-override`; no apply/rollback |
| `/service` runtime control | PASS (manager core/route tests) | — | — | — | receipt-authoritative exact unit; `approve:true`; Start Park/verify; Stop receipt/guard/systemd; bounded deadline; no car |
| Removal safety | PASS (manager core/fault/VM tests) | — | — | — | running declared unit refuses 409; file-only stop; journaled wants sweep; state record lifecycle; no car |
| Manager test counts | PASS (235 core, 26 scourged, 24 harness) | — | — | — | full VM suite 733 tests with the reviewed 4F+2E environment-dependent baseline |
| Static-musl link | PASS | — | — | — | no `PT_INTERP`, no `DT_NEEDED`; 8.91 MB |
| Vendor rootfs inventory | PASS | — | — | — | GStreamer 1.8.3, mfx 1.3.3, libdns_sd, libivi, asound.conf |
| Vendor AAC-LC decode | PASS (manual) | — | — | — | manual `aacparse ! avdec_aac` under the vendor loader; not yet an in-repo test |
| Helper build | PASS | — | — | — | dynamic, GLIBC <= 2.25 gate |
| Helper mDNS registration | PASS (readiness handshake) | — | — | — | fake helper ready/exit tests; helper now waits for both registration callbacks before writing ready |
| Helper ivi foreground | — | — | — | — | needs weston/ivi |
| Rust HTTP status/policy | PASS | PASS | — | — | ephemeral-port test + host smoke |
| Receiver bind/serve/idle | — | PASS | — | — | 127.0.0.1 smoke, SIGTERM clean |
| LOAS AAC-ELD frame | PASS (structure) | — | — | — | needs a real ELD frame from the host/car |
| `mfxdecode ! mfxsink` | — | — | — | PASS (car-observed) | mirror visible on surface 4020 after display wake; formal R1 round pending |
| iPhone discovery/pairing | — | — | — | — | host spike planned |
| iPhone mirror video | — | — | — | PASS (car-observed) | >2600 frames, 0 steady drops; owner observation, not the full structured round |
| Audio through media_mixer | — | — | — | FAIL (silent) | helper accepted frames but no audible audio; ALSA/decoder isolation pending |
| Park gate with Battery status | PASS (unit) | — | — | — | not car-validated |
| Installer/restore | PASS (host sandbox, manual) | — | — | — | `tests/test_installer.sh` incl. tampered-manifest refusal and effective config; VM pending |
| M3 tile/overlay patcher | PASS | — | — | — | stock/Hello/battery/wifi variants + vendor qmllint; base hash/marker guard; install/restore sandbox PASS |
| Compose order | PASS | — | — | — | AirPlay after Wifi1b/migrate; `packages/common/test_combo.py` |
| HTTP policy trust | PASS | — | — | — | loopback-only bind + loopback Host check; local API is root-equivalent |
| M3 tile/overlay runtime | — | — | — | — | car-pending |
| Schema-2 package scaffold | PASS (23) | — | — | — | draft manifests, two variants, build/sign scripts, unsigned smoke bundles |
| Networking tab host | PASS (Qt 6 offscreen, 10) | — | — | — | curated allowlist, installed-package filtering, fail-closed manager states |
| Packaged AirPlay page | PASS (Qt 6 offscreen, 15) | — | — | — | 1280/630 and 1920/630 render, Start/Stop `approve:true` bodies, Stop-wait/`goHome`, unknown honesty, AdapterTileDelegate/AdapterPageHost contract; not vendor Qt 5 |
| ALAC/audio-only AirPlay | PASS (not advertised) | — | — | — | `cn=3` via pinned vendored patch; explicitly out of scope |
| HLS non-DRM | — | — | — | — | code path enabled by config; unvalidated |

## Known evidence limits

- The host has no Intel MFX, no vendor ivi socket and no vehicle audio, so the
  host can only prove build, protocol, HTTP and framing behavior.
- The VM harness may prove the installer/service/mDNS/ALSA path, but not the
  hardware decoder or the real phone.
- The car rows above are the owner’s informal observations on the parked bench,
  not the structured R1–R4 round; the audio failure is recorded as a failure,
  not a pass.
