# AppNavi Map and Home remote tool

**Target:** Ioniq 5 Gen5W_L, firmware `NE_E.EUR.S5W_L.001.001.260128`.
**Status:** Map and Home ApplicationManager requests were tested on the owner's
head unit on 2026-12-17; the two foreground application IDs changed to AppNavi
(`30`) and AppHomeScreen (`11`). The script itself was then run on the head unit
and returned those IDs. These are application-ID checks, not proof of the
visible Map or Home page; pixels were not independently captured for this
sequence. Other firmware and vehicles are untested.

This first-party utility sends one allowlisted request to the existing HMI
session bus. It does not synthesize touches, restart a service, or change a
vehicle control. The transition reply is insufficient evidence by itself:
the utility checks both ApplicationManager IDs up to five times, with four
one-second sleeps between checks. Each D-Bus call has a 3-second reply timeout,
so wall-clock time can exceed five seconds; a query error aborts immediately.

```sh
sh tools/appnavi-remote/appnavi-remote.sh plan
sh tools/appnavi-remote/appnavi-remote.sh status
sh tools/appnavi-remote/appnavi-remote.sh map
sh tools/appnavi-remote/appnavi-remote.sh home
python3 -m unittest discover -s tools/appnavi-remote -p 'test_*.py' -v
```

The same fixture suite runs through `tools/vm/tests/test_appnavi_remote_gate.py`
in the repository test gate.

Run on an authorized, parked owner's head unit. `status` reads the current
`/tmp/session_appmgr` address. The file must contain exactly one address line;
format validation does not establish that the bus is current or trusted, so
use only the authorized unit's current session file. `map` and `home` each send
exactly one fixed ApplicationManager transition, then poll manager and drawing
application IDs. The fixed D-Bus destination and arguments come from a
car-tested path, not from a generic input injection facility. The
`APPNAVI_REMOTE_*` environment overrides are for the fixture tests; leave them
unset on the vehicle.

After returning Home, independently check navigation country, AppNavi health,
and the existing access routes before treating a release as validated. The
private test receipt includes those checks; it is not shipped here because it
contains device-specific operational evidence.

The script is a standalone development tool, not yet a managed Scourge
package or a supported production UI action. The package platform and Home
contribution contracts remain WIP (see `docs/25-package-platform.md` and
`docs/26-ui-contributions.md`).
