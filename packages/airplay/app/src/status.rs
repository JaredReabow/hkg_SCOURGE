// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Shared runtime state for the HTTP status endpoint, the JSON mirror and the
//! eventual QML overlay.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;

use crate::policy::ParkInfo;

#[derive(Debug, Clone, Serialize)]
pub struct StatusSnapshot {
    pub version: &'static str,
    pub state: &'static str,
    pub uptime_s: u64,
    pub port: u16,
    pub bind: Option<String>,
    pub interface: String,
    pub surface_id: i32,
    pub video_active: bool,
    pub audio_active: bool,
    pub video_frames: u64,
    pub audio_frames: u64,
    pub video_dropped: u64,
    pub mdns: MdnsStatus,
    pub park: ParkInfo,
    pub policy_override_allowed: bool,
    pub last_error: Option<String>,
    pub note: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct MdnsStatus {
    pub mode: String,
    pub state: String,
    pub detail: Option<String>,
}

struct Inner {
    port: u16,
    bind: Option<String>,
    interface: String,
    surface_id: i32,
    video_active: bool,
    audio_active: bool,
    video_frames: u64,
    audio_frames: u64,
    video_dropped: u64,
    mdns: MdnsStatus,
    policy_override_allowed: bool,
    last_error: Option<String>,
}

pub struct Status {
    started: Instant,
    inner: Mutex<Inner>,
}

impl Status {
    pub fn new(
        port: u16,
        interface: String,
        surface_id: i32,
        mdns_mode: &str,
    ) -> Arc<Self> {
        Arc::new(Self {
            started: Instant::now(),
            inner: Mutex::new(Inner {
                port,
                bind: None,
                interface,
                surface_id,
                video_active: false,
                audio_active: false,
                video_frames: 0,
                audio_frames: 0,
                video_dropped: 0,
                mdns: MdnsStatus {
                    mode: mdns_mode.to_owned(),
                    state: "starting".to_owned(),
                    detail: None,
                },
                policy_override_allowed: false,
                last_error: None,
            }),
        })
    }

    pub fn set_bind(&self, bind: Option<String>) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.bind = bind;
        }
    }

    pub fn set_policy_override_allowed(&self, allowed: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.policy_override_allowed = allowed;
        }
    }

    pub fn set_mdns(&self, state: &str, detail: Option<String>) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.mdns.state = state.to_owned();
            inner.mdns.detail = detail;
        }
    }

    pub fn video_opened(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.video_active = true;
        }
    }

    pub fn video_closed(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.video_active = false;
        }
    }

    pub fn audio_opened(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.audio_active = true;
        }
    }

    pub fn audio_closed(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.audio_active = false;
        }
    }

    pub fn video_frame(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.video_frames = inner.video_frames.saturating_add(1);
        }
    }

    pub fn audio_frame(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.audio_frames = inner.audio_frames.saturating_add(1);
        }
    }

    pub fn video_dropped(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.video_dropped = inner.video_dropped.saturating_add(1);
        }
    }

    pub fn error(&self, message: impl Into<String>) {
        let message = message.into();
        log::warn!("{message}");
        if let Ok(mut inner) = self.inner.lock() {
            inner.last_error = Some(message);
        }
    }

    pub fn clear_error(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.last_error = None;
        }
    }

    pub fn snapshot(&self, park: ParkInfo) -> StatusSnapshot {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let media_started = (inner.video_active && inner.video_frames > 0)
            || (inner.audio_active && inner.audio_frames > 0);
        let state = if media_started {
            "streaming"
        } else if inner.mdns.state == "vendor" || inner.mdns.state == "builtin" {
            "idle"
        } else if inner.mdns.state == "starting" || inner.mdns.state == "waiting" {
            "starting"
        } else {
            "idle"
        };
        StatusSnapshot {
            version: env!("CARGO_PKG_VERSION"),
            state,
            uptime_s: self.started.elapsed().as_secs(),
            port: inner.port,
            bind: inner.bind.clone(),
            interface: inner.interface.clone(),
            surface_id: inner.surface_id,
            video_active: inner.video_active,
            audio_active: inner.audio_active,
            video_frames: inner.video_frames,
            audio_frames: inner.audio_frames,
            video_dropped: inner.video_dropped,
            mdns: inner.mdns.clone(),
            park,
            policy_override_allowed: inner.policy_override_allowed,
            last_error: inner.last_error.clone(),
            note: "SCOURGE AirPlay is experimental; car validation is pending",
        }
    }
}

/// Writes the same snapshot the HTTP endpoint serves. The QML overlay falls
/// back to this file when the local HTTP server is unavailable.
pub fn start_mirror(
    status: Arc<Status>,
    gate: Arc<crate::policy::ParkGate>,
    path: std::path::PathBuf,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(1));
        loop {
            ticker.tick().await;
            let snapshot = status.snapshot(gate.info());
            let Ok(mut text) = serde_json::to_string_pretty(&snapshot) else {
                continue;
            };
            text.push('\n');
            let temporary = path.with_extension("json.tmp");
            if std::fs::write(&temporary, text.as_bytes()).is_ok() {
                let _ = std::fs::rename(&temporary, &path);
            }
        }
    })
}
