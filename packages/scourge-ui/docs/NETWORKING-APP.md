# Networking app: curated fixed-map host (WIP)

Status: **fixed-map host shipped as the schema-2 `networking` package (current
manifest 0.1.7); offline Qt 6 tests plus partial car observations; not a
generally car-validated release.** The page is installed by `packages/networking`
(0.1.5/0.1.6-era car observations: rightmost AirPlay tab and Pi Netbridge tab
on 2026-12-16); `networking-ssh` 0.1.0 provides the additive SSH tab and
`netbridge` 0.1.4 adds the Pi Netbridge tab. The 0.1.7 AirPlay-tab-order merge
is offline/VM-only pending a car re-test, and vendor Qt 5 behavior on the real
car host remains unproven. This note describes the contract the fixed-map host
uses; dynamic `ui.contributions@1` network pages remain disabled. For the
manager-first installation/migration flow see
`docs/38-installation-and-migration.md`.

## 1. What the app is

`Networking` is a curated tab host for known network providers:

| Tab label | Package id | Loaded page / section |
|---|---|---|
| Status | `wifi` | `scourge-packages/wifi/Page.qml` section 0 |
| Client | `wifi` | `scourge-packages/wifi/Page.qml` section 1 |
| CarPlay AP | `wifi` | `scourge-packages/wifi/Page.qml` section 2 |
| SSH | `wifi` (fallback) | `scourge-packages/wifi/Page.qml` section 3 |
| SSH (preferred) | `networking-ssh` | `scourge-packages/networking-ssh/Page.qml` |
| AirPlay | `airplay` | `scourge-packages/airplay/Page.qml` |
| Pi Netbridge | `netbridge` | `scourge-packages/netbridge/Page.qml` |

AirPlay follows SSH at order 60; Status is the default first tab when the
topology has WiFi sections installed. The Pi Netbridge tab is added by the
`netbridge` package at order 70 after AirPlay; it polls and toggles the
loopback `netbridge-daemon` on port 8097 and disappears when the package is
removed.

The list is intentionally static. The monolithic `wifi` core remains the sole
owner of the radio, firewall, SSH/dropbear daemon and `/rw_data/wifi`; it
provides four top-level tabs (Status, Client, CarPlay AP, SSH) and hides its
own nested tab strip when the host sets `embedded=true` and the catalogued
`currentTab` section. Additive, service-free component packages such as
`networking-ssh` may override one tab while installed using the same fixed
catalog; they own only their page and call the core over loopback. This app
only gives the owner one place to reach them and is **not** a general QML
plugin host: a package cannot add a tab, a URL or a QML path at runtime in
this prototype.

Source files:

- `packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking/Page.qml`
- `packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking-ssh/Page.qml`
- `packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml`
- `packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/networking/Tile.qml`
- `packages/scourge-ui/artifacts/assets/networking/networking_icon_n.png` (99×99 tile icon)

The Networking package is the single Home Screen tile owner for networking;
the wifi provider package registers no tile.

The installed copies are expected at:

- `/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking/Page.qml`
- `/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/networking/Tile.qml`

## 2. Current prototype behaviour

On `open()` the page performs:

```text
GET http://127.0.0.1:8094/packages
```

It uses only the `id` field of each returned row as a set of installed ids.
Every row is ignored except an exact match against the static catalog above.
The manager response never supplies a title, URL, path or QML source.

Outcomes:

- **Manager answers 200 with a valid array** — each catalog entry has an
  ordered list of reviewed package candidates; the first installed candidate
  supplies the tab, in catalog order. This lets additive component packages
  such as `networking-ssh` override a monolithic `wifi` section while it is
  installed, and fall back to `wifi` when removed, without stopping or
  uninstalling the core package. The host re-queries `/packages` on every
  `open()`, so a removal is reconciled on the next open of Networking (it does
  not restart AppHomeScreen or claim instantaneous removal while the page
  remains open). One installed package (`wifi`) may contribute several fixed
  top-level sections; tabs for packages that are not installed are not created
  at all (not disabled, not hidden placeholders).
- **Manager answers 200 with no catalog ids** — the page shows
  `No networking packages installed` and lists the known providers.
- **Connection refused, non-200, malformed JSON, or 6 s timeout** — the page
  shows `Package manager unavailable`, hides all tabs, unloads any provider
  page and offers Retry. It never falls back to a guessed package set.
- **Selected tab disappears after a refresh** — the host closes the loaded
  page, then selects the first remaining tab, or unloads the Loader if none
  remain.

The Loader source is built only by `loaderSource()`:

```qml
"../" + tab.page + "/Page.qml"
```

`tab.page` is one of the reviewed literals in `catalog`; the function rejects
anything containing `/` or `..`. Resolved from the installed Networking page,
this is exactly:

```text
/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/<package>/Page.qml
```

Using a relative path (rather than an absolute `/app/...` string) keeps the
same source valid in the offscreen fixture tree and avoids embedding a second
copy of the install root in the page.

## 3. Provider page contract used by the Loader

A provider `Page.qml` is an `Item` that follows the existing adapter page
contract:

```qml
Item {
    property bool requested: false
    signal goHome()

    function open()  { requested = true }
    function close() { requested = false }
}
```

A provider that exposes multiple top-level sections also implements:

```qml
    property bool embedded: false
    property int currentTab: 0
```

When the catalog entry carries a numeric `section`, the host sets
`embedded=true`, sizes the page to the loader, and sets `currentTab` to that
catalogued section before calling `open()`. Switching between sections of the
same provider reuses the loaded page and only updates `currentTab`; switching
to another provider closes and unloads the previous page. The section value is
a reviewed catalog literal, never manager data.

The host tracks the relative Loader source it requested in `currentSource`
instead of comparing `String(loader.source)` to the catalog path: Qt 5.4
returns a resolved file URL for the Loader's `url` property, so that
comparison could close the page and then re-assign the same source without a
reload or `open()` (leaving a blank pane). Re-selecting the same source reuses
the loaded item and calls `configureItem`/`open`; a stale tracked source or a
null item clears and reassigns `loader.source` so a fresh item really loads.

The host calls `open()` after load and on reopen, calls `close()` before
switching tabs or closing Networking, and connects `goHome` to the host's
`goHome` signal. If a provider only exposes `requested` (legacy bootstrap),
the host sets that property instead. Provider pages remain responsible for
their own service state, polling and parked/driving gates; this host does not
proxy those controls.

## 4. Normative contribution contract: not defined here

This is the **fixed-map fallback host**. It does not define or fork the
package UI-contribution contract. The normative package surface is
`docs/25-package-platform.md` §6; the shared contract is
`docs/26-ui-contributions.md` (schema and validator landed; the Network host
does not consume the registry yet).

Until the Network host consumes `ui.contributions@1`:

- do not add a `ui.tabs` field to a package manifest;
- do not treat `GET /packages` as the contribution registry;
- keep the static catalog in the host as the reviewed fallback;
- keep dynamic package QML disabled until the vendor Qt 5.4 loader spike
  passes, per docs/25 §6.

The shipped `networking` manifest provides `ui.host.network@1` and
`networking-ssh` requires it plus `wifi.radio@1`, but both are served by this
fixed catalog/`GET /packages` path rather than dynamic registry loading. When
the Network host wiring lands, replace the static lookup with the host-owned
`ui.contributions@1` registry (`ui.host.network@1`) and a host-owned fixed
component map. The host still derives the QML path; no manager or package
response may supply a URL or source path.

## 5. Why the allowlist matters

QML is executable code, not a declarative skin. A `Page.qml` can import
modules, open XMLHttpRequests, read local files, spawn other QML and interact
with native context objects. Loading a page chosen from a manager response
would therefore be remote code execution in the HomeScreen UI process — the
same process that draws the vehicle UI and can reach package control
endpoints. Signed bundles and a read-only `/app` do not help if the host itself
opens an arbitrary path.

The specific failure modes the static catalog and derived path prevent:

- **Path traversal** — an id such as `../../evil` or
  `carplay/Page` must not become a URL segment. Ids in the response are
  compared, never concatenated.
- **Absolute-path override** — a row cannot say
  `file:///tmp/x/Page.qml` or `/rw_data/.../Evil.qml`; only the catalog's
  page literal is used.
- **Package shadowing / duplicate ids** — two rows claiming one id cannot
  create two loaders or pick a later path. The installed set is a boolean
  membership test.
- **Symlink or modified page** — the adapter should install pages from the
  signed payload, verify the receipt hash, and refuse a symlinked page. The
  host does not follow a manager-supplied link.
- **Broken or hostile manager** — a manager that is offline, buggy, or
  compromised can at worst hide tabs or fail to advertise a provider. It
  cannot inject QML through `/packages` because no response field reaches the
  Loader source.
- **Silent plugin growth** — adding a provider requires a reviewed catalog
  entry and a reviewed page in the image. The owner can see exactly which
  providers the UI knows about.

The allowlist is therefore a product boundary, not just a validation detail:
it keeps "installed package" from meaning "arbitrary UI code".

## 6. Layout and interaction notes

- Compact header: a 56 px title row, tab bar 56 px, and the provider page
  fills the remaining 472 px at the stock 630 px host height.
- Tabs are sized to their labels (`>=140 px`) and five top-level tabs fit at
  1280 without scrolling.
- In embedded mode the WiFi page hides its own header, tab strip, Exit button
  and wide-screen log console so each section gets the full host area.
- Close returns to the adapter host (`requested = false`); it does not call
  the child page's service controls.
- The page never calls `systemctl`, never starts a service and never writes
  package state. Provider pages own those actions.
- The page fills the adapter overlay (z above the OEM content) and keeps its
  own input shield so touches do not leak to the HomeScreen behind it.

## 7. Tests

`packages/scourge-ui/tests/networking/test_networking_qml.sh` runs a Qt 6
offscreen `qmltestrunner` fixture with stub vendor singletons and a loopback
manager stub (`manager_stub.py`). It has **15 QML cases** (13 test functions +
init/cleanup) and covers:

- AirPlay plus the four `wifi` sections expose five tabs; switching tabs
  closes the old page and opens the new one;
- switching among sections of the same `wifi` provider, closing and reopening
  the host, and a deliberately stale tracked source all open the page (the
  stale case simulates Qt 5.4's resolved-URL mismatch that caused blank panes);
- the `networking-ssh` component overrides the SSH tab while installed and
  falls back to the embedded `wifi` section when absent;
- the `netbridge` plugin adds the Pi Netbridge tab when installed, opens its
  page and removes only its own tab when uninstalled;
- reopening Networking after the component disappears reconciles through a
  fresh `/packages` request (not just a direct response injection);
- an installed-but-uncurated package creates no tab;
- no providers shows the useful empty state;
- a closed manager port shows the unavailable state;
- malformed JSON fails closed rather than becoming "zero packages";
- hostile ids (`../../evil`, `../wifi`, `carplay/Page`) leave the Loader
  source at `../airplay/Page.qml`;
- removing the selected tab reconciles to the remaining tab;
- the tile renders at 306×249 with the 99×99 icon and constrained label.

It does **not** prove vendor Qt 5 behaviour, an installed `/app` layout, a
real manager, or a car install. Those remain VM/car gates.

Run it with:

```sh
sh packages/scourge-ui/tests/networking/test_networking_qml.sh
```

Screenshots are written to `/tmp/opencode/networking-qt/` by default
(`SCOURGE_QT_OUT` overrides the directory).

## 8. Open items / blockers

- **Package ids are reconciled for the owner build.** The catalog maps
  `airplay`, the four sections of the monolithic `wifi` package, the additive
  `networking-ssh` override and the `netbridge` plugin's Pi Netbridge tab; the
  old standalone `carplay`/`ssh` ids are intentionally not mapped because those
  providers are owned by `wifi` on this unit.
- **The package adapter host is present in-tree but not consumed for dynamic
  network pages.** `networking` 0.1.7 ships this page/tile through the adapter
  contract; the production adapter host is Qt 6 offscreen-tested only and
  vendor Qt 5.4/car feedback on this host remains partial. The page is not
  patched into the stock HomeScreen by a legacy patcher.
- **The Network host does not consume `ui.contributions@1` yet.** The
  validator/schema are landed and the Tweaks control side is separate; network
  registry/host wiring remains pending. The current `networking` host uses
  `/packages` plus the static catalog as a fixed-map fallback. When the host
  wiring lands, replace it with the host-owned registry (`ui.host.network@1`);
  do not invent `ui.tabs`.
- **A tab for a deprecated/legacy install is deliberately absent.** Old WiFi
  (`wifi1b`/legacy `wifi`) is not mapped to a tab here; only the post-migration
  `wifi` package is. Legacy QML must not be loaded as an adapter page.
- **Car validation is partial and version-specific.** The 0.1.5/0.1.6-era
  host was observed on the owner car 2026-12-16 (rightmost AirPlay tab, Pi
  Netbridge tab); the current 0.1.7 and `networking-ssh` 0.1.0 remain
  offline/VM-only until a fresh car run. Treat every screen here as
  offline-tested for the current artifacts.
