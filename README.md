# SCOURGE

Lets you run your own software on Linux-based Gen5W head units & fixes some annoyances in the stock firmware that have gone unfixed after all these years. Think of this as the Linux counterpart to the (unrelated, unaffiliated) [HMG NEMESIS](https://github.com/xwtk/hmg_nemesis) project.

**Repository:** <https://github.com/nickles-lee/hkg_SCOURGE>

We have a [Discord channel](https://discord.gg/8ZRxTg58XU)!

## Support

Research & implementation of SCOURGE and its addons on the Gen5W Ioniq 5 costs electricity, time, and tokens. If you want to donate money either via GitHub or directly, this is always appreciated. *(Donation links coming soon.)*

## Status (2026-11-23)

The supported installation runbook is still the **car-validated stage-1 build 5**
path in `docs/03`–`docs/05`. **TOCTOU V0.7 is experimental and untested on a
car.** It was built and preflight-verified on the documented 260128 EU
package, and it booted in the VM lab (Mode V and Mode C), but it has no car
validation and its baked SMACK labels are unmeasured. Vendor Qt 5 page
rendering remains limited. Do not flash V0.7 expecting a supported install
yet.

## Warning

SCOURGE is subject to the GNU AGPL 3.0 License. You can read the full agreement [here](LICENSE). TL;DR: use it, study it, change it, share it — including commercially — but carry the license and attribution forward, and if you serve it over a network, share your source too. Improvements flow back to everyone.

We like credit, so the license carries two additional terms (under Section 7 of the AGPL): you must preserve the SCOURGE project attribution (the copyright notices in the source files and the LICENSE notice), and modified versions must be marked as modified. Fork away — just don't pass it off as your own.

Everything in this repo comes with zero warranty. You are fully responsible for all risks associated with installing and running user-supplied code on your head unit. Flashing firmware is never a zero-risk operation, *especially* when the firmware in question is your own.

## Hardware Requirements

This is a semi-tethered jailbreak, meaning that additional hardware is required for the initial rooting. Once you are up and running, no additional hardware is needed.

During the initial root phase, or if you need to reflash firmware:

- A Raspberry or Orange Pi device that can run in "USB Gadget" mode is needed
- A 64GB+ microSD card
	- We are hopeful that we can soon reduce this to 32GB
- A flash drive, preferably 32GB+
- An SD card reader, because network I/O on the Pi is slow
- A Gen5W Ioniq 5 that is running the 260128 firmware (if older, update to 260128)

Availability of a capable model is non-optional at the moment. At some point in time, I hope to provide more deterministic & more reproducible build scripts, but I'm mindful that:

- Regional firmware differences introduce variance
- People want to try this on multiple models of cars, which requires some sloppiness
- Updated firmware versions add more variance
- Installation of additional apps / plugins / tweaks further add variance. Interfaces are not yet stable.

Keeping it agent driven at this early phase lets us avoid shipping whole binaries & it helps people get started sooner.

## Compatibility & Legwork

This research & rooting runbook is validated and tested with:

- 2022 Hyundai Ioniq 5 (EU, Linux, Gen5W_L)
- Raspberry Pi Zero 2W
- Deepseek 4.1 Flash 1017 Uncensored, IQ2_XS quantization
- Arch Linux as the builder-OS

This is likely readily adaptable to other cars & environments, but I am noting this here for reproducibility and so you know what has actually been proven versus what is plausible-but-untested:

| Component | Status |
|---|---|
| TOCTOU delivery + stage-1 root firmware (sideloading, failsafe) | Validated on the target car |
| Updater signature-check bypass baked into the firmware (unsigned normal-USB update) | Validated on the target car (2026-11-15); see `docs/17-usb-update-confirmed.md` |
| Battery / WiFi+SSH / Tweaks (incl. Reboot) app packages | Work-in-progress; the WiFi package is VM-validated on the vendor kernel/Qt (on-car retest pending). Reboot's clean path and daemon endpoint are host/QML-tested; the micom hard-reset fallback is host-tested with a fake D-Bus helper and derived from the vendor script (car pending) |
| Rust apps/daemons (host-built static musl) | WIP — host build/package path offline-validated; sample `scourge-statusd` VM-validated on the vendor kernel; car pending. No Rust toolchain or runtime is installed on the unit; see `docs/19-rust-apps.md` |
| Java 25 runtime (headless, JAR apps/daemons) | WIP — Temurin 25.0.5.1+2 jlink runtime VM-validated on the vendor and compat kernels; car pending. Installs under `/rw_data/java`, app JARs in `/rw_data/java-apps`; no GUI/X11 and no `javac` in the default build; see `docs/21-java-runtime.md` |
| HUD Nav backend (`packages/hudnav`, WIP) | Car-proven only on the owner's AU Ioniq 5 `NE_E.AUS.S5W_L.001.001.260319` with factory HUD; every other firmware, region, trim and platform is untested. Host tests and VM loader/replay proofs pass; see `packages/hudnav/docs/STATUS.md` |
| AirPlay mirroring receiver (experimental, WIP) | WIP — static-musl Rust receiver + vendor `mfxdecode`/`mfxsink` renderer; offline/host validated, video mirror car-observed, audio car-observed silent (FAIL, isolation pending). WIP checkpoint on `main`, not car-validated; see `docs/27-airplay.md` |
| Tweaks: safety-disclaimer auto-accept | Working reliably |
| Kia EV6 MY22–24 (EU, Gen5W_L), `CV_E.EUR.S5W_L.001.001.260128` | Fixture captured; payload byte-identical to the Ioniq 5 260128 package. Target wiring/build is WIP — not car-validated (docs/20) |
| Any other firmware, region or vehicle | Untested — see the porting runbook before trying |

No claims are made about other vehicles or platforms (including S5W_M/Android units, which are a fundamentally different architecture, or models whose update schemes are known to differ).

### Firmware package warnings

`scripts/01_stage_inputs.sh` audits the downloaded package before any build.
HMG's update server sometimes republishes the same firmware with a new
package-id counter in the `.ver` header; every row is identical, but the
file's size/hash changes. That is a **warning** (`ver.sha ... but header
identity and rows verify`), not a stop — a package-map variant, not a bad
download. A **row** that disagrees with its file or a lock pin is an error,
and the audit names the stale pin. Do not re-download or edit the package to
silence it. Inspect by hand with:

```sh
scripts/01b_audit_inputs.py --layout package --root /path/to/IONIQ5_EU
```

## Quick Installation Guidance

- Clone this repo
- Set up a fresh / blank Debian install on your Raspberry Pi & make sure it's accessible via SSH
- Using the AI harness, model, and provider, of your choice (e.g. OpenCode), point it to this repo & tell it to prepare a stage1 "toctou" setup
- At some point, it'll tell you to connect the SD card for the Pi to copy files onto it directly. Do so.
- Tell it to prepare a "run_stuff.sh" payload for the flash drive. It *SHOULD* ask you about which packages/tweaks you want to build and install.
- Go to your car, plug in both the power supply & usb gadget USB cables on the Pi & perform a "same version" update.
	- This will take approx. 1 hour to 1.5 hours to run. I/O from the Pi is slower than from an actual flash drive.
	- It is best if you do NOT use the "install after shutdown" firmware update option, since you might be relying on the 12V power supply to keep the Pi powered & I don't know if this shuts off.
- When the update completes, you should have an obvious startup-screen message letting you know you're jailbroken. Connect the flash drive containing your run_stuff.sh script. The system might lag for a bit, and then it'll reboot.
- You should see additional apps on your homescreen afterwards. Have fun!

## Networking

- The run_stuff.sh installer can enable networking on your car & an SSH server.
- We give you a convenient initial username/pass ("car" / "electric") to sign in.
- This is a dedicated, but root, user. If you connect the Ioniq to a network, someone can sign into your head unit as root.
- You SHOULD ABSOLUTELY change the password after first login.
- You SHOULD set up an authorized_keys file.

## Updating Firmware

As a general rule of thumb:

- If you are not yet rooted, but you think you might want to root, DO NOT install updates from Hyundai without first checking this repo / the discord to see whether it blocks the initial jailbreak.
- If you are rooted, DO NOT install stock OEM updates out of the box. Custom firmware can be installed as an ordinary USB update through the patched updater; the normal-USB flow is validated on the target car (see `docs/08-postroot-updates.md` and `docs/17-usb-update-confirmed.md`).

## Optional / Further in Development Steps

- The patched-updater custom-firmware update path is **confirmed on the car**. Stage-1 build 5 carries the eleven updater/launcher stubs (including the FUMO engine gate) and the SMACK permissive flag, so a plain exFAT flash drive can install a custom 260128 rootfs through `Settings > General > Software Update > Update via USB` — faster and more reliable than the Pi rig. See `docs/17-usb-update-confirmed.md`.
- An alternative semi-tethered jailbreak that does not require building and deploying an entire 27GB firmware image is being validated. Others are also investigating an option that strips this down to a ~8GB image, which is faster and easier to deploy.
- A "dealer mode" firmware image that is rooted & has disabled signature checks, but which has no obvious visible signs of being rooted. We can also try password protecting the update path.
- Packaging & making it easier to sideload apps
- Making sideload app installers less likely to interfere with each other
- Support networked installation scripts/packages
- A **headless Java 25 runtime** (Temurin, `jlink`-built) for JAR apps and
  daemons, installed under `/rw_data/java`; WIP — VM-validated on the vendor
  and compat kernels, car-pending — see `docs/21-java-runtime.md`
- A QEMU/KVM **VM lab** for bench-testing packages, installers and patches against your own decrypted firmware before they go near the car — see `docs/14-vm-lab.md`. The first-party build lane produces fidelity and usable workspaces from your own staged inputs (`docs/22-vm-build.md`, `scripts/22_build_vm.sh`); the fidelity GPT boot has been locally validated to systemd Multi-User, while full stock/HMI fidelity remains WIP.
- **Car asset capture/extraction** for runtime UI/QML/theme/database/update data that is not in the nudl package or decompilation; read-only or USB-dump tools, local-only outputs — see `docs/23-car-assets.md`, `tools/car-assets/`, `scripts/23_capture_assets.sh`. A read-only car SSH/UI pull was exercised 2026-12-08; the USB dump path remains WIP.
- **Car UI devloop screenshots** — the schema-2 `scourge-shot` package captures the live Weston UI from an SSH session; screenshots go to `/log_data/scourge/screenshots` (pruned to 100 MiB, oldest first), and `scourge-shot-put` pulls single frames or timed bursts into gitignored `captures/`. Car-validated 2026-12-15 for install/capture/pull and rotation (v0.2.1; single package; the CLI used the issue-#10 `SCOURGE_ASSUME_PARKED` dev override) — see `docs/32-car-devloop.md` and `packages/scourge-shot/`.
- **External stock-init VM** for authentic userland/Home UI evidence: the public CloudPapi reference boots the firmware's own `esinit`, systemd, Weston and applications under a mainline kernel and software GL. It is not vendored (no license) and its firmware/screenshots are local-only — see `docs/24-reference-vm.md`.
- **Agent MCP control plane** (`tools/mcp/`) with one `scourge` server for the VM lanes and the car through a configurable SSH route (owner default: the Pi USB-SSH jumpbox; direct and custom jump hosts work too). Car reads are allowlisted and read-only by default; writes use a prepared, single-use confirmation token. See `docs/37-vm-iteration.md` §7 and `tools/mcp/README.md`.
- Separate-process custom apps: the platform's AppLauncher RSA-verifies the `.sign` section of startup-group/preload spawns (on-demand `request.launch` spawns already skip it), which blocks the "official app" route. A sigstub for those paths ships in stage-1 build 5 and is car-validated (`docs/07-packages.md`), and there is a second route (an own Wayland process outside AppLauncher) that needs no patch at all. See `docs/07-packages.md` and `docs/ui/deployment-modes.md`.

## Agent MCP (VM + car)

The first-party `scourge` MCP server (`tools/mcp/`) gives an agent one local
stdio control plane for the VM lanes and the car: `vm_*` (stock-init bench),
`scourge_*` (`tools/vm` policy harness) and `car_*` (head unit). Car reads are
allowlisted and read-only by default; writes use `car_prepare` → owner
approval → `car_apply` with a single-use token. The MCP is a convenience
layer, not evidence; see `docs/37-vm-iteration.md` §7 and
`tools/mcp/README.md` for the full tool table and safety model.

1. Create the local, gitignored config (never commit it):

   ```sh
   cp config/mcp.local.env.example config/mcp.local.env
   chmod 600 config/mcp.local.env
   ```

2. Fill in `config/mcp.local.env`:
   - **VM lanes:** `SCOURGE_BENCH_DIR`, `SCOURGE_VM_CONTROLLER`, and optionally
     `SCOURGE_REPO_DIR`.
   - **Car SSH path:** any OpenSSH route works. The template shows the owner's
     Pi USB-SSH jumpbox (`SCOURGE_PI_HOST`/`PORT`/`USER`, Tailscale port
     2222). For a direct connection leave the Pi fields empty and set
     `SCOURGE_CAR_HOST`/`PORT`/`USER`. For another jump host set
     `SCOURGE_CAR_JUMP=<user>@<host>:<port>` (an OpenSSH `-J` spec), or list
     ordered fallbacks in
     `SCOURGE_CAR_SSH_ROUTES=direct;<user>@<host>:<port>`.
   - **Car identity:** `SCOURGE_CAR_HOSTKEY=SHA256:<pin>` for your own
     `SCOURGE_CAR_HOST:SCOURGE_CAR_PORT` entry in `known_hosts` (or
     `ssh-keygen -F`), `SCOURGE_CAR_KEY` if needed, and
     `SCOURGE_CAR_PKG=/app/share/scourge/bin/scourge-pkg`.
3. Register the server in your agent config (OpenCode shown; use your real
   absolute paths):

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

   Restart the agent session so it loads the tools.
4. First calls: `scourge_status` then `scourge_doctor`. Car writes stay off
   until `SCOURGE_CAR_MODE=apply` (or `recovery`) and an explicit
   prepare/approve/apply cycle.

## Package platform and releases (WIP)

The Rust package manager (`packages/manager/`) provides hash-gated
transactions, durable receipts, rollback/recovery, protected platform
packages, a local root terminal backend, and the MICOM/log helper daemons.
The first protected package is `sigfree` (Signatureless Updates + DeSMACK):
it re-packages the already car-validated build-5 gates without shipping OEM
bytes. The SCOURGE tile and utility page live in `packages/scourge-ui/`.

Two release shapes are defined but not car-validated:

- **TOCTOU V0.7** — the initial-root image with the manager, terminal, SCOURGE
  UI, and image-baked `sigfree`.
- **Unsigned V0.3** — the unsigned normal-USB firmware package carrying
  `scourge-micomd` and `scourge-logd`.

Build-5 remains the car-validated reference until V0.7 has its own hash
table, preflight, and parked-car acceptance. See `docs/25-package-platform.md`.

## Rust apps and daemons (WIP)

Rust is a **builder-side** app language, not an on-unit runtime. Apps are
built on the owner's host into self-contained static-musl binaries and
installed with the same USB failsafe as the other packages; the unit gets
no `rustc`, no Cargo and no shared `libstd`. A Tokio sample daemon, a
project template and a generic SMACK-aware installer live under
`tools/rust/`; the runbook is `docs/19-rust-apps.md`.

Status: host build/package path offline-validated; the sample
`scourge-statusd` is VM-validated on the vendor kernel (1 vCPU / 1 GiB);
car validation is pending. The default build is Cargo release with symbols
kept; the sample binary is ~1.1 MiB.

## AI Usage Disclaimer

The entire process of rooting, building a payload deployer, and building plugins / tweaks / apps for the infotainment unit is heavily AI assisted (with extensive human review & steering). If you don't like the usage of AI, or you disagree with this approach, please know that I have a day job & a family that make it unrealistic to lovingly handcraft things for side-projects anymore.

If a markdown file in this repo is handwritten, I will highlight that. The README.md is handwritten.

## Repo Map

| Path | What |
|---|---|
| `docs/01–37` | The runbooks: TOCTOU explainer, firmware format, stage-1 build, Pi rig, car install, failsafe/packages, post-root updates (confirmed), porting, Ghidra re-derivation, troubleshooting, safety/legal, upstream references, VM lab, MICOM research, unsigned normal-USB update confirmation, a tentative writable-data reference, host-built Rust apps/daemons (WIP), firmware fixtures, the headless Java 25 runtime (WIP), VM build scripts (fidelity boot locally validated), car asset capture/extraction (read-only car pull exercised), the external authentic-UI reference VM (local-only), the package platform / TOCTOU V0.7 / Unsigned V0.3 release rules (WIP), the `ui.contributions@1` contract (TS0), the experimental AirPlay receiver (WIP), the daemon network policy (docs/28), package sources (docs/29), the recovery contract (docs/30), the V0.8/V0.9 car-online package validation runbook (docs/33, host-only preparation, WIP), day-2 operations (docs/31), the car UI devloop screenshots (docs/32), the Orange Pi USB gadget / recovery / NAT runbook (docs/34), the single-reader power telemetry feed (docs/35), the ABRP telemetry forwarder (docs/36) and the agent VM iteration playbook + MCP control plane (docs/37) |
| `docs/ui/` | The Gen5W UI/UX research: styleguide, deployment modes (A–L), UX behavior patterns, design tokens, component library, glossary, and 15 evidence reports |
| `scripts/` | The build pipeline (fetch → stage → decrypt → patch → repack → verify → package → image → preflight → Pi deploy), plus the VM build and car-asset capture dispatchers |
| `payload/` | What gets baked into the rootfs: the failsafe, the eleven-stub patch tables, the sample run_stuff.sh |
| `packages/` | Battery, Power Telemetry, ABRP forwarder, WiFi (+CarPlay+SSH), Tweaks (incl. the Reboot overlay), HUD Nav (WIP backend for Projection+), Projection+ (sources, patchers, installers), the Rust package manager, the protected `sigfree` platform package, the SCOURGE UI, the schema-2 `scourge-shot` devloop utility and the `netbridge` Pi Netbridge provider plugin — plus `compose.sh` (the combo-stick builder) |
| `tools/` | First-party firmware-format tools, the update-debug (dmclient_gate/button_gate) tooling, the optional Ghidra/carve porting aids, `tools/micom/` (command/signal-table and MCU-image readers), the VM build/fidelity scripts, `tools/car-assets/` (car runtime asset capture/extraction) and `tools/mcp/` (the `scourge` agent MCP server) |
| `verify/` | Offline package verification |
| `config/` | `firmware_locks.env` (the compatibility pins), `third_party.lock` (fetch pins), paths/key examples |

Start with `AGENTS.md` if you're an AI agent (or want to work like one).

## Credits

- The [ioniq5-usb-toctou](https://github.com/CloudPapi/ioniq5-usb-toctou) repo — the TOCTOU path was documented & running there first
- The nice people on the Gen5W Discord
- The faceless people that wrote Ghidra and decided to open-source it.
- The public HMG firmware-tooling community (hkmcavn-tools, nudl)
- [HMG NEMESIS](https://github.com/xwtk/hmg_nemesis) for the inspiration

SCOURGE is not affiliated with, authorized by, or endorsed by Hyundai, Kia, HKMC, or LG Electronics. All trademarks belong to their respective owners.
