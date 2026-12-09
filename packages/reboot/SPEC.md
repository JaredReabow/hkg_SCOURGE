# SPEC — Reboot package (TS5 WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

- Independent adapter tile/page under `scourge-packages/reboot/`; the page
  imports the shared component tree at `../../../component[/common]` and the
  tile at `../../common`, matching the adapter layout.
- Own daemon on `127.0.0.1:8092`; no settings-app dependency or state file.
- Clean `systemctl reboot --no-block`; micom `SetETCCPUWDTReset` fallback
  after the configured deadline (default 20 s). The fallback is armed for
  both a clean command that returns early and a failed/fork-failed command,
  and it re-checks the firmware-update interlock before resetting.
- CSRF header `X-Reboot-App` must be exactly `1`; any `Origin` header is
  rejected. Update-process guard on POST and again at the watchdog deadline.
- Single-threaded server with a 2 s request timeout.
- WIP/offline-only. Installer, managed manifest/receipt, driving exception,
  independently proven Home/Star parity and car evidence are later.
