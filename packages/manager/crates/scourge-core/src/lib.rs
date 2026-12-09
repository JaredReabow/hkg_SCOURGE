// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Shared core for the SCOURGE package manager.

pub mod adopt;
pub mod builtin;
pub mod gates;
pub mod http;
pub mod layout;
pub mod manifest;
pub mod micom;
pub mod registry;
pub mod state;
pub mod transaction;
pub mod util;
pub mod vehicle;
pub mod warnings;

pub use anyhow::{bail, Context, Result};

/// Version reported by every platform binary.
pub const PLATFORM_VERSION: &str = env!("CARGO_PKG_VERSION");
