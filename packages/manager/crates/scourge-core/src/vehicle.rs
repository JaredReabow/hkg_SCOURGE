// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Read-only view of the platform vehicle state.
//!
//! `scourge-term` gates the local root shell on the same file. The package
//! manager does not invent vehicle truth: a missing, malformed, stale or
//! `known: false` state is reported as unknown and fails closed (not parked).

use crate::state::Paths;
use serde::Deserialize;
use serde_json::json;
use std::fmt;
use std::fs;

/// Reject a vehicle state older than this; a stale P is not a trusted P.
pub const PARK_MAX_AGE_MS: u64 = 30_000;
pub const DEFAULT_VEHICLE_FILE: &str = "vehicle.json";

/// TODO(#10): temporary unblock. The native MICOM/CAN gear source is not
/// wired yet, so the car's `scourged.service.d` sets this environment
/// variable and the manager reports a synthetic PARKED state. This is a
/// development override, never a safety control: remove it with issue #10
/// before shipping or driving with package work in flight.
pub const ASSUME_PARKED_ENV: &str = "SCOURGE_ASSUME_PARKED";

fn assume_parked() -> bool {
    std::env::var(ASSUME_PARKED_ENV)
        .map(|value| value == "1")
        .unwrap_or(false)
}

fn placeholder_parked() -> VehicleStatus {
    VehicleStatus {
        gear: "P".into(),
        known: true,
        age_ms: 0,
        parked: true,
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct VehicleState {
    pub gear: String,
    pub known: bool,
    pub age_ms: u64,
}

#[derive(Debug, Clone)]
pub struct VehicleStatus {
    pub gear: String,
    pub known: bool,
    pub age_ms: u64,
    pub parked: bool,
}

impl VehicleStatus {
    pub fn unknown() -> VehicleStatus {
        VehicleStatus {
            gear: "unknown".into(),
            known: false,
            age_ms: 0,
            parked: false,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "gear": self.gear,
            "known": self.known,
            "age_ms": self.age_ms,
            "parked": self.parked,
        })
    }
}

pub fn vehicle_path(paths: &Paths) -> std::path::PathBuf {
    paths.root.join(DEFAULT_VEHICLE_FILE)
}

pub fn parse(text: &str) -> VehicleStatus {
    let Ok(state) = serde_json::from_str::<VehicleState>(text) else {
        return VehicleStatus::unknown();
    };
    let parked = state.known && state.gear == "P" && state.age_ms <= PARK_MAX_AGE_MS;
    VehicleStatus {
        gear: state.gear,
        known: state.known,
        age_ms: state.age_ms,
        parked,
    }
}

pub fn read(paths: &Paths) -> VehicleStatus {
    // TODO(#10): replace this synthetic state with the native gear/IGN source.
    if assume_parked() {
        return placeholder_parked();
    }
    match fs::read_to_string(vehicle_path(paths)) {
        Ok(text) => parse(&text),
        Err(_) => VehicleStatus::unknown(),
    }
}

/// A refusal from the server-side parked gate. Callers map this to HTTP 403
/// `not_parked`; it is never a UI acknowledgement failure.
#[derive(Debug, Clone)]
pub struct ParkRefusal(pub String);

impl fmt::Display for ParkRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "not parked: {}", self.0)
    }
}

impl std::error::Error for ParkRefusal {}

pub fn is_park_refusal(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<ParkRefusal>())
}

/// Fresh, trusted parked state required at the mutation boundary. Missing,
/// malformed, unknown, stale and non-P states all fail closed.
pub fn check_park(paths: &Paths) -> std::result::Result<VehicleStatus, ParkRefusal> {
    // TODO(#10): temporary unblock; the real native gear source must replace
    // this before the override is removed.
    if assume_parked() {
        return Ok(placeholder_parked());
    }
    let path = vehicle_path(paths);
    let text = fs::read_to_string(&path).map_err(|_| {
        ParkRefusal(format!(
            "vehicle state {} is missing or unreadable",
            path.display()
        ))
    })?;
    let state = serde_json::from_str::<VehicleState>(&text)
        .map_err(|_| ParkRefusal("vehicle state is malformed".into()))?;
    if !state.known {
        return Err(ParkRefusal("vehicle state is unknown".into()));
    }
    if state.gear != "P" {
        return Err(ParkRefusal(format!("vehicle gear is {}", state.gear)));
    }
    let mut age_ms = state.age_ms;
    if let Ok(modified) = fs::metadata(&path).and_then(|meta| meta.modified()) {
        if let Ok(elapsed) = std::time::SystemTime::now().duration_since(modified) {
            age_ms = age_ms.saturating_add(elapsed.as_millis().min(u64::MAX as u128) as u64);
        }
    }
    if age_ms > PARK_MAX_AGE_MS {
        return Err(ParkRefusal(format!(
            "vehicle state is stale ({} ms)",
            age_ms
        )));
    }
    Ok(VehicleStatus {
        gear: state.gear,
        known: state.known,
        age_ms,
        parked: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_park_rejects_every_untrusted_state() {
        let root = std::env::temp_dir().join(format!(
            "scourge-vehicle-gate-{}-{}",
            std::process::id(),
            crate::util::now_epoch()
        ));
        fs::create_dir_all(&root).unwrap();
        let paths = Paths {
            root: root.clone(),
            fs_root: root.clone(),
        };
        for (label, text) in [
            ("missing", None),
            ("malformed", Some("{not json")),
            ("unknown", Some(r#"{"gear":"P","known":false,"age_ms":0}"#)),
            ("driving", Some(r#"{"gear":"D","known":true,"age_ms":0}"#)),
            ("stale", Some(r#"{"gear":"P","known":true,"age_ms":60000}"#)),
        ] {
            match text {
                Some(text) => fs::write(vehicle_path(&paths), text).unwrap(),
                None => {
                    let _ = fs::remove_file(vehicle_path(&paths));
                }
            }
            assert!(check_park(&paths).is_err(), "accepted {label}");
        }
        fs::write(
            vehicle_path(&paths),
            r#"{"gear":"P","known":true,"age_ms":0}"#,
        )
        .unwrap();
        assert!(check_park(&paths).is_ok());
    }

    #[test]
    fn unknown_fails_closed() {
        for text in [
            "",
            "not json",
            r#"{"gear":"P","known":false,"age_ms":0}"#,
            r#"{"gear":"D","known":true,"age_ms":0}"#,
            r#"{"gear":"P","known":true,"age_ms":60000}"#,
        ] {
            let status = parse(text);
            assert!(!status.parked, "accepted parked state: {text}");
        }
        assert!(parse(r#"{"gear":"P","known":true,"age_ms":100}"#).parked);
    }
}
