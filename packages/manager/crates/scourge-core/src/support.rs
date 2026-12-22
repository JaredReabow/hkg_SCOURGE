// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The support bundle: one `.tar.gz` built from an allowlist of fields.
//!
//! A bundle is assembled by *producers*, never by walking a directory: every
//! member is one document with a fixed name in [`ALLOWLIST`], so an owner file,
//! a credential, a Wi-Fi key, an SSH key, an environment dump or a full log has
//! no path into it. A name outside the allowlist is refused with the reason,
//! and the allowlist is the whole list — there is no denylist to forget.
//!
//! The archive is written with a bounded size ([`CAP_BYTES`]); over the cap the
//! command fails and leaves nothing behind rather than shipping a partial
//! bundle. The gzip stream uses stored (uncompressed) DEFLATE blocks so the
//! writer needs no compression library; the container is a normal gzip, which
//! `tar -xzf` and `gzip -t` accept.

use crate::audit;
use crate::state::{Config, Installed, Paths};
use crate::util::sha256_bytes;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// Hard cap on the archive's contents.
pub const CAP_BYTES: u64 = 8 * 1024 * 1024;
/// Longest `ss` excerpt kept, so one table cannot fill the cap.
pub const SS_MAX_BYTES: usize = 256 * 1024;
/// Environment override for the `ss` binary (tests and hosts without iproute2).
pub const SS_ENV: &str = "SCOURGE_SS";

/// Every member name a bundle may contain, and nothing else.
pub const ALLOWLIST: &[&str] = &[
    "audit.json",
    "bundle.json",
    "health.json",
    "manifests.json",
    "netpolicy.json",
    "packages.json",
    "receipt.json",
    "recovery.json",
    "self-status.json",
    "ss.txt",
];

/// Paths a bundle never reads, with the reason. Reported in `bundle.json` so a
/// reader can see what the allowlist deliberately excludes.
pub const EXCLUDED: &[(&str, &str)] = &[
    ("data/", "owner data"),
    ("config.json", "owner configuration and credentials"),
    ("logs/", "full logs"),
    ("audit/*.log", "raw audit/log lines, superseded by audit.json"),
    ("audit/sources.jsonl", "source provenance lines; manifests.json carries digests"),
    ("jobs/", "queued bundle paths and staged payloads"),
    ("backups/", "pre-change file copies"),
    ("trust/", "signing keys"),
    ("run/", "sockets and process records"),
    ("state/transactions/", "in-flight transaction scratch"),
    ("state/sources/cache/", "cached repository content"),
];

/// True when `name` is one of the members a bundle may carry.
pub fn is_allowlisted(name: &str) -> bool {
    ALLOWLIST.contains(&name)
}

/// What one bundle produced.
#[derive(Debug, Clone)]
pub struct BundleReport {
    pub path: PathBuf,
    pub bytes: u64,
    pub sha256: String,
    pub entries: Vec<(String, u64)>,
    pub redactions: usize,
}

impl BundleReport {
    /// One line per member, for the CLI.
    pub fn render(&self) -> Vec<String> {
        let mut lines = vec![
            format!("bundle={}", self.path.display()),
            format!("bytes={}", self.bytes),
            format!("sha256={}", self.sha256),
            format!("cap={CAP_BYTES}"),
            format!("entries={}", self.entries.len()),
            format!("redactions={}", self.redactions),
        ];
        for (name, bytes) in &self.entries {
            lines.push(format!("  {name} {bytes}"));
        }
        lines
    }
}

/// Key fragments whose values are replaced before a document is written.
const SENSITIVE_KEYS: &[&str] = &[
    "password",
    "passphrase",
    "secret",
    "token",
    "psk",
    "wifi_key",
    "wifi-key",
    "wifi_key_material",
    "private_key",
    "private-key",
    "credential",
    "authorization",
    "api_key",
];

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEYS.iter().any(|fragment| lower.contains(fragment))
}

/// Replace the value of every sensitive key. Returns how many values changed,
/// so the bundle reports a redaction count instead of hiding one.
pub fn redact(value: &mut Value) -> usize {
    let mut count = 0;
    redact_into(value, &mut count);
    count
}

fn redact_into(value: &mut Value, count: &mut usize) {
    match value {
        Value::Object(object) => {
            for (key, entry) in object.iter_mut() {
                if is_sensitive_key(key) && !entry.is_null() {
                    *entry = Value::String("<redacted>".into());
                    *count += 1;
                } else {
                    redact_into(entry, count);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redact_into(item, count);
            }
        }
        _ => {}
    }
}

/// One bundle under construction.
#[derive(Debug, Default)]
pub struct Bundle {
    entries: Vec<(String, Vec<u8>)>,
    redactions: usize,
}

impl Bundle {
    pub fn new() -> Bundle {
        Bundle::default()
    }

    /// Add one member. Refuses a name outside [`ALLOWLIST`] and refuses to grow
    /// past [`CAP_BYTES`], naming both in the error.
    pub fn add(&mut self, name: &str, bytes: Vec<u8>) -> Result<()> {
        if !is_allowlisted(name) {
            bail!(
                "refusing to add {name} to a support bundle: it is not in the allowlist ({})",
                ALLOWLIST.join(", ")
            );
        }
        let total = self.total().saturating_add(bytes.len() as u64);
        if total > CAP_BYTES {
            bail!(
                "refusing to add {name}: the support bundle would be {total} bytes, over the \
                 {CAP_BYTES}-byte cap"
            );
        }
        self.entries.push((name.to_string(), bytes));
        Ok(())
    }

    /// Add a JSON document with every sensitive value redacted.
    pub fn add_json(&mut self, name: &str, mut value: Value) -> Result<()> {
        self.redactions += redact(&mut value);
        let mut bytes = serde_json::to_vec_pretty(&value)?;
        bytes.push(b'\n');
        self.add(name, bytes)
    }

    pub fn add_text(&mut self, name: &str, text: &str) -> Result<()> {
        self.add(name, text.as_bytes().to_vec())
    }

    /// Uncompressed content size.
    pub fn total(&self) -> u64 {
        self.entries.iter().map(|(_, bytes)| bytes.len() as u64).sum()
    }

    pub fn entries(&self) -> &[(String, Vec<u8>)] {
        &self.entries
    }

    pub fn redactions(&self) -> usize {
        self.redactions
    }
}

/// Refuse an output path that would write the bundle into the state tree's
/// owner-data or secret subtrees, or over a symlink. The reason is printed by
/// the caller.
pub fn refuse_output(paths: &Paths, out: &Path) -> Result<()> {
    if out.components().any(|part| matches!(part, Component::ParentDir)) {
        bail!(
            "refusing --out {}: a support bundle path must not contain `..`",
            out.display()
        );
    }
    let protected = [
        paths.data(),
        paths.logs(),
        paths.audit(),
        paths.jobs(),
        paths.backups(),
        paths.trust(),
        paths.state(),
        paths.run(),
    ];
    for root in protected {
        if out.starts_with(&root) {
            bail!(
                "refusing --out {}: {} is excluded from the support-bundle allowlist \
                 (it holds owner data, logs, keys or transaction scratch)",
                out.display(),
                root.display()
            );
        }
    }
    if fs::symlink_metadata(out).map(|meta| meta.file_type().is_symlink()).unwrap_or(false) {
        bail!(
            "refusing --out {}: it is a symlink, and a bundle must not be written through one",
            out.display()
        );
    }
    Ok(())
}

/// Build and write one bundle. Nothing partial survives a failure: the archive
/// is written beside the destination and renamed into place.
pub fn write(paths: &Paths, out: &Path) -> Result<BundleReport> {
    refuse_output(paths, out)?;
    let mut bundle = Bundle::new();
    bundle.add_json("health.json", health_document(paths)?)?;
    bundle.add_json("self-status.json", self_status(paths))?;
    bundle.add_json("packages.json", packages(paths)?)?;
    bundle.add_json("audit.json", audit::report(paths, audit::DEFAULT_LIMIT))?;
    bundle.add_json("receipt.json", last_receipt(paths))?;
    bundle.add_json("recovery.json", recovery(paths)?)?;
    bundle.add_json("netpolicy.json", netpolicy(paths))?;
    bundle.add_json("manifests.json", manifests(paths)?)?;
    bundle.add_text("ss.txt", &ss_output())?;
    let entries: Vec<Value> = bundle
        .entries()
        .iter()
        .map(|(name, bytes)| {
            json!({
                "name": name,
                "bytes": bytes.len(),
                "sha256": sha256_bytes(bytes),
            })
        })
        .collect();
    let manifest = json!({
        "schema": 1,
        "created": crate::util::now_epoch(),
        "tool": "scourge-pkg",
        "tool_version": crate::PLATFORM_VERSION,
        "cap_bytes": CAP_BYTES,
        "allowlist": ALLOWLIST,
        "excluded": EXCLUDED
            .iter()
            .map(|(path, reason)| json!({"path": path, "reason": reason}))
            .collect::<Vec<Value>>(),
        "entries": entries,
        "redactions": bundle.redactions(),
    });
    bundle.add_json("bundle.json", manifest)?;

    let archive = tar_gz(bundle.entries());
    if archive.len() as u64 > CAP_BYTES {
        bail!(
            "refusing to write {} bytes for {}: over the {CAP_BYTES}-byte support-bundle cap",
            archive.len(),
            out.display()
        );
    }
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
    }
    let temp = PathBuf::from(format!("{}.tmp-{}", out.display(), std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .with_context(|| format!("cannot create {}", temp.display()))?;
        file.write_all(&archive)
            .with_context(|| format!("cannot write {}", temp.display()))?;
        file.sync_all()
            .with_context(|| format!("cannot fsync {}", temp.display()))?;
        drop(file);
        fs::rename(&temp, out)
            .with_context(|| format!("cannot move {} to {}", temp.display(), out.display()))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return Err(result.unwrap_err());
    }
    Ok(BundleReport {
        path: out.to_path_buf(),
        bytes: archive.len() as u64,
        sha256: sha256_bytes(&archive),
        entries: bundle
            .entries()
            .iter()
            .map(|(name, bytes)| (name.clone(), bytes.len() as u64))
            .collect(),
        redactions: bundle.redactions(),
    })
}

/// The `/health` document. Shared by the HTTP route and the bundle so the two
/// cannot drift.
pub fn health_document(paths: &Paths) -> Result<Value> {
    let marker = crate::guard::RecoveryMarker::load(paths);
    let pending = crate::transaction::pending_transaction(paths)?;
    let trail = audit::status(paths);
    Ok(json!({
        "ok": marker.is_none() && pending.is_none(),
        "version": crate::PLATFORM_VERSION,
        "package_mode": Config::load(paths)?.package_mode,
        "state_revision": paths.registry_rev()?,
        "recovery": marker.as_ref().map(|m| m.reason.clone()),
        "recovery_attempts": marker.as_ref().map(|m| m.attempts),
        "repair": crate::guard::REPAIR_COMMAND,
        "pending_transaction": pending,
        "fence": crate::upgrade::fence_held(paths),
        "audit": if trail.degraded() { audit::DEGRADED } else { audit::OK },
    }))
}

fn self_status(paths: &Paths) -> Value {
    serde_json::to_value(crate::manager::status(paths)).unwrap_or(Value::Null)
}

fn packages(paths: &Paths) -> Result<Value> {
    Ok(serde_json::to_value(
        crate::transaction::Engine::new(paths).list()?,
    )?)
}

fn last_receipt(paths: &Paths) -> Value {
    fs::read(paths.receipts().join("last.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

fn recovery(paths: &Paths) -> Result<Value> {
    let read_doc = |path: &Path| -> Value {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null)
    };
    let trail = audit::status(paths);
    Ok(json!({
        "recovery_marker": crate::guard::RecoveryMarker::load(paths),
        "pending_transaction": crate::transaction::pending_transaction(paths)?,
        "fence": crate::upgrade::fence_held(paths),
        "journal": crate::upgrade::load_journal(paths)?,
        "degraded": read_doc(&paths.manager_degraded()),
        "health_record": read_doc(&paths.manager_health()),
        "audit": if trail.degraded() { json!(trail) } else { Value::Null },
    }))
}

fn netpolicy(paths: &Paths) -> Value {
    let report = crate::netpolicy::load_report(paths);
    json!({
        "table": crate::netpolicy::TABLE,
        "ruleset_applied": report.as_ref().map(|r| r.ruleset_applied).unwrap_or(false),
        "audit_clean": report.as_ref().map(|r| r.audit_clean()).unwrap_or(false),
        "report": report,
    })
}

/// Every installed package's manifest digest. Digests only: no payload paths,
/// no file bytes, no owner data.
fn manifests(paths: &Paths) -> Result<Value> {
    let mut rows: Vec<Value> = Vec::new();
    for installed in Installed::all(paths)? {
        let mut row = Map::new();
        row.insert("id".into(), json!(installed.id));
        row.insert("version".into(), json!(installed.version));
        row.insert("manifest_sha256".into(), json!(installed.manifest_sha256));
        row.insert("installed_at".into(), json!(installed.installed_at));
        row.insert("files".into(), json!(installed.files.len()));
        rows.push(Value::Object(row));
    }
    rows.sort_by(|left, right| {
        left["id"]
            .as_str()
            .unwrap_or("")
            .cmp(right["id"].as_str().unwrap_or(""))
    });
    Ok(json!({"schema": 1, "packages": rows}))
}

/// The live listener table, bounded. A host without `ss` records the reason
/// instead of failing the bundle.
fn ss_output() -> String {
    let binary = std::env::var_os(SS_ENV).unwrap_or_else(|| "ss".into());
    let output = match Command::new(&binary).args(["-tulpn"]).output() {
        Ok(output) => output,
        Err(error) => {
            return format!(
                "ss unavailable: {error} (set {SS_ENV} to name the binary)\n"
            )
        }
    };
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    if text.len() > SS_MAX_BYTES {
        text.truncate(SS_MAX_BYTES);
        text.push_str("\n[truncated]\n");
    }
    text
}

// ---------------------------------------------------------------------------
// Archive writer
// ---------------------------------------------------------------------------

/// tar (ustar) around the members, then gzip with stored DEFLATE blocks.
fn tar_gz(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut tar = Vec::new();
    for (name, bytes) in entries {
        let mut header = [0u8; 512];
        let put = |header: &mut [u8; 512], at: usize, field: &[u8]| {
            header[at..at + field.len()].copy_from_slice(field);
        };
        put(&mut header, 0, name.as_bytes());
        put(&mut header, 100, &octal(0o644, 8));
        put(&mut header, 108, &octal(0, 8));
        put(&mut header, 116, &octal(0, 8));
        put(&mut header, 124, &octal(bytes.len() as u64, 12));
        put(&mut header, 136, &octal(0, 12));
        // The checksum field is spaces while it is summed, then written.
        for byte in header.iter_mut().skip(148).take(8) {
            *byte = b' ';
        }
        put(&mut header, 156, b"0");
        put(&mut header, 257, b"ustar\0");
        put(&mut header, 263, b"00");
        put(&mut header, 265, b"root");
        put(&mut header, 297, b"root");
        put(&mut header, 329, &octal(0, 8));
        put(&mut header, 337, &octal(0, 8));
        let checksum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        put(&mut header, 148, &octal_checksum(checksum));
        tar.extend_from_slice(&header);
        tar.extend_from_slice(bytes);
        let pad = (512 - bytes.len() % 512) % 512;
        tar.extend(std::iter::repeat(0u8).take(pad));
    }
    // Two zero blocks end the archive.
    tar.extend(std::iter::repeat(0u8).take(1024));
    gzip_stored(&tar)
}

/// `width - 1` octal digits and a NUL, the ustar numeric encoding.
fn octal(value: u64, width: usize) -> Vec<u8> {
    let text = format!("{value:0digits$o}", digits = width - 1);
    let mut out: Vec<u8> = text.bytes().take(width - 1).collect();
    out.resize(width - 1, b'0');
    out.push(0);
    out
}

/// The checksum field is six octal digits, a NUL and a space.
fn octal_checksum(value: u32) -> Vec<u8> {
    let mut out = format!("{value:06o}").into_bytes();
    out.truncate(6);
    out.push(0);
    out.push(b' ');
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (index, slot) in table.iter_mut().enumerate() {
        let mut value = index as u32;
        for _ in 0..8 {
            value = if value & 1 != 0 {
                0xEDB8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
        }
        *slot = value;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for byte in data {
        crc = table[((crc ^ u32::from(*byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

/// A valid gzip stream whose DEFLATE payload is stored blocks. Stored blocks
/// need no dictionary or Huffman table, so the writer stays dependency-free and
/// the output is still something every `gzip`/`tar` reads.
fn gzip_stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + data.len() / 512 + 64);
    // magic, CM=deflate, FLG=0, MTIME=0, XFL=0, OS=unknown
    out.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0xff]);
    let mut chunks = data.chunks(65_535).peekable();
    if data.is_empty() {
        out.extend_from_slice(&[0x01, 0x00, 0x00, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        let last = chunks.peek().is_none();
        out.push(if last { 0x01 } else { 0x00 });
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&crc32(data).to_le_bytes());
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> Paths {
        let dir = std::env::temp_dir().join(format!(
            "scourge-support-{name}-{}-{}",
            std::process::id(),
            crate::util::now_epoch()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let paths = Paths::for_test(&dir);
        paths.ensure_dirs().unwrap();
        paths
    }

    /// Minimal ustar reader: member names and bytes.
    fn untar(archive: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        let mut at = 0;
        while at + 512 <= archive.len() {
            let header = &archive[at..at + 512];
            if header.iter().all(|byte| *byte == 0) {
                break;
            }
            let name = String::from_utf8_lossy(&header[0..100])
                .trim_end_matches('\0')
                .to_string();
            let size_text = String::from_utf8_lossy(&header[124..136]);
            let size = u64::from_str_radix(size_text.trim_end_matches('\0').trim(), 8).unwrap();
            at += 512;
            out.push((name, archive[at..at + size as usize].to_vec()));
            at += size as usize;
            at += (512 - size as usize % 512) % 512;
        }
        out
    }

    #[test]
    fn a_name_outside_the_allowlist_is_refused_with_a_reason() {
        let mut bundle = Bundle::new();
        let error = bundle
            .add("rw_data/scourge/data/owner.txt", b"owner".to_vec())
            .unwrap_err();
        let message = format!("{error:#}");
        assert!(message.contains("not in the allowlist"), "{message}");
        assert!(message.contains("owner.txt"), "{message}");
        assert!(bundle.entries().is_empty());
    }

    #[test]
    fn an_over_cap_member_is_refused_and_nothing_is_written() {
        let mut bundle = Bundle::new();
        let error = bundle
            .add("ss.txt", vec![b'x'; CAP_BYTES as usize + 1])
            .unwrap_err();
        assert!(format!("{error:#}").contains("over the 8388608-byte cap"));
        assert!(bundle.entries().is_empty());
    }

    #[test]
    fn sensitive_values_are_redacted_and_counted() {
        let mut value = json!({
            "wifi_passphrase": "correct horse",
            "nested": {"token": "abc", "keep": "visible"},
            "list": [{"password": "hunter2"}],
        });
        assert_eq!(redact(&mut value), 3);
        assert_eq!(value["wifi_passphrase"], "<redacted>");
        assert_eq!(value["nested"]["token"], "<redacted>");
        assert_eq!(value["nested"]["keep"], "visible");
        assert_eq!(value["list"][0]["password"], "<redacted>");
    }

    #[test]
    fn the_archive_round_trips_and_holds_only_allowlisted_members() {
        let mut bundle = Bundle::new();
        bundle.add_json("health.json", json!({"ok": true})).unwrap();
        bundle.add_text("ss.txt", "udp 0 0 127.0.0.1:53 0.0.0.0:*\n").unwrap();
        let archive = tar_gz(bundle.entries());
        // gzip magic, then read the tar back.
        assert_eq!(&archive[0..2], &[0x1f, 0x8b]);
        let members = untar(&decompress_stored(&archive));
        let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, vec!["health.json", "ss.txt"]);
        for (name, _) in &members {
            assert!(is_allowlisted(name), "{name}");
        }
    }

    #[test]
    fn output_inside_owner_data_is_refused() {
        let paths = root("out-refusal");
        let out = paths.data().join("bundle.tar.gz");
        let error = refuse_output(&paths, &out).unwrap_err();
        assert!(format!("{error:#}").contains("excluded"));
        // The throwaway root itself is a fine place.
        refuse_output(&paths, &paths.root.join("bundle.tar.gz")).unwrap();
    }

    /// Inflate a stream this module wrote: a gzip header, stored blocks, then
    /// the CRC and size trailers. Used only by the test above.
    fn decompress_stored(archive: &[u8]) -> Vec<u8> {
        assert_eq!(&archive[0..2], &[0x1f, 0x8b]);
        assert_eq!(archive[2], 0x08, "deflate");
        let mut at = 10;
        let mut out = Vec::new();
        loop {
            let header = archive[at];
            at += 1;
            assert_eq!(header & 0b110, 0, "a stored block has no extra bits");
            let len = u16::from_le_bytes([archive[at], archive[at + 1]]) as usize;
            at += 4;
            out.extend_from_slice(&archive[at..at + len]);
            at += len;
            if header & 1 == 1 {
                break;
            }
        }
        assert_eq!(
            u32::from_le_bytes([archive[at], archive[at + 1], archive[at + 2], archive[at + 3]]),
            crc32(&out)
        );
        out
    }
}
