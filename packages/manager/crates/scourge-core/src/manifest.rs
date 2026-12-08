// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! `.scpkg` manifest parsing, validation and signature verification.

use crate::util::{self, sha256_bytes, validate_destination};
use anyhow::{bail, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PayloadFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PriorState {
    Absent,
    Sha256 { value: String },
    Installed,
}

impl Default for PriorState {
    fn default() -> Self {
        PriorState::Absent
    }
}

fn default_mode() -> u32 {
    0o644
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSpec {
    pub payload: String,
    pub destination: String,
    pub sha256: String,
    pub size: u64,
    #[serde(default = "default_mode")]
    pub mode: u32,
    #[serde(default)]
    pub uid: u32,
    #[serde(default)]
    pub gid: u32,
    #[serde(default)]
    pub prior: PriorState,
    #[serde(default)]
    pub preserve_xattrs: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationSpec {
    pub name: String,
    #[serde(default = "default_op_version")]
    pub version: u32,
}

fn default_op_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceSpec {
    pub unit: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicomRequest {
    pub binary: String,
    pub operations: Vec<String>,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Permissions {
    #[serde(default)]
    pub micom: Vec<MicomRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataDir {
    pub path: String,
    #[serde(default)]
    pub purge_on_remove: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    pub id: String,
    pub version: String,
    #[serde(default = "default_class")]
    pub class: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub firmware: Vec<String>,
    #[serde(default = "default_arch")]
    pub arch: Vec<String>,
    #[serde(default)]
    pub manager_min: String,
    #[serde(default)]
    pub protected: bool,
    #[serde(default)]
    pub removable: bool,
    #[serde(default)]
    pub requires_reboot: bool,
    #[serde(default)]
    pub default_install: bool,
    #[serde(default)]
    pub payload: Vec<PayloadFile>,
    #[serde(default)]
    pub files: Vec<FileSpec>,
    #[serde(default)]
    pub operations: Vec<OperationSpec>,
    #[serde(default)]
    pub services: Vec<ServiceSpec>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub data: Vec<DataDir>,
}

fn default_class() -> String {
    "app".to_string()
}

fn default_arch() -> Vec<String> {
    vec!["x86_64".to_string()]
}

impl Manifest {
    pub fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA {
            bail!("unsupported manifest schema {} (want {})", self.schema, SCHEMA);
        }
        if !valid_id(&self.id) {
            bail!("invalid package id: {}", self.id);
        }
        if self.version.trim().is_empty() {
            bail!("package version is empty");
        }
        if !matches!(
            self.class.as_str(),
            "app" | "mod" | "runtime" | "task" | "platform"
        ) {
            bail!("unknown package class: {}", self.class);
        }
        if self.protected && self.removable {
            bail!("a protected package cannot be removable");
        }
        if self.firmware.is_empty() {
            bail!("manifest lists no compatible firmware");
        }
        if self.arch.is_empty() {
            bail!("manifest lists no architecture");
        }
        let mut payload_paths = HashSet::new();
        for p in &self.payload {
            validate_payload_path(&p.path)?;
            if !payload_paths.insert(p.path.clone()) {
                bail!("duplicate payload member: {}", p.path);
            }
            if p.sha256.len() != 64 || !p.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                bail!("invalid sha256 for payload member {}", p.path);
            }
            if p.size > 64 * 1024 * 1024 {
                bail!("payload member is larger than the 64 MiB v1 limit: {}", p.path);
            }
        }
        let mut destinations = HashSet::new();
        for f in &self.files {
            validate_destination(&f.destination)?;
            if util::is_protected_system_path(&f.destination) {
                bail!(
                    "{} is platform-owned and may only be changed by a built-in operation",
                    f.destination
                );
            }
            if !destinations.insert(f.destination.clone()) {
                bail!("duplicate destination: {}", f.destination);
            }
            if !payload_paths.contains(&f.payload) {
                bail!("file spec references unknown payload member: {}", f.payload);
            }
            if f.sha256.len() != 64 || !f.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
                bail!("invalid sha256 for destination {}", f.destination);
            }
            if f.mode & !0o7777 != 0 {
                bail!("invalid mode on {}: {:o}", f.destination, f.mode);
            }
            if let PriorState::Sha256 { value } = &f.prior {
                if value.len() != 64 || !value.chars().all(|c| c.is_ascii_hexdigit()) {
                    bail!("invalid prior sha256 on {}", f.destination);
                }
            }
        }
        let mut op_names = HashSet::new();
        for op in &self.operations {
            if op.name.trim().is_empty() {
                bail!("empty operation name");
            }
            if !op_names.insert((op.name.clone(), op.version)) {
                bail!("duplicate operation {}@{}", op.name, op.version);
            }
        }
        for s in &self.services {
            if !s.unit.ends_with(".service") || s.unit.contains('/') {
                bail!("invalid service unit: {}", s.unit);
            }
            // v1 may only enable/restart a unit the package itself installs.
            // Toggling an arbitrary vendor unit is a privileged action we do
            // not express in a data-only manifest.
            if !self
                .files
                .iter()
                .any(|f| f.destination.ends_with(&format!("/{}", s.unit)))
            {
                bail!(
                    "service {} is not installed by this package's file list",
                    s.unit
                );
            }
        }
        for request in &self.permissions.micom {
            if request.binary.trim().is_empty() || request.operations.is_empty() {
                bail!("MICOM request has an empty binary or operation list");
            }
        }
        for d in &self.data {
            validate_destination(&d.path)?;
            if !d.path.starts_with("/rw_data/") && !d.path.starts_with("/home/") {
                bail!("package data must live under /rw_data or /home: {}", d.path);
            }
        }
        Ok(())
    }

    pub fn is_compatible(&self, firmware: &str) -> bool {
        self.firmware.iter().any(|f| f == firmware)
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        && id
            .chars()
            .next()
            .map(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            .unwrap_or(false)
}

fn validate_payload_path(path: &str) -> Result<()> {
    if path.is_empty() || path.starts_with('/') {
        bail!("payload path must be relative: {path}");
    }
    let p = Path::new(path);
    for c in p.components() {
        match c {
            Component::Normal(_) => {}
            _ => bail!("payload path may not contain '.' or '..': {path}"),
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignatureEnvelope {
    pub alg: String,
    pub key_id: String,
    pub signature: String,
}

#[derive(Debug, Clone)]
pub struct Bundle {
    pub root: PathBuf,
    pub manifest: Manifest,
    pub manifest_bytes: Vec<u8>,
    pub manifest_sha256: String,
}

impl Bundle {
    pub fn open(root: &Path) -> Result<Bundle> {
        let root = root
            .canonicalize()
            .with_context(|| format!("cannot open bundle {}", root.display()))?;
        let manifest_path = root.join("manifest.json");
        let manifest_bytes = fs::read(&manifest_path)
            .with_context(|| format!("cannot read {}", manifest_path.display()))?;
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
            .with_context(|| format!("invalid manifest in {}", root.display()))?;
        manifest.validate()?;
        let manifest_sha256 = sha256_bytes(&manifest_bytes);
        let bundle = Bundle {
            root,
            manifest,
            manifest_bytes,
            manifest_sha256,
        };
        bundle.verify_payload()?;
        Ok(bundle)
    }

    pub fn verify_payload(&self) -> Result<()> {
        for p in &self.manifest.payload {
            let path = self.root.join("payload").join(&p.path);
            let meta = fs::symlink_metadata(&path)
                .with_context(|| format!("missing payload member {}", p.path))?;
            if !meta.file_type().is_file() {
                bail!("payload member is not a regular file: {}", p.path);
            }
            if meta.len() != p.size {
                bail!(
                    "payload size mismatch for {}: got {}, want {}",
                    p.path,
                    meta.len(),
                    p.size
                );
            }
            let got = util::sha256_file(&path)?;
            if got != p.sha256 {
                bail!(
                    "payload hash mismatch for {}: got {}, want {}",
                    p.path,
                    got,
                    p.sha256
                );
            }
        }
        Ok(())
    }

    pub fn payload(&self, member: &str) -> Result<Vec<u8>> {
        let path = self.root.join("payload").join(member);
        util::read_bytes(&path)
    }

    pub fn verify_signature(&self, trust_dir: &Path, allow_unsigned: bool) -> Result<String> {
        let sig_path = self.root.join("manifest.sig");
        if !sig_path.exists() {
            if allow_unsigned {
                return Ok("unsigned".to_string());
            }
            bail!(
                "bundle is unsigned; pass --allow-unsigned only for a bundle you built locally"
            );
        }
        let raw = util::read_bytes(&sig_path)?;
        let env: SignatureEnvelope =
            serde_json::from_slice(&raw).context("invalid manifest.sig")?;
        if env.alg != "ed25519" {
            bail!("unsupported signature algorithm: {}", env.alg);
        }
        let public = load_trust_key(trust_dir, &env.key_id)?;
        let key_bytes: [u8; 32] = hex::decode(&public)
            .context("trust key is not hex")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("trust key must be 32 bytes"))?;
        let key = VerifyingKey::from_bytes(&key_bytes).context("invalid trust key")?;
        let sig_bytes = hex::decode(&env.signature).context("signature is not hex")?;
        let signature = Signature::from_slice(&sig_bytes).context("invalid Ed25519 signature")?;
        key.verify_strict(&self.manifest_bytes, &signature)
            .context("bundle signature does not match manifest.json")?;
        Ok(env.key_id)
    }
}

fn load_trust_key(trust_dir: &Path, key_id: &str) -> Result<String> {
    let direct = trust_dir.join(format!("{key_id}.pub"));
    if direct.exists() {
        return Ok(fs::read_to_string(&direct)
            .with_context(|| format!("cannot read {}", direct.display()))?
            .trim()
            .to_string());
    }
    let entries = fs::read_dir(trust_dir)
        .with_context(|| format!("cannot read trust store {}", trust_dir.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let text = fs::read_to_string(&path)?;
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            if value.get("key_id").and_then(|v| v.as_str()) == Some(key_id) {
                if let Some(pubkey) = value.get("public_key").and_then(|v| v.as_str()) {
                    return Ok(pubkey.to_string());
                }
            }
        }
    }
    bail!("no trust key named {key_id} in {}", trust_dir.display())
}

/// Builder-side helper used by tests and the release tooling. The seed is a
/// 32-byte hex Ed25519 secret; it must never be committed.
pub fn sign_bundle(bundle_dir: &Path, key_id: &str, seed_hex: &str) -> Result<String> {
    let seed: [u8; 32] = hex::decode(seed_hex)
        .context("signing seed is not hex")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("signing seed must be 32 bytes"))?;
    let key = SigningKey::from_bytes(&seed);
    let manifest = fs::read(bundle_dir.join("manifest.json"))?;
    let sig = key.sign(&manifest);
    let env = SignatureEnvelope {
        alg: "ed25519".to_string(),
        key_id: key_id.to_string(),
        signature: hex::encode(sig.to_bytes()),
    };
    fs::write(
        bundle_dir.join("manifest.sig"),
        serde_json::to_vec_pretty(&env)?,
    )?;
    Ok(hex::encode(key.verifying_key().to_bytes()))
}

pub fn generate_signing_key() -> (String, String) {
    // No rand dependency: derive from the OS entropy source through
    // /dev/urandom. This is a builder-side helper, never unit code.
    use std::io::Read;
    let mut seed = [0u8; 32];
    let mut f = fs::File::open("/dev/urandom").expect("open /dev/urandom");
    f.read_exact(&mut seed).expect("read /dev/urandom");
    let key = SigningKey::from_bytes(&seed);
    (
        hex::encode(seed),
        hex::encode(key.verifying_key().to_bytes()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> Manifest {
        Manifest {
            schema: 1,
            id: "demo".into(),
            version: "1.0.0".into(),
            class: "app".into(),
            display_name: "Demo".into(),
            description: String::new(),
            firmware: vec!["FW".into()],
            arch: vec!["x86_64".into()],
            manager_min: "0.7.0".into(),
            protected: false,
            removable: true,
            requires_reboot: false,
            default_install: false,
            payload: vec![],
            files: vec![],
            operations: vec![],
            services: vec![],
            permissions: Permissions::default(),
            data: vec![],
        }
    }

    #[test]
    fn rejects_path_traversal() {
        let mut m = minimal();
        m.files.push(FileSpec {
            payload: "x".into(),
            destination: "/etc/../etc/passwd".into(),
            sha256: "0".repeat(64),
            size: 1,
            mode: 0o644,
            uid: 0,
            gid: 0,
            prior: PriorState::Absent,
            preserve_xattrs: false,
        });
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_payload_write_to_platform_binary() {
        let mut m = minimal();
        m.payload.push(PayloadFile {
            path: "x".into(),
            sha256: "0".repeat(64),
            size: 1,
        });
        m.files.push(FileSpec {
            payload: "x".into(),
            destination: "/app/bin/AppLauncher".into(),
            sha256: "0".repeat(64),
            size: 1,
            mode: 0o755,
            uid: 0,
            gid: 0,
            prior: PriorState::Absent,
            preserve_xattrs: false,
        });
        assert!(m.validate().is_err());
    }

    #[test]
    fn rejects_protected_removable() {
        let mut m = minimal();
        m.protected = true;
        m.removable = true;
        assert!(m.validate().is_err());
    }

    #[test]
    fn signature_roundtrip() {
        let dir = tempfile_dir();
        fs::write(dir.join("manifest.json"), br#"{"schema":1}"#).unwrap();
        let (seed, public) = generate_signing_key();
        let key_id = "test";
        sign_bundle(&dir, key_id, &seed).unwrap();
        let trust = dir.join("trust");
        fs::create_dir_all(&trust).unwrap();
        fs::write(trust.join("test.pub"), public).unwrap();
        let raw = fs::read(dir.join("manifest.json")).unwrap();
        let env: SignatureEnvelope =
            serde_json::from_slice(&fs::read(dir.join("manifest.sig")).unwrap()).unwrap();
        let key_bytes: [u8; 32] = hex::decode(
            fs::read_to_string(trust.join("test.pub")).unwrap().trim(),
        )
        .unwrap()
        .try_into()
        .unwrap();
        let key = VerifyingKey::from_bytes(&key_bytes).unwrap();
        let sig = Signature::from_slice(&hex::decode(env.signature).unwrap()).unwrap();
        key.verify_strict(&raw, &sig).unwrap();
    }

    fn tempfile_dir() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "scourge-manifest-test-{}-{}",
            std::process::id(),
            crate::util::now_epoch()
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }
}
