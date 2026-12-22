# netbridge SPEC

- Package: `netbridge`, schema 2, class `app`, scope `package`, lineage
  `scourge.netbridge`, version `0.1.4`.
- Provider page: `HomeScreen/scourge-packages/netbridge/Page.qml`; the
  Networking host's reviewed catalog maps tab `netbridge` ("Pi Netbridge") to
  it when package id `netbridge` is installed.
- Daemon: `/app/share/scourge/packages/netbridge/bin/netbridge_daemon`,
  `netbridge-daemon.service`, loopback `127.0.0.1:8097` only.
- API:
  - `GET /health` — liveness.
  - `GET /status` — `app`, `backend`, `build`, `updated_ms`, `enabled`,
    `usb_present`, `usb_operstate`, `pi_reachable`, `pi_route`,
    `cellular_fallback`, `pi_default_metric`, `dns_servers`, `dns_managed`,
    `usb_storage_*`, `service_mode`, `message`.
  - `POST /config?enabled=0|1` — requires `X-Netbridge-App: 1`; rejects any
    `Origin` header; writes `/rw_data/netbridge/config.conf` and reconciles.
- State files: `/rw_data/netbridge/config.conf`, `ports.json`,
  `status.json`; pre-managed resolv.conf backup in
  `/run/netbridge.resolv.orig` (per boot).
- Route policy: Pi metric 0 while enabled/reachable; cellular metric 400
  fallback; never flushes non-default routes. DNS: `10.55.0.1`, `1.1.1.1`,
  `8.8.8.8`.
- Validation: offline daemon tests + offline Qt 6 page test; manager plan
  gate. 0.1.3 was applied on the owner car 2026-12-16 and verified across a
  car reboot (daemon build 0.1.3, `service_mode=pi`, managed DNS, Pi Netbridge
  tab visible with Active/Enabled, usb0 up, Pi reachable, DNS and storage).
  0.1.4 (stale managed-backup restore safety, symlink-loop/chain refusal,
  ENOENT vs read-error distinction and never clobbering a newer unmanaged
  resolv.conf) is offline-validated; its car deployment and live toggle check
  are pending. See `docs/38-installation-and-migration.md` for the
  manager-first install/migration flow.
- Clean-install manifests use `prior: absent`; `scripts/build_bundle.sh
  --upgrade-0.1.0|0.1.1|0.1.2|0.1.3` generates the upgrade bundle with the
  matching deployed prior hashes without changing the committed fresh-install
  manifest.
