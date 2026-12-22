# 28 — Daemon network policy (loopback-only)

TARGET: Ioniq 5 Gen5W_L (Linux), firmware 260128 (EU).

**Status: offline-validated + host/VM-validated, car pending.** The planner
rule, the rendered `nft` table, the listener audit and the daemon bind refusal
are covered by Rust unit tests and by the `package-netpolicy` host/VM test.
Nothing here has been exercised on the car's client-mode network yet, and the
vendor systemd cannot express `IPAddressAllow=` (see §6). The schema-2
`networking`/`networking-ssh` packages add no listeners or services; `netbridge`
exposes only loopback `127.0.0.1:8097`. See
`docs/38-installation-and-migration.md` for package installation/migration.

## 1. The rule

A package daemon is reachable from this unit only. The car's client-mode AP
puts a real network under the head unit, so `0.0.0.0` is a security decision,
not a convenience:

- every daemon binds a loopback address; `loopback` is the default scope and
  the answer unless a pinned exception says otherwise;
- the only LAN exceptions are **AirPlay and CarPlay media**;
- the AirPlay supervisor's control/status API (`127.0.0.1:8096`) stays
  loopback-only; the owner-override package keeps the old receiver's API on
  the same loopback port;
- a manifest declaration is a request. It is never the enforcement.

Non-goals: no TLS, no firewall UI, no claim about processes a package spawns
outside its unit (a child that binds its own port is only covered by the audit
in §4).

## 2. The inventory

`scourge-core/src/netpolicy.rs` is the single source of truth. Runtime rules
are rendered from it, not from any manifest, so a package cannot widen the
ruleset by declaring more.

| Owner | Unit | Executable | Proto | Interface | Address | Port | Scope |
|---|---|---|---|---|---|---|---|
| `scourge.manager` | `scourged.service` | `/app/share/scourge/bin/scourged` | tcp | `lo` | `127.0.0.1` | 8094 | loopback |
| `scourge.manager` | `scourge-term.service` | `/app/share/scourge/bin/scourge-term` | tcp | `lo` | `127.0.0.1` | 8095 | loopback |
| `scourge.tweaks` | `tweaks-core.service` | `.../tweaks-core/bin/tweaks-core` | tcp | `lo` | `127.0.0.1` | 8091 | loopback |
| `scourge.reboot` | `reboot-daemon.service` | `.../reboot/bin/reboot_daemon` | tcp | `lo` | `127.0.0.1` | 8092 | loopback |
| `scourge.netbridge` | `netbridge-daemon.service` | `.../netbridge/bin/netbridge_daemon` | tcp | `lo` | `127.0.0.1` | 8097 | loopback |
| `scourge.airplay` | `airplay-receiver.service` | `.../airplay/bin/airplay-supervisor` | tcp | `lo` | `127.0.0.1` | 8096 | loopback |
| `scourge.airplay` | `airplay-receiver.service` | `.../airplay/bin/airplay-receiver` | tcp | `wlan0` | `0.0.0.0` | 7100 | **lan** |
| `scourge.airplay` | `airplay-receiver.service` | `.../airplay/bin/airplay-receiver` | tcp | `wlan0` | `0.0.0.0` | 7101 | **lan** |
| `scourge.airplay` | `airplay-receiver.service` | `.../airplay/bin/airplay-receiver` | tcp | `wlan0` | `0.0.0.0` | 7102 | **lan** |
| `scourge.airplay` | `airplay-receiver.service` | `.../airplay/bin/airplay-receiver` | udp | `wlan0` | `0.0.0.0` | 7100 | **lan** |
| `scourge.airplay` | `airplay-receiver.service` | `.../airplay/bin/airplay-receiver` | udp | `wlan0` | `0.0.0.0` | 7101 | **lan** |
| `scourge.airplay` | `airplay-receiver.service` | `.../airplay/bin/airplay-receiver` | udp | `wlan0` | `0.0.0.0` | 7102 | **lan** |
| `scourge.airplay` | `airplay-owner-override.service` | `.../airplay-owner-override/bin/airplay-receiver` | tcp | `lo` | `127.0.0.1` | 8096 | loopback |
| `scourge.power-telemetry` | `power-telemetryd.service` | `/app/share/scourge/packages/power-telemetry/bin/power-telemetryd` | tcp | `lo` | `127.0.0.1` | 8098 | loopback |
| `scourge.abrp` | `abrp-forwarder.service` | `/app/share/scourge/packages/abrp/bin/abrp-forwarder` | tcp | `lo` | `127.0.0.1` | 8099 | loopback |
| `scourge.airplay` | `airplay-owner-override.service` | `.../airplay-owner-override/bin/airplay-receiver` | tcp | `wlan0` | `0.0.0.0` | 7100 | **lan** |

Every row carries its interface and executable; `GET /netpolicy` returns them
unchanged (`owner`, `unit`, `executable`, `protocol`, `interface`, `address`,
`port`, `scope`, `rationale`), so the pinning above is inspectable on the
unit.

The media grant pins package, unit, executable, protocol, interface and port.
The AP subnet address is assigned at runtime, so the grant's address element is
`0.0.0.0` and the *interface* element is what is pinned. The ruleset confines
the port to that interface; a daemon that binds `0.0.0.0` is still reachable on
`wlan0` only, but the audit reports the wildcard bind as a finding rather than
a clean result (§4).

Platform-owned listeners that pre-date this policy are recorded, never
granted — the platform does not own these units and must not break them:

| Owner | Proto | Interface | Port | Rationale |
|---|---|---|---|---|
| `platform:wifi-ssh` | tcp | `wlan0` | 22 | owner SSH on the CarPlay AP; started and firewalled by the WiFi payload (docs/25 §5) |
| `platform:usb-ssh` | tcp | `usb0` | 22 | USB recovery SSH lane |
| `platform:vendor-mdnsd` | udp | any | 5353 | stock mDNS; CarPlay and AirPlay register through it (docs/27) |
| `platform:vendor-carplay` | tcp | `wlan0` | 7000 | stock CarPlay media listener, OEM-owned and unmodified |

## 3. Manifest declaration and plan-time rejection

Schema 2 adds `services[].listen`. Shape is validated while the manifest is
parsed; authorization happens at plan time.

```json
{
  "unit": "tweaks-core.service",
  "enable": true,
  "start": "try",
  "listen": [
    {"protocol": "tcp", "address": "127.0.0.1", "port": 8091, "scope": "loopback"}
  ]
}
```

Rules:

- `protocol` is `tcp` or `udp`; `address` must be a literal IPv4/IPv6 address
  (no hostnames); `port` is 1–65535; a duplicate `(protocol, address, port)` in
  one manifest is an error.
- `scope` defaults to `loopback` and then requires a loopback address
  (`127.0.0.0/8` or `::1`) and no interface. Declaring `0.0.0.0` with the
  default scope fails the parse and names the package, unit and address.
- `scope: "lan"` requires a non-loopback address and an `interface`. The plan
  then fails unless the declaration matches a pinned grant for that
  `(package, unit)` exactly:

  ```
  plan failed: package demo unit demo.service declares tcp 0.0.0.0:9012
  outside loopback; the docs/28 LAN allowlist grants AirPlay/CarPlay media
  only and this declaration matches none
  ```

- An allowlisted package must declare its grant. A missing declaration is a
  plan failure too: `manifest listen must equal the approved inventory
  exactly`. A second unit in the same package cannot borrow the grant.
- An allowlisted package must also **install the granted executable** at the
  granted path (`files[].destination`). A unit that ships a different binary
  keeps no LAN grant:

  ```
  plan failed: package airplay unit airplay-receiver.service declares tcp
  0.0.0.0:7100 outside loopback but does not install the granted executable
  /app/share/scourge/packages/airplay/bin/airplay-receiver
  ```
- `listen` is schema-2-only: a schema-1 manifest that carries it is rejected.

Declared listeners join the plan's canonical bytes (and therefore consent)
only when a manifest declares at least one, so existing bundles keep the plan
fingerprints they had.

## 4. Runtime enforcement

`scourged` renders `table inet scourge_net` from the inventory and replaces it
atomically with a single `nft -f` invocation at boot and after every commit
(install, remove, job worker). The rendered shape:

```
table inet scourge_net {
  chain input {
    type filter hook input priority 0; policy accept;
    iifname "lo" accept
    iifname "wlan0" tcp dport { 7100, 7101, 7102 } accept  # pinned AirPlay media grant
    iifname != "wlan0" tcp dport { 7100, 7101, 7102 } drop # ...and nowhere else
    iifname "wlan0" udp dport { 7100, 7101, 7102 } accept  # pinned AirPlay media grant
    iifname != "wlan0" udp dport { 7100, 7101, 7102 } drop # ...and nowhere else
    iifname "wlan0" tcp dport 22 accept        # platform exceptions
    iifname "usb0" tcp dport 22 accept
    udp dport 5353 accept
    iifname "wlan0" tcp dport 7000 accept
    iifname != "lo" tcp dport { 8091, 8092, 8094, 8095, 8096, 8097, 8098, 8099 } drop
  }
}
```

The last two drop lines do not depend on any daemon's good behaviour: the ports
this platform keeps private are unreachable from every non-loopback interface
even if a unit binds `0.0.0.0`, and the granted media port is reachable *only*
on `wlan0` even when a daemon binds every interface. `policy accept` keeps the
OEM's own rules in charge of everything else.

After rendering, `scourged` reads `/proc/net/{tcp,tcp6,udp,udp6}` (state `0A`
for TCP, `07` for UDP), resolves each listener's interface from `getifaddrs`
and its owning executable from `/proc/<pid>/fd` + `/proc/<pid>/exe`, then logs
every unexpected one as a `VIOLATION` line in
`/rw_data/scourge/logs/netpolicy.log` (bounded, one-generation rotation). A LAN
media listener is accepted only when all four hold:

1. its address is not a wildcard (`0.0.0.0`/`::` reaches every interface);
2. the address belongs to the approved interface (`wlan0`);
3. the socket inode resolves to a process whose executable is **one of** the
   granted executables for that interface — `airplay`'s UxPlay child holds
   TCP/UDP 7100-7102 on `wlan0`, the owner-override holds `tcp/7100`, and the
   supervisor's status API is loopback-only;
4. the port is not one of the private control-plane ports.

An owner that cannot be resolved is a **violation**, not a pass: the audit would
rather report an unverifiable listener than imply a clean result.

Owner surface:

```
scourge-pkg netpolicy --render      # print the ruleset, touch nothing (exit 0)
scourge-pkg netpolicy               # write the ruleset + report, no nft apply
scourge-pkg netpolicy --apply       # render and apply (root)
scourge-pkg netpolicy --json        # the same document as GET /netpolicy
GET /netpolicy                      # report + derived ok/audit_clean + inventory
```

The exit contract is fail-closed: `0` only when this invocation applied the
ruleset **and** the audit is clean; `2` means audit-only (nothing was applied,
so nothing is promised); `3` means a violation, a missing `nft`, or a failed
`nft -f`. `--apply` therefore exits `3` rather than silently passing when nft
is absent. A failed apply is recorded (`ruleset_applied=false`) and logged; it
never rolls back a committed transaction. `SCOURGE_NFT` overrides the binary
path (an empty value means "no nft"), which is how the tests force the failure
path without touching the host firewall.

## 5. Unit-level bind hardening

Declarations are not enforcement, and neither are unit files alone. In
decreasing strength:

1. **The daemon binds loopback in code.** Both `scourged` and `scourge-term`
   refuse a `--bind` that is not a loopback address at startup, before any
   socket is created (unit tests cover both, including `[::1]`);
   `tweaks-core` and `reboot_daemon` use `INADDR_LOOPBACK` unconditionally and
   expose no address flag; the AirPlay supervisor requires a loopback
   `http_bind` and refuses `POST` without a loopback `Host` header (the
   owner-override receiver does the same).
2. **The units pin the flag.** `scourged.service` and `scourge-term.service`
   pass an explicit `--bind 127.0.0.1:<port>`; the daemon rejects anything
   wider even if the unit is edited.
3. **The `scourge_net` table** (§4) makes the private ports unreachable from
   non-loopback interfaces.
4. **The audit** (§4) records what the first three missed.

`packages/manager/release/systemd/netpolicy.conf.example` is the
`IPAddressAllow=localhost`/`IPAddressDeny=any` drop-in. It is shipped as an
**example and never installed**: see §6.

## 6. The vendor systemd 225 limit

`IPAddressAllow=`/`IPAddressDeny=` need systemd ≥ 235. The Gen5W vendor
systemd is 225 and does not know either key, so installing the drop-in there
would make the unit fail to load — a worse outcome than no unit-level policy.

So the claim is narrowed, not hidden:

- GNS/unit-level address filtering is **not claimed** on this firmware;
- the strongest available runtime checks are the atomic `nft` table plus the
  `/proc` audit;
- `sh /app/share/scourge/scripts/netpolicy_probe.sh` (staged into the V0.7
  overlay at that path) records the evidence: `systemctl --version`, whether a
  transient unit accepts `IPAddressAllow=localhost`
  (`ipaddress-property=PASS|FAIL|UNMEASURED`), `nft --version`, the
  rendered-ruleset syntax check, and an `ss -lntup` snapshot classified
  against the inventory. It changes no firewall rule, no unit file and no
  persistent state. Its writes are exactly four, and no others:
  1. `${TMPDIR:-/tmp}/scourge-netpolicy-ss.txt` — the `ss -lntup` snapshot
     (skipped with `--render-only`);
  2. `$SCOURGE_PROBE_RULESET` — the rendered ruleset, only when that variable
     is set;
  3. a `mktemp` file holding the rendered ruleset for `nft -c`, only when
     `nft` exists and the probe runs as uid 0; removed right after the syntax
     check;
  4. one transient `systemd-run` unit for the `IPAddressAllow` probe, which
     systemd discards on exit.
  It never applies a ruleset: `nft -c` only parses.
  `systemd-version=` and `nft-version=` are informational and never affect the
  status; `nft-present`, `ipaddress-property`, `ruleset-render`,
  `ruleset-syntax` and `listener-audit` are measured; the listener check
  flags a wildcard media bind and a media port on any interface other than
  `wlan0`, not just an unexpected port number. Exit status: `0` every
  measured check passed, `1` a measured check failed, `2` partial — at least
  one measured check could not be measured (e.g. `nft -c` without
  `CAP_NET_ADMIN`, no `wlan0` address to classify a media listener against, or
  a media listener whose owning executable `ss` cannot prove). Install the
  drop-in only after `ipaddress-property=PASS`; it ships at
  `/app/share/scourge/netpolicy/netpolicy.conf.example`.

Residual, stated plainly:

- a package process that binds an unlisted port is caught by the audit, not
  blocked;
- the audit's executable check needs to read another process's
  `/proc/<pid>/exe`; an unprivileged run reports "owner unverified" (a
  violation) and `--apply` already refuses without root;
- the vendor kernel (4.1.27) has no cgroup v2 matcher, so the drop rules are
  port-based rather than cgroup-scoped;
- loopback reachability is unchanged: any local process can still reach
  `127.0.0.1:8094`, by design (this is not an authentication boundary);
- no claim is made about the OEM's own listeners (22, 5353, 7000).

## 7. Verification

**Clean-checkout prerequisite:** generate the gitignored
`config/update_gates.json` from the pinned patch tables before building or
testing the manager: `python3 tools/gen_update_gates.py` (pass
`--stock-tar work/stock-plain.tar.gz` when producing a provisioned release
table). See
[`docs/38-installation-and-migration.md`](38-installation-and-migration.md)
§2.1. These checks are host/VM-only and do not change the car-pending status
above. They are **not guaranteed network-free**: `packages/manager/scripts/test.sh`
uses the pinned toolchain with a separate gitignored `CARGO_HOME`
(`third_party/rust/cargo-home`) and `cargo test --locked` without `--offline`,
so a cold cache can use the network; `packages/manager/scripts/build.sh` also
runs `cargo vendor` when `--fetch` is passed or the vendor tree is missing.
Fetch/prime the toolchain and crates first
(`scripts/00_fetch_rust.sh`, vendor step) before treating a run as offline.

```
sh packages/manager/scripts/test.sh                    # workspace tests
sh packages/manager/scripts/build.sh                   # static-musl binaries
cd tools/vm && python3 -m unittest tests.test_netpolicy -v
python3 scripts/policy_check.py all --range <base>..HEAD
```

Covered by host tests (offline once the pinned Rust toolchain and crate cache
are populated; see the network caveat above): shape validation (IPv4/IPv6,
wildcard, hostname, duplicates),
plan rejection naming the unit and address, the AirPlay grant (media allowed,
control loopback-only, a second unit cannot borrow it, the control port cannot
be widened, a different executable at the granted unit is rejected), the
rendered ruleset pinning grants, the `wlan0`-confinement drop and the private
port drop set, `/proc` parsing for v4/v6 TCP and UDP including the socket
inode, and the audit accepting the `airplay-owner-override` executable on
`wlan0` while flagging: an inventory miss, a media port on `eth0`, a
`0.0.0.0:7100` wildcard bind, an executable that is not granted, and an
unresolvable owner. `Report::ok()` requires an applied ruleset
(`ok_requires_an_applied_ruleset`). The VM harness mirrors the same
three-part media rule and its test rejects wildcard, `eth0`, unknown-address,
wrong-executable and no-owner listeners.

Covered on the host/VM: the real manager plans a loopback-only package and
rejects a `lan` declaration for a non-allowlisted id; `scourge-pkg netpolicy
--render` emits a ruleset that `nft -c` accepts (inside a throwaway user
netns); `GET /netpolicy` returns the inventory with the executable/interface
pins and the harness allowlist matches it; `netpolicy --apply` with
`SCOURGE_NFT=/bin/false` exits `3` with `ok=false`, while the audit-only form
exits `2`/`3` and never claims `ok`; a live `ss -lntup` snapshot of a running
`scourged` shows only a loopback listener, and `--bind 0.0.0.0` is refused.
Scenario: `tools/vm/scenarios/package-netpolicy.json`.

Not covered yet (car pending): reachability from a second client on the AP to
each declared port; `ss`/`nft` behaviour on the vendor kernel; the probe output
on the unit; wlan down/up transitions.

## 8. Rollback

```
nft delete table inet scourge_net
```

Then remove the claim from this document and from docs/25 §2.5 and docs/27.
The ruleset is also re-rendered on the next `scourged` start, so a bad rule
survives only until the next boot or commit — which is why any unexpected
listener is treated as a release blocker, not a warning.
