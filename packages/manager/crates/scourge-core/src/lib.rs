// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Shared core for the SCOURGE package manager.

pub mod adopt;
pub mod audit;
pub mod builtin;
pub mod control;
pub mod failpoint;
pub mod fetch;
pub mod gates;
pub mod guard;
pub mod homeui;
pub mod http;
pub mod index;
pub mod layout;
pub mod manager;
pub mod manifest;
pub mod micom;
pub mod migrate;
pub mod netpolicy;
pub mod registry;
pub mod remove_migrated;
pub mod service;
pub mod source;
pub mod state;
pub mod support;
pub mod transaction;
pub mod upgrade;
pub mod util;
pub mod vehicle;
pub mod warnings;

pub use anyhow::{bail, Context, Result};

/// Version reported by every platform binary.
pub const PLATFORM_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Serializes tests that mutate process-wide environment variables
/// (`SCOURGE_SYSTEMCTL`, `SCOURGE_NO_SYSTEMD`), so one module's fake cannot
/// leak into another module's service handling.
#[cfg(test)]
pub(crate) mod test_env {
    use std::ffi::OsString;
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    /// Holds the test lock and the service seams for one test, restoring the
    /// seams when it drops.
    ///
    /// The variables are process-wide, so a test that leaves them changed
    /// sends every later test in the same binary to the host's real
    /// `systemctl` - which asks polkit for a password and hangs a
    /// non-interactive run. Every test that touches the seams takes this
    /// guard, so nothing leaks even when a test fails.
    pub(crate) struct Env {
        systemctl: Option<OsString>,
        no_systemd: Option<OsString>,
        // Declared last so the guard is still held while `Drop` restores.
        _guard: MutexGuard<'static, ()>,
    }

    impl Env {
        /// Take the lock and leave the seams as this test found them.
        pub(crate) fn lock() -> Env {
            Env::acquire()
        }

        /// Point the seam at a fake `systemctl`, so a broker reload is
        /// observable and the host is never asked.
        pub(crate) fn with_systemctl(script: &Path) -> Env {
            let env = Env::acquire();
            std::env::set_var("SCOURGE_SYSTEMCTL", script);
            std::env::remove_var("SCOURGE_NO_SYSTEMD");
            env
        }

        /// Skip service handling altogether (`SCOURGE_NO_SYSTEMD=1`), for a
        /// test that does not assert on it.
        pub(crate) fn no_systemd() -> Env {
            let env = Env::acquire();
            std::env::remove_var("SCOURGE_SYSTEMCTL");
            std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
            env
        }

        fn acquire() -> Env {
            let guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            Env {
                systemctl: std::env::var_os("SCOURGE_SYSTEMCTL"),
                no_systemd: std::env::var_os("SCOURGE_NO_SYSTEMD"),
                _guard: guard,
            }
        }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            match self.systemctl.take() {
                Some(value) => std::env::set_var("SCOURGE_SYSTEMCTL", value),
                None => std::env::remove_var("SCOURGE_SYSTEMCTL"),
            }
            match self.no_systemd.take() {
                Some(value) => std::env::set_var("SCOURGE_NO_SYSTEMD", value),
                None => std::env::remove_var("SCOURGE_NO_SYSTEMD"),
            }
        }
    }
}
