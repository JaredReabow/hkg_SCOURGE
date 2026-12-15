// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Advertise the receiver through the vendor mDNSResponder.
//!
//! The stock `mdnsd` already owns UDP 5353 for CarPlay. Registering through
//! its `libdns_sd` client keeps one responder instead of starting a second one
//! that may fight for the socket. If the helper cannot start, the daemon can
//! fall back to rust-airplay's in-process `mdns-sd` responder.

use std::fmt::Write as _;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use rust_airplay::discovery::{Advertisement, Protection};
use rust_airplay::server::{DeviceIdentity, PinMode};

use scourge_airplay::config::{MdnsMode, Settings};
use scourge_airplay::status::Status;

use crate::identity::Identity;

pub struct MdnsGuard {
    child: Arc<Mutex<Option<Child>>>,
    config_path: std::path::PathBuf,
    ready_path: std::path::PathBuf,
    stopping: Arc<AtomicBool>,
}

impl MdnsGuard {
    pub fn start(
        settings: &Settings,
        identity: &Identity,
        status: &Arc<Status>,
    ) -> Result<Self> {
        let pin = settings.pin_mode();
        let mut device = DeviceIdentity::new(
            identity.device_id.clone(),
            settings.name.clone(),
            identity.public_key(pin),
        );
        device.features = settings.advertised_features();
        device.width = u64::from(settings.display_width);
        device.height = u64::from(settings.display_height);
        device.refresh_rate = settings.refresh_rate;
        device.max_fps = settings.max_fps;
        device.overscanned = false;
        let protection = if pin == PinMode::Disabled {
            Protection::None
        } else {
            Protection::Pin
        };
        let advertisement = Advertisement::new(&device, settings.port, protection);
        let (airplay_txt, raop_txt) = advertisement.txt_records();

        let config_path = settings.data_dir.join("mdns.conf");
        let mut text = String::new();
        writeln!(text, "interface={}", settings.interface)?;
        writeln!(text, "port={}", settings.port)?;
        writeln!(text, "airplay_name={}", advertisement.airplay_name)?;
        writeln!(text, "raop_name={}", advertisement.raop_name)?;
        writeln!(text, "airplay_txt={}", hex(&airplay_txt))?;
        writeln!(text, "raop_txt={}", hex(&raop_txt))?;
        std::fs::write(&config_path, text.as_bytes())
            .with_context(|| format!("cannot write {}", config_path.display()))?;

        let log_path = settings.data_dir.join("logs").join("mdns.log");
        if let Some(parent) = log_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let stderr = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .with_context(|| format!("cannot open {}", log_path.display()))?;
        let ready_path = settings.data_dir.join("mdns.ready");
        let _ = std::fs::remove_file(&ready_path);
        let mut child = Command::new(&settings.helper_path)
            .arg("mdns")
            .arg(&config_path)
            .arg(&ready_path)
            .env("LD_LIBRARY_PATH", &settings.lib_path)
            .env("XDG_RUNTIME_DIR", &settings.runtime_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr))
            .spawn()
            .with_context(|| format!("cannot start {}", settings.helper_path))?;

        // A spawned process is not a registered service. Wait for the helper
        // to confirm both DNSServiceRegister calls succeeded, and fail closed
        // if it exits or remains silent.
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if let Ok(text) = std::fs::read_to_string(&ready_path) {
                if text.trim() == "ready" {
                    break;
                }
            }
            match child.try_wait() {
                Ok(Some(exit)) => {
                    let _ = std::fs::remove_file(&config_path);
                    let _ = std::fs::remove_file(&ready_path);
                    anyhow::bail!(
                        "vendor mDNS helper exited before registration ({exit}); see {}",
                        log_path.display()
                    );
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(&config_path);
                    let _ = std::fs::remove_file(&ready_path);
                    anyhow::bail!("cannot poll the vendor mDNS helper: {error}");
                }
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&config_path);
                let _ = std::fs::remove_file(&ready_path);
                anyhow::bail!(
                    "vendor mDNS registration did not become ready; see {}",
                    log_path.display()
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        status.set_mdns("vendor", None);
        log::info!(
            "registered _airplay._tcp and _raop._tcp through the vendor mdnsd on {}",
            settings.interface
        );
        let child = Arc::new(Mutex::new(Some(child)));
        let stopping = Arc::new(AtomicBool::new(false));
        let monitor_child = Arc::clone(&child);
        let monitor_stopping = Arc::clone(&stopping);
        let monitor_status = Arc::clone(status);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            if monitor_stopping.load(Ordering::SeqCst) {
                return;
            }
            let outcome = {
                let mut slot = match monitor_child.lock() {
                    Ok(slot) => slot,
                    Err(_) => return,
                };
                let Some(child) = slot.as_mut() else {
                    return;
                };
                child.try_wait().map_err(|error| error.to_string())
            };
            match outcome {
                Ok(Some(exit)) => {
                    monitor_status
                        .set_mdns("failed", Some(format!("helper exited: {exit}")));
                    return;
                }
                Ok(None) => {}
                Err(error) => {
                    monitor_status.set_mdns("failed", Some(error));
                    return;
                }
            }
        });
        Ok(Self {
            child,
            config_path,
            ready_path,
            stopping,
        })
    }
}

impl Drop for MdnsGuard {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        if let Ok(mut slot) = self.child.lock() {
            if let Some(mut child) = slot.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let _ = std::fs::remove_file(&self.config_path);
        let _ = std::fs::remove_file(&self.ready_path);
    }
}

pub fn mode_name(mode: MdnsMode) -> &'static str {
    match mode {
        MdnsMode::Vendor => "vendor",
        MdnsMode::Builtin => "builtin",
        MdnsMode::Off => "off",
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    fn helper(dir: &std::path::Path, body: &str) -> std::path::PathBuf {
        let path = dir.join("fake-helper");
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(body.as_bytes()).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    fn settings_with_helper(dir: &std::path::Path, helper: &std::path::Path) -> Settings {
        let mut settings = Settings::default();
        settings.data_dir = dir.to_path_buf();
        settings.helper_path = helper.to_string_lossy().into_owned();
        settings
    }

    #[test]
    fn registration_waits_for_the_helper_ready_file() {
        let dir = std::env::temp_dir().join(format!(
            "scourge-airplay-mdns-ready-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let helper = helper(&dir, "#!/bin/sh\nprintf 'ready\\n' > \"$3\"\nsleep 5\n");
        let settings = settings_with_helper(&dir, &helper);
        let identity = Identity::load_or_create(&dir).unwrap();
        let status = Status::new(7100, "wlan0".to_owned(), 4020, "vendor");
        let guard = MdnsGuard::start(&settings, &identity, &status).unwrap();
        assert_eq!(guard.ready_path, dir.join("mdns.ready"));
        drop(guard);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_helper_that_exits_before_ready_is_an_error() {
        let dir = std::env::temp_dir().join(format!(
            "scourge-airplay-mdns-fail-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let helper = helper(&dir, "#!/bin/sh\nexit 7\n");
        let settings = settings_with_helper(&dir, &helper);
        let identity = Identity::load_or_create(&dir).unwrap();
        let status = Status::new(7100, "wlan0".to_owned(), 4020, "vendor");
        assert!(MdnsGuard::start(&settings, &identity, &status).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_advertisement_carries_both_records_and_a_public_key() {
        let mut settings = Settings::default();
        settings.data_dir = std::env::temp_dir().join("scourge-airplay-mdns-test");
        settings.pin = None;
        settings.name = "Test Receiver".to_owned();
        let identity = Identity::load_or_create(&settings.data_dir).unwrap();
        let mut device = DeviceIdentity::new(
            identity.device_id.clone(),
            settings.name.clone(),
            identity.public_key(settings.pin_mode()),
        );
        device.features = settings.advertised_features();
        let advertisement = Advertisement::new(&device, settings.port, Protection::None);
        let (airplay, raop) = advertisement.txt_records();
        assert!(airplay.len() > 20);
        assert!(raop.len() > 20);
        assert!(airplay.windows(3).any(|window| window == b"pk="));
        assert!(raop.windows(7).any(|window| window == b"txtvers"));
        let _ = std::fs::remove_dir_all(&settings.data_dir);
    }
}
