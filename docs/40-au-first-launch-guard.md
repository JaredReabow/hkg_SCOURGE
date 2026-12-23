# 40 - AU first-launch guard (WIP, one owner unit)

TARGET: Owner-supplied Australian Gen5W_L Linux head unit. The observed
trial was one owner unit on x86-64 with systemd 225. The guard, shim, trial
wrapper, staging helper, and receipts used in that trial are not shipped in
this tree. Every owner must derive and pin their own source hashes.

**Status: WIP for upstream; car-validated on one owner unit only.** This
document describes an owner-side design for making Australian AppNavi the
first launch while retaining a stock fallback. It makes no compatibility
claim for other vehicles, regions, firmware builds, architectures, or
AppNavi layouts. Parked, off-road, owner hardware only ([docs/12](12-safety.md)).

## 1. What failed without the guard

The stock launcher starts AppNavi with country value `-cv:5`. The owner's
existing AU handover later restarted it with `-cv:12`, allowing the UK map
to appear briefly. Selecting country 12 at the first AppNavi launch removes
that visible handover on a stable boot.

The stock boot can perform a short SPI validation reset before the normal
Home and navigation startup. Stock `/lib/systemd/esinit` creates
`/tmp/spi_validation_NOK` and removes it only after
`/sys/module/micom/parameters/spi_validation` becomes `1`. The stock
`spi-validation.path` watches that marker, and `/etc/spi-validation.sh`
waits ten seconds before asking MICOM for an SPI watchdog reset. A boot
that reaches this path reports `Boot Reason : SPI WDT` after the reset.

A one-use first-launch guard spends its claim as soon as it starts a trial.
If the machine resets during that short validation boot, the next stable
boot sees an incomplete `CLAIMED` record and must take the stock fallback.
That is safe, but it consumes the intended first-launch attempt without
leaving a repeatable Australian default.

The fix has two parts:

1. While the stock validation marker is pending, the guard waits without
   claiming or launching either wrapper.
2. After a successful Australian AppNavi and Home witness, the guard
   persists `ACCEPTED` so a later boot can reclaim the exact same trial.

The stock SPI marker is an observation point. The guard must not create,
delete, replace, or otherwise modify the marker or the SPI service.

## 2. Guard contract

The guard is the sole effective `ExecStart` in one owned
`ApplicationLauncher.service` drop-in. It preserves the existing launcher
unit dependencies and any existing Connect boot overlay. The stock
`/app/bin/AppLauncher.sh` and stock launcher service file are never edited.

### 2.1 State and claim semantics

Use one bounded, exact state record with these shapes:

```text
AUGUARD1 ARMED TRANSACTION DROPIN_SHA256
AUGUARD1 CLAIMED BOOT_ID TRANSACTION DROPIN_SHA256
AUGUARD1 ACCEPTED BOOT_ID TRANSACTION DROPIN_SHA256
```

The transaction token, drop-in digest, and boot ID bind the record to one
reviewed trial. The state must be a root-owned regular file with no extra
bytes. A missing, malformed, unreadable, or drifted record takes the stock
fallback.

| Current record | What the guard does |
| --- | --- |
| `ARMED` | After the SPI gate clears, durably writes `CLAIMED` for this boot before any trial effect. |
| `ACCEPTED` for another boot | Re-checks the transaction and current drop-in digest, writes `CLAIMED`, then runs the same Australian trial again. |
| `ACCEPTED` for the current boot | Reports accepted readiness without launching a duplicate trial or stock wrapper. |
| `CLAIMED` | Treats the prior attempt as incomplete or uncertain and takes the stock fallback. |
| Missing, unarmed, malformed, or hash mismatch | Takes the stock fallback. |

`ACCEPTED` is written only after the live country-12 AppNavi and Home
witness succeeds, and only after the guard can confirm that the persisted
record is bound to this boot, transaction, and exact drop-in digest. A
wrapper exit is not readiness. Any failed, timed-out, wrong-country, or
uncertain trial retires the owned drop-in when possible, drains the trial
cgroup, and starts the pinned stock wrapper.

### 2.2 SPI validation gate

Before claiming `ARMED` or an `ACCEPTED` record, the guard checks for the
root-owned regular `/tmp/spi_validation_NOK` marker. A symlink, directory,
foreign-owned object, or other malformed marker is not a valid pending
signal.

While the marker exists, the guard:

- sends `READY=1` so systemd does not tear down the launcher service while
  the stock validation window is alive;
- keeps the service watchdog alive;
- polls without claiming or launching either wrapper for up to 20 seconds;
- leaves the marker and SPI service untouched.

If the marker clears within the wait, the guard continues to the normal
claim path. If it remains after the wait, the guard starts the pinned
stock wrapper without claiming and preserves the existing `ARMED` or matching
`ACCEPTED` record plus the drop-in for the next invocation. The timeout covers the stock ten-second reset window
while still allowing the head unit to start if the reset does not occur.

### 2.3 Trial isolation and readiness witness

The parent guard stays in PID 1's mount namespace and in the launcher
service cgroup. Only the forked trial launcher enters a private mount
namespace. The child:

- makes its root recursively slave so trial mounts do not propagate back
  to PID 1;
- proves that its mount namespace differs from PID 1's;
- bind-mounts the pinned trial wrapper read-only over
  `/app/bin/AppLauncher.sh`;
- runs in its own child cgroup so the complete trial subtree can be
  drained before stock starts.

Killing the trial subtree destroys the private namespace, so rollback
does not depend on a path-based unmount window in PID 1's namespace.

The trial deadline is bounded. The one-unit trial used 90 seconds; another
owner must choose and record their own bound. Readiness requires two
observations at least 250 ms apart within that deadline of:

- exactly one live `/navi/Bin/AppNavi` in the trial cgroup whose command
  line contains only `-cv:12`; and
- at least one live, non-zombie `/app/bin/AppHomeScreen` in the trial
  cgroup.

A wrong AppNavi path or country fails closed immediately. An early wrapper
exit is only the launch step. If the witness is missing, uncertain, or
times out, the guard drains the trial cgroup and starts stock. A failed
drain blocks stock so two launchers cannot overlap.

## 3. Exact-source hash gates

This is a porting document, not a set of reusable firmware pins. Follow
[docs/09](09-porting.md): file size, name, or a matching screenshot is not a
substitute for an exact SHA-256 from the owner's own firmware. Do not copy
hashes from another unit, another firmware, or this document.

Build a local manifest from the owner's unpacked firmware and a read-only
hardware capture. At minimum, pin:

| Input | Required identity before use |
| --- | --- |
| Firmware identity | The exact package/version and region that produced the unpacked files. |
| Stock launcher wrapper | `/app/bin/AppLauncher.sh`, regular non-symlink file, expected UID/mode, exact SHA-256. |
| Stock launcher unit and overlays | `/lib/systemd/system/ApplicationLauncher.service`, the installed Connect boot overlay, and every other effective drop-in, with exact hashes. |
| Stock launcher and AppNavi inputs | The launcher ELF, active navigation/resource pointers, and each stock/AU AppNavi executable that the trial will select. |
| Owner-built guard artifacts | The guard executable, execution shim, and trial wrapper, each with an exact SHA-256 and regular-file metadata. |
| Rendered activation | The exact drop-in bytes and the exact `AUGUARD1 ARMED` record, bound to one transaction token. |

For example, hash the stock inputs from the owner's extracted root:

```sh
sha256sum \
  "<owner-firmware-root>/app/bin/AppLauncher.sh" \
  "<owner-firmware-root>/app/bin/AppLauncher" \
  "<owner-firmware-root>/lib/systemd/system/ApplicationLauncher.service" \
  "<owner-firmware-root>/etc/systemd/system/ApplicationLauncher.service.d/10-gen5w-connect-boot-overlay.conf" \
  "<owner-firmware-root>/navi/Bin/AppNavi" \
  "<owner-firmware-root>/navi2/Bin/AppNavi"
```

Record UID, mode, link count, and regular/non-symlink status with the
hash. Reject symlinks, unexpected owners or modes, duplicate definitions,
and any file that differs from the manifest. Keep the manifest and the
firmware outside git. Never commit firmware images, OEM binaries, keys,
receipts, or personal host paths.

The trial's private artifacts used version `0.8.0` and its own exact
hashes. Those values are evidence for that one unit, not pins for another
owner. The upstream tree does not provide a turnkey guard installer, so an
owner must build and review their own implementation against this contract
and qualify it in a disposable VM first.

## 4. Owner reproduction

Use [docs/14](14-vm-lab.md), [docs/22](22-vm-build.md), and
[docs/24](24-reference-vm.md) to prepare a matching disposable lab. A
systemd 225 guest proved the following scenarios before the owner-unit
live trial:

- the child has a separate read-only bind while PID 1 and the guard do not
  see that mount;
- a failed or TERM-resistant trial is drained before stock starts;
- a missing, wrong-country, or incomplete readiness witness fails closed;
- SPI wait, marker clear, marker timeout, malformed marker, and a later
  invocation preserve the intended claim semantics;
- later boots reclaim the same `ACCEPTED` transaction;
- a same-boot re-entry launches nothing;
- an incomplete `CLAIMED` record takes the stock fallback; and
- a blocked drain prevents stock from starting.

### 4.1 Preconditions

Do this only with the owner's own parked, off-road vehicle and a verified
restore path. Before writing anything to the car:

1. Record the firmware package, source hashes, unit graph, stock wrapper
   hash, AppNavi path and `-cv:12` baseline, Home health, root mount mode,
   and boot ID.
2. Confirm the vehicle is parked, the 12 V supply is adequate, no update
   is running, root is read-only, and the owner has an independent
   recovery route.
3. Confirm there is no pending `NeedDaemonReload` **before arming**, no
   competing launcher definition, and no unexpected direct AppLauncher or
   AppNavi start. The existing owner AU handover is an approved recovery
   path and remains enabled.
4. Back up the exact owned paths and record their hashes. Keep the backup
   and restore route available during both controlled boots.

### 4.2 Stage inert artifacts

Copy only the reviewed, owner-built guard, shim, and trial wrapper to the
owned `/rw_data` staging directory (the trial used
`/rw_data/owner-appnavi-au-firstlaunch/v1`). Leave the launcher drop-in and
the state record absent until the reviewed arm step.

Generate the exact rendered drop-in and the matching `AUGUARD1 ARMED`
record locally or on the owner's staging host. The drop-in must name the
exact stock wrapper hash, trial wrapper hash, state path, transaction
token, and bounded deadline. Read back every staged file without following
symlinks and compare its UID, mode, regular-file status, and SHA-256 with
the manifest. Any mismatch is a stop.

### 4.3 Arm, verify, and abort before boot

Arm only through a reviewed helper that:

- refuses an existing unowned state record, drop-in, or unexpected staged
  file;
- verifies every static artifact pin and the stock launcher baseline;
- renders and checks the exact drop-in and `ARMED` record hashes;
- temporarily restores root to read-write only for the exact two owned
  files, syncs, and restores the previous read-only mode;
- performs one explicit `systemctl daemon-reload` and verifies that PID 1
  loaded `Type=notify`, `Restart=on-failure`, the exact guard `ExecStart`,
  the existing Connect drop-in, and the owned AU drop-in;
- reports a no-go if root cannot be returned to read-only.

After arming, require all of the following before the first reboot:

- the state file is still exactly `ARMED` with the transaction and
  drop-in hash;
- the effective launcher `NeedDaemonReload` is `no`;
- every staged file and the drop-in still match their recorded hashes and
  metadata;
- root is read-only and the owner-controlled recovery channel answers on
  the same boot ID.

Do not reboot with a mismatch. An abort helper may remove only the exact
owned state and drop-in after verifying their hashes and bytes, followed
by one stock reload and verification of the stock unit. It must not edit
the stock launcher wrapper or any unrelated unit.

### 4.4 Two controlled boots

1. Reboot through the normal owner-approved path. Do not edit the launcher
   unit, run `daemon-reload`, or pull the battery during the trial window.
2. If the short SPI validation boot appears, expect the guard receipt to
   show `spi-gate wait`, the state to remain `ARMED`, and neither wrapper
   to launch. Let the stock reset complete. If the marker times out, expect
   stock with `ARMED` preserved.
3. On the stable boot, require the guard to claim the transaction, launch
   `/navi/Bin/AppNavi` with `-cv:12`, witness Australian AppNavi and Home,
   and persist `ACCEPTED`. Confirm Home, root read-only, and the owner's
   independent recovery channel on that boot ID.
4. Perform a second controlled reboot. Require the guard to reclaim the
   accepted transaction (`claim accepted-trial` in the receipt), launch
   Australian AppNavi again, repeat the witness, and persist a new
   `ACCEPTED` record for the new boot ID.
5. Save the bounded guard state and receipt, effective unit properties,
   process argv, applicable open map descriptors, root mount mode, and
   boot IDs as local evidence. Do not publish unit-specific captures
   without review.

## 5. Observed two-boot result

On 2026-12-23, one owner's Australian Gen5W_L unit completed the two-boot
trial with the private guard 0.8.0 implementation after the host and
systemd 225 guest scenarios passed.

| Observation | First controlled reboot | Second controlled reboot |
| --- | --- | --- |
| Early SPI validation | `spi_validation` was `0`, the marker existed, the state stayed `ARMED`, and no claim or launch occurred before the reset. | The repeat boot proceeded directly to the accepted reclaim. |
| Stable startup | The next kernel claimed the transaction, ran country-12 AppNavi with `-cv:12`, witnessed country-12 AppNavi and Home, and persisted `ACCEPTED` about 15.4 seconds after boot. | The kernel reclaimed `ACCEPTED`, ran country-12 AppNavi with `-cv:12`, witnessed country-12 AppNavi and Home, and persisted a new `ACCEPTED` record about 15.1 seconds after boot. |
| Post-boot checks | Twenty Australian map descriptors were open, both wired SSH routes answered on the same boot ID, and root was read-only. | Twenty Australian map descriptors were open, both wired SSH routes answered on the same boot ID, root was read-only, and `ApplicationLauncher.service` was active with `Type=notify`. |

The second-boot screenshot showed the stock Driver 1 profile confirmation,
not Map pixels. The process argv, open map files, guard witness, and the
earlier Home screenshot support the startup result, but a human-visible
Map check after a repeated boot remains a useful follow-up. The exact
accepted drop-in remained installed after the trial so a later boot could
reclaim it; removing it intentionally returns the next boot to stock.
After the r6 boots, PID 1 reported `NeedDaemonReload=yes` even though the
exact pinned drop-in was loaded and the service remained active. No reload
was run inside the live trial. This post-boot observation is distinct from
the required `NeedDaemonReload=no` check before arming; its cause remains
unresolved and should be investigated read-only before another unit change.

## 6. Recovery and stop conditions

The stock fallback is always the conservative result. Stop and recover on
any of the following:

- a source-hash, metadata, transaction, drop-in, or state mismatch;
- an unowned file already at the arm path, a pending `NeedDaemonReload`
  **before arming**, a competing launcher definition, or an unexpected process already
  running;
- root not read-only after the arm or abort, or no independent recovery
  channel on the same boot ID;
- a wrong AppNavi path or country, missing Home witness, timeout, failed
  drain, or ambiguous launch result;
- a `CLAIMED` record that cannot be attributed to the current controlled
  attempt;
- an OEM update, unit reload, or manual launcher start during the trial
  window.

On an ordinary failure, let the guard retire the owned drop-in, drain the
trial cgroup, and start the pinned stock wrapper. Never run
`daemon-reload` while an old trial child may still exist; doing so can
replace the loaded guard with stock before the trial is drained.

On a read-only root the guard may be unable to unlink its drop-in and will
record `override-unlink-failed` (`EROFS`). The loaded service still takes
the `CLAIMED` stock path in that boot. After the trial window, verify the
exact owned drop-in hash, remove only that file, run one reload, and
confirm the stock `Type=oneshot` unit, stock wrapper, and read-only root.
If any of those cannot be proved, use the owner's independently verified
restore path.

To disable an armed or accepted guard intentionally, use the exact-hash
abort path while parked, then reboot only after the stock unit and
read-only root verify. Keep the stock wrapper untouched.

## 7. Limits

- This is a WIP source contract backed by one owner unit. It is not a
  general Australian-mode feature and does not claim support for other
  regions, vehicles, firmware builds, or systemd versions.
- The SPI marker name, marker owner, launcher paths, AppNavi path, and
  `-cv:12` behavior are firmware inputs. Re-derive them from the owner's
  own files before trusting the gate.
- The guard only selects and witnesses the launch path. It does not prove
  map data licensing, navigation completeness, or UI appearance.
- `ACCEPTED` binds the trial to one transaction and drop-in digest. A new
  guard, wrapper, firmware, or unit needs a fresh manifest, fresh VM
  qualification, and another two-boot acceptance.
- A cold start after a longer stationary period, a human-visible Map check
  on a repeated boot, and behavior after OEM updates remain open
  follow-ups.
- The upstream project does not ship OEM firmware, private keys, or the
  private implementation used for this trial. Owners must supply their
  own lawful firmware and reviewed artifacts.
