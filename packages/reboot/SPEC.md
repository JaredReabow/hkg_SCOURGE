# SPEC — Reboot package (WIP)

TARGET: Ioniq 5 Gen5W_L, 260128.

- Package id `reboot`, schema 2, class `app`, scope `package`, lineage
  `scourge.reboot`; no requires and no settings-package dependency.
- Installs `reboot_daemon` under
  `/app/share/scourge/packages/reboot/bin/`, its own unit at
  `/etc/systemd/system/reboot-daemon.service`, the page/tile under the
  `scourge-packages/reboot/` adapter paths, and both own icons under the
  component package's `assets/`.
- Service `reboot-daemon.service`, enable true, start `try`; data
  `/rw_data/reboot` with `purge_on_remove: false`.
- One `ui.tiles` entry (`tile_id: reboot`, order 20, `allow_driving: true`).
- CSRF header `X-Reboot-App: 1`; any Origin rejected; update-process guard on
  POST and at the watchdog deadline; 20 s micom fallback.
- WIP/offline-only. Signed release, installer, production driving warning,
  vendor-Qt/VM and car evidence remain later. No car-validation claim.
