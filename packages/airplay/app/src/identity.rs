// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Persistent AirPlay identity and the small set of paired client keys.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
struct StoredIdentity {
    seed: String,
    device_id: String,
    #[serde(default)]
    clients: Vec<String>,
}

pub struct Identity {
    pub seed: [u8; 32],
    pub device_id: String,
    pub clients: Arc<Mutex<HashSet<[u8; 32]>>>,
    clients_path: PathBuf,
}

impl Identity {
    pub fn load_or_create(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)
            .with_context(|| format!("cannot create {}", data_dir.display()))?;
        restrict_mode(data_dir, 0o700)?;
        let path = data_dir.join("identity.json");
        if path.exists() {
            let text = std::fs::read_to_string(&path)
                .with_context(|| format!("cannot read {}", path.display()))?;
            let stored: StoredIdentity = serde_json::from_str(&text)
                .with_context(|| format!("cannot parse {}", path.display()))?;
            let seed = decode_hex_32(&stored.seed).context("identity seed is invalid")?;
            let device_id = normalise_device_id(&stored.device_id)
                .context("identity device_id is invalid")?;
            let mut clients = HashSet::new();
            for client in stored.clients {
                if let Ok(key) = decode_hex_32(&client) {
                    clients.insert(key);
                } else {
                    log::warn!("ignoring malformed paired client key in {}", path.display());
                }
            }
            restrict_mode(&path, 0o600)?;
            return Ok(Self {
                seed,
                device_id,
                clients: Arc::new(Mutex::new(clients)),
                clients_path: path,
            });
        }

        let mut seed = [0u8; 32];
        getrandom::getrandom(&mut seed)
            .map_err(|error| anyhow::anyhow!("cannot read the OS random source: {error}"))?;
        let mut mac = [0u8; 6];
        getrandom::getrandom(&mut mac)
            .map_err(|error| anyhow::anyhow!("cannot read the OS random source: {error}"))?;
        mac[0] = (mac[0] & 0xfc) | 0x02; // locally administered, unicast
        let device_id = format!(
            "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
        );
        let identity = Self {
            seed,
            device_id,
            clients: Arc::new(Mutex::new(HashSet::new())),
            clients_path: path,
        };
        identity.save()?;
        Ok(identity)
    }

    pub fn public_key(&self, pin: rust_airplay::server::PinMode) -> Vec<u8> {
        rust_airplay::server::PairingState::new(self.seed, pin)
            .identity_public()
            .to_vec()
    }

    pub fn save(&self) -> Result<()> {
        let clients = self
            .clients
            .lock()
            .map_err(|_| anyhow::anyhow!("client-key lock poisoned"))?;
        let stored = StoredIdentity {
            seed: encode_hex(&self.seed),
            device_id: self.device_id.clone(),
            clients: clients.iter().map(|key| encode_hex(key)).collect(),
        };
        let mut text = serde_json::to_string_pretty(&stored)?;
        text.push('\n');
        let temporary = self.clients_path.with_extension("json.tmp");
        std::fs::write(&temporary, text.as_bytes())
            .with_context(|| format!("cannot write {}", temporary.display()))?;
        restrict_mode(&temporary, 0o600)?;
        std::fs::rename(&temporary, &self.clients_path)
            .with_context(|| format!("cannot replace {}", self.clients_path.display()))?;
        Ok(())
    }

    pub fn remember_client(&self, key: [u8; 32]) {
        let inserted = match self.clients.lock() {
            Ok(mut clients) => clients.insert(key),
            Err(_) => {
                log::error!("client-key lock poisoned; not recording a client");
                return;
            }
        };
        if inserted {
            if let Err(error) = self.save() {
                log::error!("cannot persist a newly paired client: {error:#}");
            } else {
                log::info!("recorded a paired client");
            }
        }
    }
}

fn restrict_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(path)
            .with_context(|| format!("cannot stat {}", path.display()))?
            .permissions();
        permissions.set_mode(mode);
        std::fs::set_permissions(path, permissions)
            .with_context(|| format!("cannot chmod {}", path.display()))?;
    }
    Ok(())
}

fn normalise_device_id(value: &str) -> Result<String> {
    let bytes: Vec<&str> = value.split(':').collect();
    if bytes.len() != 6 {
        bail!("expected six colon-separated octets");
    }
    let mut out = String::with_capacity(17);
    for (index, octet) in bytes.iter().enumerate() {
        let byte = u8::from_str_radix(octet, 16)?;
        if index > 0 {
            out.push(':');
        }
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

fn decode_hex_32(value: &str) -> Result<[u8; 32]> {
    if value.len() != 64 {
        bail!("expected 64 hex characters");
    }
    let mut out = [0u8; 32];
    for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
        let text = std::str::from_utf8(pair)?;
        out[index] = u8::from_str_radix(text, 16)?;
    }
    Ok(out)
}

fn encode_hex(bytes: &[u8]) -> String {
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

    fn temp_dir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "scourge-airplay-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn a_new_identity_is_stable_across_reloads() {
        let dir = temp_dir("identity-stable");
        let first = Identity::load_or_create(&dir).unwrap();
        let second = Identity::load_or_create(&dir).unwrap();
        assert_eq!(first.seed, second.seed);
        assert_eq!(first.device_id, second.device_id);
        assert_eq!(first.public_key(rust_airplay::server::PinMode::Disabled).len(), 32);
        let first_octet = u8::from_str_radix(&first.device_id[..2], 16).unwrap();
        assert_eq!(first_octet & 0x03, 0x02, "locally administered unicast address");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_client_key_survives_a_reload() {
        let dir = temp_dir("identity-client");
        let identity = Identity::load_or_create(&dir).unwrap();
        identity.remember_client([0x42; 32]);
        let reloaded = Identity::load_or_create(&dir).unwrap();
        assert!(reloaded.clients.lock().unwrap().contains(&[0x42; 32]));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
