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
pub mod http;
pub mod index;
pub mod layout;
pub mod manager;
pub mod manifest;
pub mod micom;
pub mod netpolicy;
pub mod registry;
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
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    pub(crate) fn lock() -> MutexGuard<'static, ()> {
        LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
