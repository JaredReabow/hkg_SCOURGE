// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The park gate. The default policy is fail-closed: video is shown only when
//! the Battery daemon's fresh status says the vehicle is in Park.

use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::config::VideoPolicy;

#[derive(Debug, Clone, Serialize)]
pub struct ParkInfo {
    pub park: bool,
    pub park_known: bool,
    pub source: String,
    pub age_ms: Option<u64>,
    /// Monotonic counter the Battery daemon increments on a Home/Star press.
    /// It is the cheapest way to notice the steering-wheel Home key without a
    /// second session-bus monitor.
    pub home_seq: u64,
    pub policy: VideoPolicy,
    pub allowed: bool,
    pub reason: String,
}

pub struct ParkGate {
    status_path: PathBuf,
    stale_after: Duration,
    policy: RwLock<VideoPolicy>,
    info: RwLock<ParkInfo>,
}

impl ParkGate {
    pub fn new(
        status_path: PathBuf,
        stale_after: Duration,
        policy: VideoPolicy,
    ) -> Arc<Self> {
        Arc::new(Self {
            status_path,
            stale_after,
            policy: RwLock::new(policy),
            info: RwLock::new(ParkInfo {
                park: false,
                park_known: false,
                source: "battery_status_file".to_owned(),
                age_ms: None,
                home_seq: 0,
                policy,
                allowed: policy == VideoPolicy::Always,
                reason: match policy {
                    VideoPolicy::Always => "owner override: video while driving".to_owned(),
                    VideoPolicy::ParkOnly => "waiting for the Battery park signal".to_owned(),
                },
            }),
        })
    }

    pub fn start(self: &Arc<Self>) {
        let gate = Arc::clone(self);
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_secs(1));
            loop {
                ticker.tick().await;
                gate.refresh();
            }
        });
    }

    pub fn set_policy(&self, policy: VideoPolicy) {
        if let Ok(mut current) = self.policy.write() {
            *current = policy;
        }
        self.refresh();
    }

    pub fn policy(&self) -> VideoPolicy {
        self.policy
            .read()
            .map(|value| *value)
            .unwrap_or(VideoPolicy::ParkOnly)
    }

    pub fn info(&self) -> ParkInfo {
        self.info
            .read()
            .map(|info| info.clone())
            .unwrap_or_else(|_| ParkInfo {
                park: false,
                park_known: false,
                source: "battery_status_file".to_owned(),
                age_ms: None,
                home_seq: 0,
                policy: self.policy(),
                allowed: false,
                reason: "park state unavailable".to_owned(),
            })
    }

    /// `Ok` only when the configured policy allows video right now.
    pub fn video_allowed(&self) -> Result<(), String> {
        let info = self.info();
        if info.allowed {
            Ok(())
        } else {
            Err(info.reason)
        }
    }

    pub(crate) fn refresh(&self) {
        let policy = self.policy();
        let (park, park_known, age_ms, home_seq) = self.read_battery();
        let fresh = age_ms
            .map(|age| age <= self.stale_after.as_millis() as u64)
            .unwrap_or(false);
        let (allowed, reason) = match policy {
            VideoPolicy::Always => (
                true,
                "owner override: video while driving is allowed".to_owned(),
            ),
            VideoPolicy::ParkOnly if !fresh => (
                false,
                "Battery park status is missing or stale; video is blocked".to_owned(),
            ),
            VideoPolicy::ParkOnly if !park_known => (
                false,
                "Battery park status is unknown; video is blocked".to_owned(),
            ),
            VideoPolicy::ParkOnly if !park => {
                (false, "vehicle is not in Park; video is blocked".to_owned())
            }
            VideoPolicy::ParkOnly => (true, "parked".to_owned()),
        };
        let next = ParkInfo {
            park,
            park_known,
            source: "battery_status_file".to_owned(),
            age_ms,
            home_seq,
            policy,
            allowed,
            reason,
        };
        let changed = self
            .info
            .read()
            .map(|old| {
                old.allowed != next.allowed
                    || old.park != next.park
                    || old.park_known != next.park_known
                    || old.policy != next.policy
            })
            .unwrap_or(true);
        if changed {
            log::info!(
                "park gate: park={} known={} policy={:?} allowed={} ({})",
                next.park,
                next.park_known,
                next.policy,
                next.allowed,
                next.reason
            );
        }
        if let Ok(mut slot) = self.info.write() {
            *slot = next;
        }
    }

    fn read_battery(&self) -> (bool, bool, Option<u64>, u64) {
        let metadata = match std::fs::metadata(&self.status_path) {
            Ok(metadata) => metadata,
            Err(_) => return (false, false, None, 0),
        };
        let age = metadata.modified().ok().and_then(|modified| {
            SystemTime::now()
                .duration_since(modified)
                .ok()
                .map(|elapsed| elapsed.as_millis() as u64)
        });
        let text = match std::fs::read_to_string(&self.status_path) {
            Ok(text) => text,
            Err(_) => return (false, false, age, 0),
        };
        let value: serde_json::Value = match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(_) => return (false, false, age, 0),
        };
        let park = value.get("park").and_then(serde_json::Value::as_bool);
        let known = value
            .get("park_known")
            .and_then(serde_json::Value::as_bool);
        let home_seq = value
            .get("home_seq")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        match (park, known) {
            (Some(park), Some(true)) => (park, true, age, home_seq),
            _ => (false, false, age, home_seq),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_file(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "scourge-airplay-policy-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    fn write_status(path: &PathBuf, park: bool, known: bool) {
        let mut file = std::fs::File::create(path).unwrap();
        writeln!(file, "{{\"park\":{park},\"park_known\":{known}}}").unwrap();
    }

    #[test]
    fn park_only_blocks_when_the_status_is_missing() {
        let path = temp_file("missing");
        let gate = ParkGate::new(path.clone(), Duration::from_secs(5), VideoPolicy::ParkOnly);
        gate.refresh();
        assert!(gate.video_allowed().is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn park_only_allows_only_a_fresh_park_true() {
        let path = temp_file("parked");
        write_status(&path, true, true);
        let gate = ParkGate::new(path.clone(), Duration::from_secs(5), VideoPolicy::ParkOnly);
        gate.refresh();
        assert!(gate.video_allowed().is_ok());
        write_status(&path, false, true);
        gate.refresh();
        assert!(gate.video_allowed().is_err());
        write_status(&path, false, false);
        gate.refresh();
        assert!(gate.video_allowed().is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn the_owner_override_is_explicit() {
        let path = temp_file("override");
        let gate = ParkGate::new(path.clone(), Duration::from_secs(5), VideoPolicy::Always);
        gate.refresh();
        assert!(gate.video_allowed().is_ok());
        assert!(gate.info().reason.contains("owner override"));
        let _ = std::fs::remove_file(path);
    }
}
