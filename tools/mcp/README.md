# `scourge` agent MCP server

One local stdio MCP server for the two places Ioniq work happens:

- **VM** — the stock-init authentic-UI bench (`vm_*`) and the first-party
  `tools/vm` policy harness (`scourge_*`).
- **Car** — the owner's head unit through the configured SSH route (`car_*`).
  The default owner setup is the Pi USB-SSH jumpbox; direct connections and
  any OpenSSH `-J` jump host (or ordered fallback routes) are supported too.

The server is first-party, AGPL-3.0 and dependency-free (Python standard
library only). It does **not** vendor the stock-init/CloudPapi checkout or its
MCP code; it invokes their CLI helpers as external tools. It never writes into
tracked source; `tools/vm/runs/` and the local evidence directory are
gitignored. Evidence lives under the owner's local evidence directory.

Status: **car read-only lane wired and exercised (status, logs,
`scourge-pkg` read/audit; a remote Bluelink wake gives SSH with the panel
dimmed, so a black frame there is expected); Mode V policy `boot` PASS through
the MCP on 2026-12-12; the authentic-UI bench lane is exercised here (Home
frame, hardware keys, batched input) after the one-time host-controller
install; car writes are implemented behind prepare/apply but not
car-validated.** Be honest about that in any report.

## 1. Layout

```text
tools/mcp/
  scourge_mcp.py     # stdio JSON-RPC server + tool registry
  mcp_config.py      # config/mcp.local.env loader
  mcp_transport.py   # local subprocess + SSH (direct/jump) transport
  mcp_safety.py      # allowlists, path policy, redaction, confirm tokens
  mcp_evidence.py    # local evidence + audit
  mcp_vm.py          # bench + tools/vm backends
  mcp_car.py         # car read-only + prepared writes over SSH routes
  README.md
config/mcp.local.env.example
```

## 2. Configure

```sh
cd <repo>
cp config/mcp.local.env.example config/mcp.local.env
chmod 600 config/mcp.local.env
```

Fill the placeholders from your own SSH/known_hosts and local notes. The
file is gitignored by `*.local.env`; never commit it. It contains no private
keys, but it does name the jump host/car path, so keep it local.

Minimum to use the car (owner default: Pi USB-SSH jumpbox):

```ini
SCOURGE_PI_HOST=<pi-tailscale-host>
SCOURGE_PI_PORT=2222
SCOURGE_PI_USER=<pi-user>
SCOURGE_CAR_HOST=10.55.0.2
SCOURGE_CAR_PORT=2224
SCOURGE_CAR_USER=<car-user>
SCOURGE_CAR_HOSTKEY=SHA256:<pin>
SCOURGE_CAR_PKG=/app/share/scourge/bin/scourge-pkg
```

Other SSH paths to the car work without code changes:

- **Direct:** leave `SCOURGE_PI_HOST`/`SCOURGE_CAR_JUMP` empty and set
  `SCOURGE_CAR_HOST`/`SCOURGE_CAR_PORT`/`SCOURGE_CAR_USER` to your own
  reachable unit. A `ProxyJump` in `~/.ssh/config` for that host also works.
- **Any jump host:** `SCOURGE_CAR_JUMP=<user>@<host>:<port>` (an OpenSSH
  `-J` spec; comma-separated hops and `~/.ssh/config` aliases work).
- **Ordered candidates:** `SCOURGE_CAR_SSH_ROUTES=direct;<user>@<host>:<port>`
  tries each entry in order until the car answers. Each entry is `direct` or
  an OpenSSH `-J` spec. This setting wins over the Pi and single-jump fields.
- The host-key pin is still checked against
  `SCOURGE_CAR_HOST:SCOURGE_CAR_PORT` in `SCOURGE_SSH_KNOWN_HOSTS`, whatever
  route reaches it. `SCOURGE_CAR_KEY` selects an identity file if needed.

Minimum to use the VM bench:

```ini
SCOURGE_BENCH_DIR=$HOME/gen5w-vm-bench
SCOURGE_VM_CONTROLLER=/usr/local/sbin/gen5w-vm-ctl
```

The first-party policy lane only needs `SCOURGE_REPO_DIR` (defaults to the
checkout containing this server).

## 3. Register with OpenCode

Add a local MCP entry (the real path is local-only, not committed):

```json
{
  "mcp": {
    "servers": {
      "scourge": {
        "type": "local",
        "command": ["python3", "/absolute/path/to/<repo>/tools/mcp/scourge_mcp.py"],
        "environment": {
          "SCOURGE_MCP_CONFIG": "/absolute/path/to/<repo>/config/mcp.local.env"
        },
        "enabled": true
      }
    }
  }
}
```

Restart the agent session so it picks up the tools. The bench `gen5w-vm` MCP
may stay registered during bring-up; once `scourge_status` and `vm_*` pass,
disable it to avoid duplicate VM tools.

## 4. First calls

```text
scourge_status
scourge_doctor
```

`scourge_status` reports both targets and the recent audit. `scourge_doctor`
is the capability checklist: config, bench, controller, policy harness, the
configured car SSH route/port and host-key pin. When the route is the Pi
jumpbox it also reports `usb0`/UDC/ARP.

The VM defaults match the owner's car: `unece=0`, `profile=car`. `UNECE=1` is
a different variant (enforcing Smack, LUKS `/rw_data`); label it as such.

## 5. Tool table

### VM — bench (`vm_*`)

| Tool | What it does |
|---|---|
| `vm_status` | QEMU/socket health, profile presence, controller state |
| `vm_start` | start the bench; `fresh`, `navi`, `unece`, `profile`, wait/screenshot |
| `vm_stop` | stop the bench through the controller |
| `vm_screenshot` | inline 1920×720 frame; `grid`/`crop` for coordinates |
| `vm_tap` / `vm_swipe` / `vm_hwkey` | touch/key input + fresh screenshot |
| `vm_sequence` | batch `tap`, `swipe`, `hwkey`, `qcode`, `wait`, `shot`, `exec` |
| `vm_exec` | guest observer shell; lexical guard for `kmsg`/`/dev/k*`, `LayerManagerControl`, and shell expansion/globs (a pushed script can bypass it) |
| `vm_push` / `vm_pull` | files via the exchange disk; push applies Smack `_` |
| `vm_logs` | `smack`, `dmesg`, `systemd`, `mcu`, `serial`, `boothealth`, `vm`, `dlt` |
| `vm_checkpoint` | save/load/list/delete a QEMU live checkpoint |

`vm_sequence` steps are objects with an `op`; the fields follow the bench
helper:

| op | fields |
|---|---|
| `tap` | `x`, `y`, optional `hold_ms` |
| `swipe` | `x1`, `y1`, `x2`, `y2`, optional `duration_ms` |
| `hwkey` | `name` (alias `key`), optional `long` |
| `qcode` | `key` (QMP key name) |
| `wait` | `ms` (alias `seconds`) |
| `shot` | optional `max_width`, `grid`, `crop`, `label` |
| `exec` | `cmd`, optional `timeout` |

### VM — policy (`scourge_*`)

| Tool | What it does |
|---|---|
| `scourge_policy_doctor` | `tools/vm` doctor (graphics, scenarios, profiles) |
| `scourge_run` | run a Mode V/C scenario; returns verdict, checks, run dir |
| `scourge_check_run` | validate a run against the result schema |
| `scourge_runs` | list recent runs |

### Car — read-only (`car_*`)

| Tool | What it does |
|---|---|
| `car_status` | configured route preflight (Pi checks when on the Pi route) + identity/version/uptime, failed units, disk/mem, manager, package count |
| `car_screenshot` | live 1920×720 PNG via `weston-screenshooter`; `wait` retries while the frame is blank |
| `car_logs` | system journal, dmesg, `scourged`, `scourge-pkg audit`, manager selection (`scourge-pkg self`) |
| `car_read` / `car_list` | allowlisted path read/list |
| `car_pull` | file via `ssh cat`, directory via tar stream |
| `car_inventory` | first-party read-only inventory script; requires `confirm="CAR"` |
| `car_exec` | strictly read-only allowlisted command |
| `car_pkg` | `scourge-pkg` `list`/`status`/`verify`/`audit`/`self`/`registry` |

### Car — prepared writes (`car_prepare` / `car_apply`)

Writes are disabled unless `SCOURGE_CAR_MODE=apply` (or `recovery`). The flow
is deliberately two calls:

1. `car_prepare(operation, params)` — validates the exact operation, checks
   disk/path, stages what is needed, and returns a **120 s single-use token**
   plus a summary and warnings.
2. Show the summary to the owner and get explicit approval.
3. `car_apply(token)` — executes the prepared operation bound to its token,
   staged-bundle digest and plan consent fingerprint; a changed plan is
   rejected.

| Operation | Effect |
|---|---|
| `push` | tar to `/tmp`/`/log_data`/`/rw_data`; every member is path-checked; symlink/hardlink members are refused; optional `chsmack -r -a _` on extracted top-level entries |
| `app_restart` | `TERM` an app from `SCOURGE_CAR_APPS` (default `AppHomeScreen`); requires a live PID; post screenshot |
| `pkg_apply` | plan then apply a staged bundle with the approved flags |
| `pkg_healthcheck` | commit or revert a handoff |
| `pkg_recover` / `pkg_rollback` | recovery mode only |

`pkg_apply` preparation **writes** the bundle to a private
`/tmp/scourge-mcp-*` directory on the car (tmpfs, bounded by the bundle size
and `/tmp` free space) because `scourge-pkg plan` runs there. The result lists
that path under `car_writes`; nothing in package state changes until
`car_apply`. A successful apply removes the stage; a failed or timed-out apply
keeps it for recovery; an **expired** unapplied token is cleaned up on the
next prepare (a second prepare inside the 120 s window leaves the earlier
stage until it expires).
The manager itself may initialize `/rw_data/scourge` and `/run/scourge` on any
status/plan call, before the token. The apply is bound to the plan's
`consent_fp` and to the staged bundle digest; a stale plan or changed bundle is
rejected. If the returned plan names warnings, prepare again with the accepted
warning codes before applying; never accept one blindly.

Not exposed: firmware update, raw partitions, `netpolicy --apply`, package
remove/transfer/migrate/adopt/source-add, reboot/poweroff. Those stay in the
runbooks.

A declined, expired or failed prepared package write may leave its staged
bundle under the car's `/tmp` (tmpfs) until reboot; nothing is applied without
`car_apply`.

## 6. Car/Pi transport facts

Owner default topology:

- Desktop → Pi **2222** (key auth) → `usb0` **10.55.0.1/24** →
  car **10.55.0.2:2224** (`wifi1b`, UID 0).
- On the owner's Pi, port **22** is Tailscale identity auth; automation uses
  **2222**.
- Before the car SSH on that route: `usb0` UP, UDC `configured`, neighbour
  `REACHABLE`, port 2224 open. The unit may need 30–60 s after boot.

Other setups configure their own route (`SCOURGE_CAR_SSH_ROUTES`,
`SCOURGE_CAR_JUMP`, or direct `SCOURGE_CAR_HOST`); the Pi `usb0`/UDC/ARP
preflight only applies to the Pi jumpbox route. The car-side facts below hold
regardless of how SSH reaches it:

- The car has **no sftp-server**: `scp` fails. Pulls use `ssh cat` or a tar
  stream.
- The car has **no `timeout`**: the SSH subprocess deadline is the only local
  guard.
- `scourge-pkg` is at `/app/share/scourge/bin/scourge-pkg`, not in `PATH`.
- `curl`/`wget`/Python are absent on the car; the host parses JSON.
- `/rw_data` is often nearly full; `car_status` reports `disk_pressure`, and
  writes refuse below `SCOURGE_CAR_MIN_FREE_MB` (default 256). Unknown free
  space is a stop, not a skip.
- The old SSH stack prints a post-quantum warning on stderr; it is expected
  and filtered.

## 7. Safety model

- Car tools do not commit state by default. Manager status/list/audit
  queries may initialize `/rw_data/scourge` and `/run/scourge`; `pkg_apply`
  prepare stages the bundle in car `/tmp` to compute the plan (§4). State
  changes need an explicit config mode **and** the prepare/apply token.
- Host-key checking is always on. A missing pin is reported by
  `car_status`/`scourge_doctor` and blocks writes; reads proceed without a
  pin. A mismatch always stops. Do not delete `known_hosts` or disable
  checking. The pin is tied to `SCOURGE_CAR_HOST:SCOURGE_CAR_PORT`, so any
  configured route must reach that same host identity. Ordered routes fail
  over on SSH connection errors for read-only calls; state-changing commands
  are never re-dispatched on another route (an ambiguous disconnect stops and
  needs a fresh prepare/approval).
- `car_exec` rejects shell metacharacters; commands must be bare allowlisted
  names, `mount` is list-only, `ip` is query-only (`show`/`get`), and journal/
  dmesg mutations/file inputs are rejected.
- `vm_exec`/`vm_sequence` inspect the command string only. A script pushed
  with `vm_push` and run via `vm_exec("sh /tmp/x")` can contain anything;
  treat the bench as a disposable VM, not a sandbox.
- Path policy denies `/etc/shadow`, SSH/keys, `/rw_data/wifi`, manager
  `config.json`, `/Data`, `/voicememo` and similar.
- Text output from `car_*` and from the VM `logs`/`exec`/`sequence` paths is
  redacted for obvious credentials, as is manager JSON; binary/base64 output
  (screenshots, `car_pull` files, binary `car_read`) is returned unredacted
  and must be reviewed before sharing. Remote output is capped at 8 MiB per
  stream before decoding (pulls use their own size cap) so a runaway or
  hostile command cannot exhaust host memory. Transient symlink races with another
  car-local root process are not fully preventable from the MCP; do not treat
  it as a security sandbox.
- Evidence/audit is local-only (`~/ioniq/evidence/mcp/`), 0700/0600.
- `car_screenshot` uses a private `mktemp -d /tmp/scourge-mcp-*` directory
  (tmpfs) and removes it after a valid PNG; a failed capture may leave the
  private directory behind.
- The MCP is a convenience layer, not evidence. The run/result path is the
  record.
- A VM PASS is not car-validated.

## 8. Smoke and tests

Unit tests (no live car/VM):

```sh
cd tools/vm
python3 -m unittest tests.test_scourge_mcp -v
```

Protocol smoke:

```sh
printf '%s\n' \
'{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}' \
'{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
'{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"scourge_status","arguments":{}}}' \
| python3 tools/mcp/scourge_mcp.py
```

Live read-only car smoke (when the configured route and car are up):

```text
scourge_status
car_status
car_screenshot
car_pkg("list")
```

## 9. Troubleshooting

| Symptom | Action |
|---|---|
| `car SSH unreachable on all configured routes` | check each configured route (`direct` or jump host); on the Pi route run `tailscale status` and `ssh -p 2222 <pi> hostname`; the reverse-tunnel fallback also needs Tailscale |
| `Pi jumpbox unreachable` | `tailscale status`; `ssh -p 2222 <pi> hostname`; the reverse-tunnel fallback also needs Tailscale |
| `car SSH port is closed` | on the Pi route check `usb0`, UDC `configured`, ARP, port 2224; wait 30–60 s |
| `car host key mismatch` | stop; verify the SHA256 for `SCOURGE_CAR_HOST:SCOURGE_CAR_PORT`; never delete `known_hosts` |
| `car writes are disabled` | set `SCOURGE_CAR_MODE=apply` for the session; reads stay safe |
| `destination has only N MiB free` | use `/tmp`/`/log_data` or free `/rw_data`; no auto-delete |
| `package plan failed` | inspect the plan output; the bundle may be unsigned or malformed |
| `bench helper not found` | set `SCOURGE_BENCH_DIR`; install the bench (docs/37, Lane C) |
| `bench ... controller missing` | ask the owner to run `host/install-host.sh` once |
| `profile car` missing | `carlog.py profile <dltlog-dir> --name car`, or pass `profile=""` |
| MCP tools missing in the agent | check the OpenCode `mcp.servers.scourge` entry and restart the session |
