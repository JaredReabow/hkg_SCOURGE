// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Hash-gated built-in operations. These are the only code paths allowed to
//! touch the platform updater binaries and `/etc/smack_setup.sh`.

use crate::gates::Gates;
use crate::transaction::{Expected, Mutation};
use crate::util::{resolve_in_root, sha256_bytes, sha256_file};
use anyhow::{bail, Context, Result};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[derive(Debug, Clone)]
pub struct BuiltinOutcome {
    pub mutations: Vec<Mutation>,
    pub notes: Vec<String>,
}

pub fn supported(name: &str, version: u32) -> bool {
    matches!(
        (name, version),
        ("update-gates", 1) | ("smack-permissive", 1)
    )
}

pub fn mutations(
    name: &str,
    version: u32,
    gates: &Gates,
    fs_root: &Path,
) -> Result<BuiltinOutcome> {
    match (name, version) {
        ("update-gates", 1) => update_gates(gates, fs_root),
        ("smack-permissive", 1) => smack_permissive(gates, fs_root),
        _ => bail!("unsupported built-in operation {name}@{version}"),
    }
}

fn update_gates(gates: &Gates, fs_root: &Path) -> Result<BuiltinOutcome> {
    let mut mutations = Vec::new();
    let mut notes = Vec::new();
    for gate in gates.ordered_binaries() {
        let host = resolve_in_root(fs_root, &gate.path)?;
        let meta = fs::symlink_metadata(&host)
            .with_context(|| format!("missing platform binary {}", gate.path))?;
        if !meta.file_type().is_file() {
            bail!("{} is not a regular file", gate.path);
        }
        if meta.len() != gate.size {
            bail!(
                "{} has size {} (want {}); this is not the pinned 260128 binary",
                gate.path,
                meta.len(),
                gate.size
            );
        }
        let current = fs::read(&host)
            .with_context(|| format!("cannot read {}", gate.path))?;
        let current_sha = sha256_bytes(&current);
        if current_sha == gate.patched_sha256 {
            notes.push(format!("{}: already patched", gate.label));
            continue;
        }
        if current_sha != gate.stock_sha256 {
            bail!(
                "{} has unknown bytes (sha256 {}); neither stock nor the pinned patched state",
                gate.path,
                current_sha
            );
        }
        let mut data = current;
        let stub = hex::decode(&gate.stub_hex)
            .with_context(|| format!("{}: bad stub hex", gate.label))?;
        for patch in &gate.patches {
            let expect = hex::decode(&patch.expect_hex)
                .with_context(|| format!("{}: bad expect hex", patch.name))?;
            let start = patch.offset as usize;
            let end = start + expect.len();
            if end > data.len() {
                bail!("{}: patch {} is outside the file", gate.label, patch.name);
            }
            if data[start..end] != expect {
                bail!(
                    "{}: unexpected bytes at {} ({})",
                    gate.label,
                    patch.offset,
                    patch.name
                );
            }
            data[start..start + stub.len()].copy_from_slice(&stub);
        }
        let result_sha = sha256_bytes(&data);
        if result_sha != gate.patched_sha256 {
            bail!(
                "{}: patched result hash {} does not match the pinned {}",
                gate.label,
                result_sha,
                gate.patched_sha256
            );
        }
        notes.push(format!("{}: apply {} stubs", gate.label, gate.patches.len()));
        mutations.push(Mutation {
            destination: gate.path.clone(),
            expected: Expected::Sha256 { value: gate.stock_sha256.clone() },
            result_sha256: Some(result_sha),
            contents: Some(data),
            mode: meta.mode() & 0o7777,
            uid: meta.uid(),
            gid: meta.gid(),
            preserve_xattrs: true,
            xattr_source: None,
            description: format!(
                "{} ({} stubs, {})",
                gate.label,
                gate.patches.len(),
                gate.patched_sha256.chars().take(12).collect::<String>()
            ),
            remove: false,
        });
    }
    Ok(BuiltinOutcome { mutations, notes })
}

fn patched_smack(gates: &Gates, stock: &str) -> Result<(Vec<u8>, String)> {
    let mut text = stock.to_string();
    for replacement in &gates.smack_permissive.replacements {
        let n = text.matches(&replacement.old).count();
        if n != 1 {
            bail!(
                "SMACK anchor {:?} occurs {} times (want 1)",
                replacement.label,
                n
            );
        }
        text = text.replacen(&replacement.old, &replacement.new, 1);
    }
    if !text.contains("/etc/smack_permissive") {
        bail!("SMACK patch did not install the flag reference");
    }
    let bytes = text.into_bytes();
    let sha = sha256_bytes(&bytes);
    Ok((bytes, sha))
}

fn smack_permissive(gates: &Gates, fs_root: &Path) -> Result<BuiltinOutcome> {
    let gate = &gates.smack_permissive;
    let script_host = resolve_in_root(fs_root, &gate.script)?;
    let meta = fs::symlink_metadata(&script_host)
        .with_context(|| format!("missing {}", gate.script))?;
    if !meta.file_type().is_file() {
        bail!("{} is not a regular file", gate.script);
    }
    let stock = fs::read_to_string(&script_host)
        .with_context(|| format!("cannot read {}", gate.script))?;
    let current_sha = sha256_bytes(stock.as_bytes());
    let already_patched = gate
        .replacements
        .iter()
        .all(|r| stock.contains(&r.new))
        && stock.contains("/etc/smack_permissive");

    let mut mutations = Vec::new();
    let mut notes = Vec::new();
    if already_patched {
        notes.push("smack_setup.sh: already patched".to_string());
    } else {
        if !gate.provisioned {
            bail!(
                "DeSMACK gates are not provisioned: rebuild with \
                 tools/gen_update_gates.py --stock-tar <owner stock tar>"
            );
        }
        let stock_sha = gate
            .stock_sha256
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing SMACK stock hash"))?;
        if &current_sha == stock_sha {
            let (patched, patched_sha) = patched_smack(gates, &stock)?;
            notes.push("smack_setup.sh: apply DeSMACK flag".to_string());
            mutations.push(Mutation {
                destination: gate.script.clone(),
                expected: Expected::Sha256 { value: stock_sha.clone() },
                result_sha256: Some(patched_sha),
                contents: Some(patched),
                mode: meta.mode() & 0o7777,
                uid: meta.uid(),
                gid: meta.gid(),
                preserve_xattrs: true,
                xattr_source: None,
                description: "smack_setup.sh DeSMACK patch".to_string(),
                remove: false,
            });
        } else {
            bail!(
                "{} has unknown bytes (sha256 {}); neither stock nor the pinned patched state",
                gate.script,
                current_sha
            );
        }
    }

    let flag_host = resolve_in_root(fs_root, &gate.flag)?;
    if flag_host.exists() {
        let current = fs::read_to_string(&flag_host)?;
        if current != gate.flag_text {
            bail!(
                "{} exists with unexpected content; refusing to overwrite it",
                gate.flag
            );
        }
        notes.push("/etc/smack_permissive: already present".to_string());
    } else {
        notes.push("/etc/smack_permissive: create".to_string());
        mutations.push(Mutation {
            destination: gate.flag.clone(),
            expected: Expected::Absent,
            result_sha256: Some(sha256_bytes(gate.flag_text.as_bytes())),
            contents: Some(gate.flag_text.as_bytes().to_vec()),
            mode: 0o644,
            uid: 0,
            gid: 0,
            preserve_xattrs: false,
            xattr_source: None,
            description: "DeSMACK flag".to_string(),
            remove: false,
        });
    }
    Ok(BuiltinOutcome { mutations, notes })
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VerifyItem {
    pub name: String,
    pub status: String,
    pub detail: String,
}

pub fn verify(name: &str, version: u32, gates: &Gates, fs_root: &Path) -> Result<Vec<VerifyItem>> {
    match (name, version) {
        ("update-gates", 1) => {
            let mut out = Vec::new();
            for gate in gates.ordered_binaries() {
                let host = resolve_in_root(fs_root, &gate.path)?;
                let status = if !host.exists() {
                    "missing".to_string()
                } else {
                    match sha256_file(&host) {
                        Ok(sha) if sha == gate.patched_sha256 => "ok".to_string(),
                        Ok(sha) if sha == gate.stock_sha256 => "stock".to_string(),
                        Ok(sha) => format!("unknown ({})", &sha[..12.min(sha.len())]),
                        Err(e) => format!("unreadable: {e}"),
                    }
                };
                out.push(VerifyItem {
                    name: gate.path.clone(),
                    status,
                    detail: gate.label.clone(),
                });
            }
            Ok(out)
        }
        ("smack-permissive", 1) => {
            let gate = &gates.smack_permissive;
            let mut out = Vec::new();
            if !gate.provisioned {
                let script_host = resolve_in_root(fs_root, &gate.script)?;
                let script_status = if !script_host.exists() {
                    "missing".to_string()
                } else {
                    let text = fs::read_to_string(&script_host)?;
                    let patched = gate
                        .replacements
                        .iter()
                        .all(|r| text.contains(&r.new))
                        && text.contains("/etc/smack_permissive");
                    let stock = gate.replacements.iter().all(|r| text.contains(&r.old));
                    if patched {
                        "ok-anchors".to_string()
                    } else if stock {
                        "stock".to_string()
                    } else {
                        "unknown".to_string()
                    }
                };
                out.push(VerifyItem {
                    name: gate.script.clone(),
                    status: script_status,
                    detail: "DeSMACK anchors (stock hash not recorded; build-time generation pending)".into(),
                });
                let flag_host = resolve_in_root(fs_root, &gate.flag)?;
                let flag_status = if !flag_host.exists() {
                    "missing".to_string()
                } else if fs::read_to_string(&flag_host)? == gate.flag_text {
                    "ok".to_string()
                } else {
                    "unknown".to_string()
                };
                out.push(VerifyItem {
                    name: gate.flag.clone(),
                    status: flag_status,
                    detail: "DeSMACK flag".into(),
                });
                return Ok(out);
            }
            let script_host = resolve_in_root(fs_root, &gate.script)?;
            let status = if !script_host.exists() {
                "missing".to_string()
            } else {
                let text = fs::read_to_string(&script_host)?;
                let sha = sha256_bytes(text.as_bytes());
                let patched_marker = gate
                    .replacements
                    .iter()
                    .all(|r| text.contains(&r.new))
                    && text.contains("/etc/smack_permissive");
                if patched_marker {
                    "ok".to_string()
                } else if Some(&sha) == gate.stock_sha256.as_ref() {
                    "stock".to_string()
                } else {
                    "unknown".to_string()
                }
            };
            out.push(VerifyItem {
                name: gate.script.clone(),
                status,
                detail: "DeSMACK script".into(),
            });
            let flag_host = resolve_in_root(fs_root, &gate.flag)?;
            let flag_status = if !flag_host.exists() {
                "missing".to_string()
            } else if fs::read_to_string(&flag_host)? == gate.flag_text {
                "ok".to_string()
            } else {
                "unknown".to_string()
            };
            out.push(VerifyItem {
                name: gate.flag.clone(),
                status: flag_status,
                detail: "DeSMACK flag".into(),
            });
            Ok(out)
        }
        _ => bail!("unsupported built-in operation {name}@{version}"),
    }
}

/// Read-only probe used by the SCOURGE diagnostics page. It does not change
/// SMACK state; it records the observed kernel values.
pub fn smack_probe() -> Result<Vec<(String, String)>> {
    use std::process::Command;
    let mut out = Vec::new();
    for path in [
        "/sys/fs/smackfs/bringup-switch",
        "/sys/fs/smackfs/onlycap",
    ] {
        let value = fs::read_to_string(path)
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|e| format!("unavailable: {e}"));
        out.push((path.to_string(), value));
    }
    out.push((
        "/etc/smack_permissive".to_string(),
        if Path::new("/etc/smack_permissive").exists() {
            "present".to_string()
        } else {
            "absent".to_string()
        },
    ));
    // The docs/17 inline check on a private temp file. It does not touch a
    // vehicle or a system file; it records whether the label-write path works.
    let probe = std::env::temp_dir().join(format!(
        "scourge-smack-probe-{}",
        std::process::id()
    ));
    let _ = fs::remove_file(&probe);
    if fs::write(&probe, b"probe\n").is_ok() {
        let run = |program: &str, args: &[&str]| -> String {
            match Command::new(program).args(args).arg(&probe).output() {
                Ok(o) if o.status.success() => {
                    let text = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if text.is_empty() {
                        "ok".to_string()
                    } else {
                        text
                    }
                }
                Ok(o) => format!(
                    "failed: {}",
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
                Err(e) => format!("unavailable: {e}"),
            }
        };
        out.push(("chsmack_write".into(), run("chsmack", &["-a", "Stage4Probe"])));
        out.push(("chsmack_read".into(), run("chsmack", &[])));
        out.push((
            "setfattr".into(),
            run("setfattr", &["-n", "security.SMACK64", "-v", "Stage4Probe"]),
        ));
        let _ = fs::remove_file(&probe);
    } else {
        out.push(("probe_file".into(), "unavailable".into()));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::{BinaryGate, Gates, Limits, Patch, SmackGate, SmackReplacement};
    use std::path::PathBuf;
    use crate::util;

    fn temp_root() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-builtin-test-{}-{}-{}",
            std::process::id(),
            util::now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn tiny_gates() -> Gates {
        let stock = b"0123456789ABCDEF".to_vec();
        // Patch bytes 4..7 with 31 c0 c3.
        let mut patched = stock.clone();
        patched[4..7].copy_from_slice(&[0x31, 0xc0, 0xc3]);
        Gates {
            schema: 1,
            firmware: "TEST".into(),
            generated_by: "test".into(),
            binary_order: vec!["launcher".into()],
            binaries: vec![BinaryGate {
                kind: "launcher".into(),
                label: "Test".into(),
                path: "/app/bin/AppLauncher".into(),
                size: stock.len() as u64,
                stock_sha256: sha256_bytes(&stock),
                patched_sha256: sha256_bytes(&patched),
                stub_hex: "31c0c3".into(),
                patches: vec![Patch {
                    name: "p".into(),
                    offset: 4,
                    expect_hex: hex::encode(&stock[4..7]),
                }],
            }],
            smack_permissive: SmackGate {
                script: "/etc/smack_setup.sh".into(),
                flag: "/etc/smack_permissive".into(),
                flag_text: "flag\n".into(),
                stock_sha256: Some(sha256_bytes(b"echo Privileged\n")),
                provisioned: true,
                replacements: vec![SmackReplacement {
                    label: "onlycap".into(),
                    old: "echo Privileged\n".into(),
                    new: "if [ -f /etc/smack_permissive ]; then printf '-' > /dev/null; fi\n".into(),
                }],
            },
            limits: Limits {
                max_payload_file_bytes: 1024,
                max_total_backup_bytes: 4096,
                free_space_margin_bytes: 0,
            },
        }
    }

    #[test]
    fn update_gates_patches_and_is_idempotent() {
        let root = temp_root();
        let gate = tiny_gates();
        let dest = root.join("app/bin/AppLauncher");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, b"0123456789ABCDEF").unwrap();
        let out = mutations("update-gates", 1, &gate, &root).unwrap();
        assert_eq!(out.mutations.len(), 1);
        let m = &out.mutations[0];
        assert_eq!(m.contents.as_ref().unwrap(), b"0123\x31\xc0\xc3789ABCDEF");
        // Apply the mutation by hand, then require the operation to no-op.
        fs::write(&dest, m.contents.as_ref().unwrap()).unwrap();
        let out2 = mutations("update-gates", 1, &gate, &root).unwrap();
        assert!(out2.mutations.is_empty());
        assert!(out2.notes.iter().any(|n| n.contains("already patched")));
    }

    #[test]
    fn unknown_binary_bytes_abort() {
        let root = temp_root();
        let gate = tiny_gates();
        let dest = root.join("app/bin/AppLauncher");
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::write(&dest, b"XXXXXXXXXXXXXXXX").unwrap();
        assert!(mutations("update-gates", 1, &gate, &root).is_err());
    }

    #[test]
    fn unprovisioned_smack_refuses() {
        let root = temp_root();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/smack_setup.sh"), b"echo Privileged\n").unwrap();
        let mut gate = tiny_gates();
        gate.smack_permissive.provisioned = false;
        let err = mutations("smack-permissive", 1, &gate, &root).unwrap_err();
        assert!(err.to_string().contains("not provisioned"), "{err:#}");
    }
}
