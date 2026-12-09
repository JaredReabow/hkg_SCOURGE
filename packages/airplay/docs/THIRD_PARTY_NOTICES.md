# Third-party notices — AirPlay package

The AirPlay receiver links or fetches the following third-party components.
Nothing in this file is OEM material. Source is fetched at build time into the
gitignored `third_party/` tree and is never committed here.

## `rust-airplay`

- Repository: <https://github.com/rust-airplay/rust-airplay>
- Pinned revision: `e14c9ddac9266d8d995eab57e88975e8790be6f3`
- Licence: GPL-3.0-or-later
- Use: AirPlay discovery, pairing, FairPlay, RTSP, mirror/HLS framing and the
  renderer boundary.

The crate's own `THIRD_PARTY_NOTICES.md` records that its FairPlay framing,
PlayFair tables and transforms are translations of UxPlay/PlayFair sources
(GPL-3.0 and LGPL-2.1-or-later as recorded there). Those notices travel with
the fetched crate. A copy of the upstream GPL text is included in the USB
payload when the vendored tree is present.

SCOURGE is AGPL-3.0-only; the combined work is distributed under AGPL-3.0 with
the upstream notices and source availability preserved.

## Vendor runtime libraries

The small `airplay-helper` is our own C source. At runtime it links the
head unit's existing `libc`, `libdns_sd`, `libivi-window-manager-api` and
`libwayland-client`. Those libraries are not redistributed in this repository
or in the USB payload; they remain part of the owner's firmware. The Rust
daemon launches the vendor `gst-launch-1.0` and its `mfxdecode`, `mfxsink`,
`aacparse`, `avdec_aac` and `alsasink` elements; those are firmware components,
not shipped here.

## Test-only sender

The branch uses `tvpipe` as an optional test sender. It is fetched and used
only on the builder/test host and is never installed on the head unit. Its
licence is Apache-2.0 with an LGPL FairPlay component; see the upstream
repository for the exact notices.
