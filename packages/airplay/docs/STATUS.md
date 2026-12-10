# AirPlay validation status

Updated: 2026-12-10. Branch: `airplay/wip-m1-m3` (WIP checkpoint, not merged
to `main`; not car-validated).

Evidence levels: **offline** (unit/build checks), **host** (builder-side run),
**VM** (vendor kernel/rootfs harness), **car** (parked vehicle). A blank car
cell means not run, not "pass".

| Area | Offline | Host | VM | Car | Notes |
|---|---|---|---|---|---|
| Rust unit tests | PASS (28) | — | — | — | config/variant first start, identity, park gate, renderer gate, exact ELD marker, always-fit video args, LOAS/ADTS, HTTP/Host, mDNS readiness, pipeline writer |
| Schema-2 plan | PASS (14 plan-evidence checks; both variants, manager 0.9.0) | — | — | — | Phase 1B `scourge-pkg plan`; 11 files normal / 12 owner; owner has hard/H1 `airplay-owner-override`; plan evidence only, lifecycle row covers offline apply/remove |
| `/service` runtime control | PASS (manager core/route tests) | — | — | — | receipt-authoritative exact unit; `approve:true`; Start Park/verify; Stop receipt/guard/systemd; bounded deadline; no car |
| Removal safety | PASS (manager core/fault/VM tests) | — | — | — | running declared unit refuses 409; file-only stop; journaled wants sweep; state record lifecycle; no car |
| Manager test counts | PASS (manager 0.9.0; 337 core, 31 scourged, 24 harness) | — | — | — | targeted manager core/route/removal tests plus the Python harness |
| Full VM suite | — | PASS (gate; 774, known 4F+2E) | — | — | host-run `tools/vm` unittest discovery; the 4 failures + 2 errors match the reviewed `scripts/known_test_failures.txt`, 88 skipped (environment-dependent); not a clean pass and not a car run |
| Static-musl link | PASS | — | — | — | no `PT_INTERP`, no `DT_NEEDED`; 8.91 MB |
| Vendor rootfs inventory | PASS | — | — | — | GStreamer 1.8.3, mfx 1.3.3, libdns_sd, libivi, asound.conf |
| Vendor AAC-LC decode | PASS (manual) | — | — | — | manual `aacparse ! avdec_aac` under the vendor loader; not yet an in-repo test |
| Helper build | PASS | — | — | — | dynamic, GLIBC <= 2.25 gate |
| Helper mDNS registration | PASS (readiness handshake) | — | — | — | fake helper ready/exit tests; helper now waits for both registration callbacks before writing ready |
| Helper ivi foreground | — | — | — | — | needs weston/ivi |
| Rust HTTP status/policy | PASS | PASS | — | — | ephemeral-port test + host smoke |
| Receiver bind/serve/idle | — | PASS | — | — | 127.0.0.1 smoke, SIGTERM clean |
| LOAS AAC-ELD frame | PASS (structure) | — | — | — | structural only; P5a parses host dumps, but a real ELD frame is still needed for P5b |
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
| Networking tab host | PASS (Qt 6 offscreen, 24 QML / 23 fixtures) | — | — | — | registry consumer (`/ui/contributions?host=network`); 22 test functions plus init/cleanup, 23 fixture documents validated; not vendor Qt 5 |
| Packaged AirPlay page | PASS (Qt 6 offscreen, 15) | — | — | — | 1280/630 and 1920/630 render, Start/Stop `approve:true` bodies, Stop-wait/`goHome`, unknown honesty, AdapterTileDelegate/AdapterPageHost contract; not vendor Qt 5 |
| Adapter host contract | PASS (Qt 6 offscreen, 15) | — | — | — | fixture registry; subtitle/glyph preservation, manifest-owned `qml_generation`, page host/close and adapter-owned tile geometry; not vendor Qt 5 |
| Real manager registry | PASS (1 test / 6 QML; temp FS) | — | — | — | `tools/vm` real-registry gate: 3 tiles incl. `airplay`; subtitle, generation and driving-close assertions over the real packaged QML bytes; not the car |
| Package lifecycle | PASS (3; temp FS) | — | — | — | real bundles apply/remove, default Off, owner H1 and rollback in a throwaway FS with fake systemctl; manager does not create/record declared data dirs; no car apply/rollback |
| Audio isolation parser (P5a) | PASS (15) | — | — | — | strict u32-LE dump walk, exact marker exclusion, truncation/size rejects; synthetic fixtures only |
| P5b decode/ALSA | — | — | — | — | blocked on an owned ELD capture and vendor VM audio; the decode/alsa hooks report blocked, never pass from the host |
| ALAC/audio-only AirPlay | PASS (not advertised) | — | — | — | `cn=3` via pinned vendored patch; explicitly out of scope |
| HLS non-DRM | — | — | — | — | code path enabled by config; unvalidated |

## Known evidence limits

- The host has no Intel MFX, no vendor ivi socket and no vehicle audio, so the
  host can only prove build, protocol, HTTP and framing behavior.
- The VM harness may prove the installer/service/mDNS/ALSA path, but not the
  hardware decoder or the real phone.
- The full `tools/vm` suite is 774 tests with the reviewed 4F+2E
  (environment-dependent, 88 skipped), not a clean pass and not a car run.
- The adapter and real-registry rows are Qt 6 offscreen evidence; the
  lifecycle row is temp-FS evidence. Neither is vendor Qt 5 or the car; the
  table's car column remains the only car evidence.
- The car rows above are the owner’s informal observations on the parked bench,
  not the structured R1–R4 round; the audio failure is recorded as a failure,
  not a pass.
