# Third-party notices — AirPlay package

The AirPlay package contains or fetches the following third-party
components. Nothing in this file is OEM material. Source archives are
fetched at build time into the gitignored `third_party/` tree and are never
committed here.

## `UxPlay` — main receiver (GPL-3.0-or-later)

- Repository: <https://github.com/FDH2/UxPlay>
- Version: `1.73.7` (tag `v1.73.7`, commit
  `df67c212a433cf6dda3676dd40c097900d24e645`)
- Pinned source archive:
  <https://github.com/FDH2/UxPlay/archive/refs/tags/v1.73.7.tar.gz>
  (sha256
  `65feb8732de666a7161a9e562aa603a7f5fe0ebb890c2a30c5e1a9c85c76309f`)
- Licence: GPL-3.0-or-later, with LGPL-2.1-or-later portions inherited
  from AirPlayServer/RPiPlay and PlayFair; see the source headers and
  `LICENSE` in the archive.
- Use: AirPlay mirroring receiver in the main `airplay` bundle, installed as
  `/app/share/scourge/packages/airplay/bin/airplay-receiver`.
- Build and source availability: `packages/airplay/scripts/build_uxplay.sh`
  fetches this exact archive, applies
  `packages/airplay/patches/0002-uxplay-1.73.7-vendor-build.patch`, and
  compiles it inside the pinned Ubuntu 16.04 (glibc 2.23) builder image.
  The exact upstream archive, that patch, and the build recipe in this
  repository are the complete corresponding source for the built binary.
  The full GPL-3.0 text travels in the payload as `uxplay-LICENSE.txt`.

## `rust-airplay` — owner-override receiver

- Repository: <https://github.com/rust-airplay/rust-airplay>
- Pinned revision: `e14c9ddac9266d8d995eab57e88975e8790be6f3`
- Licence: GPL-3.0-or-later
- Use: AirPlay discovery, pairing, FairPlay, RTSP, mirror/HLS framing and the
  renderer boundary in the historical `airplay-owner-override` bundle.

The crate's own `THIRD_PARTY_NOTICES.md` records that its FairPlay framing,
PlayFair tables and transforms are translations of UxPlay/PlayFair sources
(GPL-3.0 and LGPL-2.1-or-later as recorded there). Those notices travel with
the fetched crate. A copy of the upstream GPL text is included in the USB
payload when the vendored tree is present.

## `OpenSSL` 1.1.1w — statically linked into UxPlay

- Repository: <https://github.com/openssl/openssl>
- Version: `1.1.1w`
- Pinned source archive:
  <https://github.com/openssl/openssl/releases/download/OpenSSL_1_1_1w/openssl-1.1.1w.tar.gz>
  (sha256
  `cf3098950cb4d853ad95c0841f1f9c6d3dc102dccfcacd521d93925208b76ac8`)
- Licence: dual OpenSSL License and SSLeay License (see `LICENSE` in the
  archive).
- Use: `libcrypto.a` statically linked into the UxPlay receiver binary by
  `build_uxplay.sh`. No OpenSSL binary is stored in this repository.
- Source availability: `build_uxplay.sh` fetches this exact pinned archive
  and builds `/opt/openssl` inside the builder image. Upstream's `LICENSE`
  file is the complete licence notice; the corresponding source is the
  pinned archive above.

## `libplist` 2.3.0 — statically linked into UxPlay

- Repository: <https://github.com/libimobiledevice/libplist>
- Version: `2.3.0`
- Pinned source archive:
  <https://github.com/libimobiledevice/libplist/releases/download/2.3.0/libplist-2.3.0.tar.bz2>
  (sha256
  `4e8580d3f39d3dfa13cefab1a13f39ea85c4b0202e9305c5c8f63818182cac61`)
- Licence: LGPL-2.1-or-later (see `COPYING.LESSER` in the archive).
- Use: static `libplist` linked into the UxPlay receiver binary by
  `build_uxplay.sh`.
- Source availability: `build_uxplay.sh` fetches this exact pinned archive
  and builds `/opt/libplist` inside the builder image. The corresponding
  source is the pinned archive above.

## Build-only tools (not distributed)

- `CMake` 3.16.8 (`cmake-3.16.8-Linux-x86_64.tar.gz`, sha256
  `6b5c856158c16307692ae54ba761cfe30df7b2a131d602e83fda42a572973063`,
  BSD-3-Clause) is fetched into the builder image because Ubuntu 16.04's
  stock CMake is older than UxPlay's 3.13 minimum. It is not linked into or
  shipped with the receiver.
- The pinned `docker.io/library/ubuntu@sha256:1f1a2d56de1d604801a9671f301190704c25d604a416f59e03c04f5c6ffee0d6`
  builder base image supplies GCC 5.4/glibc 2.23 development files, GStreamer
  1.8.3 development headers and the Avahi compat `dns_sd.h` only at build
  time; none of it ships in the bundle.

## Vendor runtime libraries

The small `airplay-helper` is our own C source. At runtime it links the
head unit's existing `libc`, `libdns_sd`, `libivi-window-manager-api` and
`libwayland-client`. The main `airplay-supervisor` launches the UxPlay
receiver (which loads the vendor `libdns_sd.so` via `dlopen`) and the vendor
`gst-launch-1.0` with its `mfxdecode`, `mfxsink`, `aacparse`, `avdec_aac`
and `alsasink` elements; the owner-override Rust daemon launches the same
vendor elements. Those libraries and plugins are firmware components that
remain part of the owner's unit, not shipped here.

SCOURGE is AGPL-3.0-only; the combined work is distributed under AGPL-3.0
with the upstream notices and source availability preserved.

## Test-only sender

The branch uses `tvpipe` as an optional test sender. It is fetched and used
only on the builder/test host and is never installed on the head unit. Its
licence is Apache-2.0 with an LGPL FairPlay component; see the upstream
repository for the exact notices.
