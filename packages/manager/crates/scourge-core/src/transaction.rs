// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Transaction planning, journaling, apply, recovery and removal.

use crate::builtin;
use crate::gates::Gates;
use crate::manifest::{
    Bundle, FileSpec, MicomRequest, PriorState, ServiceSpec, ServiceStart, SCHEMA_2,
};
use crate::state::{
    backup_path, default_packages, new_transaction_id, Config, FileRecord, Installed,
    OperationRecord, Paths, Receipt,
};
use crate::util::{
    self, atomic_write, copy_file_with_metadata, exclusive_lock, free_space, read_bytes,
    reject_symlink_destination, remount_root_rw, sha256_bytes, sha256_file,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Expected {
    Absent,
    Sha256 { value: String },
}

impl Expected {
    pub fn describe(&self) -> String {
        match self {
            Expected::Absent => "absent".into(),
            Expected::Sha256 { value } => format!("sha256:{}", &value[..12.min(value.len())]),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Mutation {
    pub destination: String,
    pub expected: Expected,
    pub result_sha256: Option<String>,
    #[serde(skip)]
    pub contents: Option<Vec<u8>>,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub preserve_xattrs: bool,
    pub description: String,
    #[serde(skip)]
    pub remove: bool,
}

/// A concrete, previewable plan. Apply consent (Phase 1B) is keyed by
/// `accepted_warning_ids`; there is deliberately no `accept_warnings` alias.
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub manifest_sha256: String,
    pub protected: bool,
    pub removable: bool,
    pub requires_reboot: bool,
    pub provenance: String,
    pub mutations: Vec<Mutation>,
    pub services: Vec<ServiceSpec>,
    pub operations: Vec<String>,
    pub notes: Vec<String>,
    pub micom: Vec<MicomRequest>,
}

#[derive(Debug, Serialize)]
pub struct PlanView<'a> {
    pub id: &'a str,
    pub version: &'a str,
    pub display_name: &'a str,
    pub protected: bool,
    pub removable: bool,
    pub requires_reboot: bool,
    pub provenance: &'a str,
    pub operations: &'a [String],
    pub notes: &'a [String],
    pub micom: &'a [MicomRequest],
    pub files: Vec<PlanFileView<'a>>,
}

#[derive(Debug, Serialize)]
pub struct PlanFileView<'a> {
    pub destination: &'a str,
    pub action: &'static str,
    pub expected: String,
    pub result: Option<&'a str>,
    pub description: &'a str,
}

impl Plan {
    pub fn view(&self) -> PlanView<'_> {
        PlanView {
            id: &self.id,
            version: &self.version,
            display_name: &self.display_name,
            protected: self.protected,
            removable: self.removable,
            requires_reboot: self.requires_reboot,
            provenance: &self.provenance,
            operations: &self.operations,
            notes: &self.notes,
            micom: &self.micom,
            files: self
                .mutations
                .iter()
                .map(|m| PlanFileView {
                    destination: &m.destination,
                    action: if m.remove { "remove" } else { "write" },
                    expected: m.expected.describe(),
                    result: m.result_sha256.as_deref(),
                    description: &m.description,
                })
                .collect(),
        }
    }

    pub fn summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "{} {} ({})\n",
            self.display_name, self.version, self.id
        ));
        out.push_str(&format!(
            "class: {}  protected: {}  removable: {}  reboot: {}\n",
            self.provenance, self.protected, self.removable, self.requires_reboot
        ));
        if !self.operations.is_empty() {
            out.push_str(&format!("operations: {}\n", self.operations.join(", ")));
        }
        for m in &self.mutations {
            out.push_str(&format!(
                "  {} {} [{}] -> {}\n",
                if m.remove { "remove" } else { "write " },
                m.destination,
                m.expected.describe(),
                m.result_sha256
                    .as_deref()
                    .map(|s| &s[..12.min(s.len())])
                    .unwrap_or("(gone)")
            ));
        }
        for n in &self.notes {
            out.push_str(&format!("  note: {n}\n"));
        }
        if self.requires_reboot {
            out.push_str("  note: reboot required for the new binaries to take effect\n");
        }
        out
    }
}

fn version_at_least(current: &str, minimum: &str) -> bool {
    fn parts(v: &str) -> Vec<u64> {
        v.split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    }
    let a = parts(current);
    let b = parts(minimum);
    for i in 0..a.len().max(b.len()) {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x > y {
            return true;
        }
        if x < y {
            return false;
        }
    }
    true
}

fn expected_for(
    spec: &FileSpec,
    host: &Path,
    installed: Option<&Installed>,
    result_sha: &str,
) -> Result<Option<Expected>> {
    let current_sha = if host.exists() {
        Some(sha256_file(host)?)
    } else {
        None
    };
    if current_sha.as_deref() == Some(result_sha) {
        return Ok(None); // idempotent no-op
    }
    match &spec.prior {
        PriorState::Absent => {
            if current_sha.is_some() {
                bail!(
                    "{} already exists; manifest expected it to be absent",
                    spec.destination
                );
            }
            Ok(Some(Expected::Absent))
        }
        PriorState::Sha256 { value } => {
            match current_sha {
                Some(sha) if &sha == value => Ok(Some(Expected::Sha256 {
                    value: value.clone(),
                })),
                Some(sha) => bail!(
                    "{} has unexpected bytes ({}); want prior {}",
                    spec.destination,
                    sha,
                    value
                ),
                None => bail!(
                    "{} is missing; want prior {}",
                    spec.destination,
                    value
                ),
            }
        }
        PriorState::AnyOf { values } => {
            let wanted = values.join(", ");
            match current_sha {
                Some(sha) if values.iter().any(|value| value == &sha) => {
                    Ok(Some(Expected::Sha256 { value: sha }))
                }
                Some(sha) => bail!(
                    "{} has unexpected bytes ({}); want one of [{}]",
                    spec.destination,
                    sha,
                    wanted
                ),
                None => bail!(
                    "{} is missing; want one of [{}]",
                    spec.destination,
                    wanted
                ),
            }
        }
        PriorState::Installed => {
            let receipt = installed.ok_or_else(|| {
                anyhow::anyhow!(
                    "{} expects a previously installed package, but no receipt exists",
                    spec.destination
                )
            })?;
            let record = receipt.file(&spec.destination).ok_or_else(|| {
                anyhow::anyhow!(
                    "{} is not in the installed receipt for {}",
                    spec.destination,
                    receipt.id
                )
            })?;
            match current_sha {
                Some(sha) if sha == record.sha256 => Ok(Some(Expected::Sha256 {
                    value: sha,
                })),
                Some(sha) => bail!(
                    "{} has drifted ({}); receipt expects {}",
                    spec.destination,
                    sha,
                    record.sha256
                ),
                None => bail!("{} is missing; receipt expects it", spec.destination),
            }
        }
    }
}

/// Plan the protected `sigfree` platform package from the built-in gate table.
/// This is the default image package and the no-bundle path used by the USB
/// wrapper; it never accepts a payload from the stick.
pub fn sigfree_plan(gates: &Gates, paths: &Paths) -> Result<Plan> {
    let mut mutations = Vec::new();
    let mut notes = Vec::new();
    for (name, version) in [("update-gates", 1u32), ("smack-permissive", 1u32)] {
        let outcome = builtin::mutations(name, version, gates, &paths.fs_root)?;
        notes.extend(outcome.notes);
        mutations.extend(outcome.mutations);
    }
    Ok(Plan {
        id: "sigfree".into(),
        version: "1.0.0".into(),
        display_name: "Signatureless Updates + DeSMACK".into(),
        manifest_sha256: String::new(),
        protected: true,
        removable: false,
        requires_reboot: true,
        provenance: "manager".into(),
        mutations,
        services: Vec::new(),
        operations: vec!["update-gates@1".into(), "smack-permissive@1".into()],
        notes,
        micom: Vec::new(),
    })
}

pub fn build_plan(
    bundle: &Bundle,
    gates: &Gates,
    paths: &Paths,
    installed: Option<&Installed>,
) -> Result<Plan> {
    let m = &bundle.manifest;
    // Phase 1A ships the schema-2 model and validation only. Refuse to plan a
    // schema-2 bundle rather than silently ignoring system_changes, adoption,
    // relations, or tiles; the planner lands in Phase 1B.
    if m.schema >= SCHEMA_2 {
        bail!(
            "package {} uses schema {}; this manager build can validate schema 2 but its planner is not implemented yet",
            m.id,
            m.schema
        );
    }
    if !m.is_compatible(&gates.firmware) {
        bail!(
            "package {} does not list firmware {} (it lists: {})",
            m.id,
            gates.firmware,
            m.firmware.join(", ")
        );
    }
    if !m.arch.iter().any(|a| a == "x86_64") {
        bail!("package {} has no x86_64 build", m.id);
    }
    if !m.manager_min.is_empty()
        && !version_at_least(crate::PLATFORM_VERSION, &m.manager_min)
    {
        bail!(
            "package {} needs manager >= {}, this is {}",
            m.id,
            m.manager_min,
            crate::PLATFORM_VERSION
        );
    }

    let mut mutations = Vec::new();
    let mut notes = Vec::new();
    for request in &m.permissions.micom {
        notes.push(format!(
            "MICOM request: {} -> {} (owner/broker grant required)",
            request.binary,
            request.operations.join(", ")
        ));
    }
    for spec in &m.files {
        let data = bundle.payload(&spec.payload)?;
        if data.len() as u64 != spec.size {
            bail!("payload size changed while planning: {}", spec.payload);
        }
        let sha = sha256_bytes(&data);
        if sha != spec.sha256 {
            bail!("payload hash changed while planning: {}", spec.payload);
        }
        let host = paths.host(&spec.destination)?;
        let expected = match expected_for(spec, &host, installed, &sha)? {
            Some(e) => e,
            None => {
                notes.push(format!(
                    "{} already has the target bytes",
                    spec.destination
                ));
                continue;
            }
        };
        mutations.push(Mutation {
            destination: spec.destination.clone(),
            expected,
            result_sha256: Some(sha),
            contents: Some(data),
            mode: spec.mode,
            uid: spec.uid,
            gid: spec.gid,
            preserve_xattrs: spec.preserve_xattrs,
            description: format!("payload {}", spec.payload),
            remove: false,
        });
    }

    let mut operations = Vec::new();
    for op in &m.operations {
        if !builtin::supported(&op.name, op.version) {
            bail!(
                "package {} requests unsupported built-in {}@{}",
                m.id,
                op.name,
                op.version
            );
        }
        if matches!(op.name.as_str(), "update-gates" | "smack-permissive")
            && (m.id != "sigfree" || !m.protected)
        {
            bail!(
                "{} is platform-owned; only the protected sigfree package may request {}",
                op.name,
                op.name
            );
        }
        let outcome = builtin::mutations(&op.name, op.version, gates, &paths.fs_root)?;
        notes.extend(outcome.notes);
        mutations.extend(outcome.mutations);
        operations.push(format!("{}@{}", op.name, op.version));
    }

    Ok(Plan {
        id: m.id.clone(),
        version: m.version.clone(),
        display_name: if m.display_name.is_empty() {
            m.id.clone()
        } else {
            m.display_name.clone()
        },
        manifest_sha256: bundle.manifest_sha256.clone(),
        protected: m.protected,
        removable: m.removable && !m.protected,
        requires_reboot: m.requires_reboot,
        provenance: "manager".into(),
        mutations,
        services: m.services.clone(),
        operations,
        notes,
        micom: m.permissions.micom.clone(),
    })
}

#[derive(Debug, Serialize, Deserialize)]
struct JournalStep {
    seq: u64,
    destination: String,
    backup: Option<String>,
    installed_sha: Option<String>,
    created: bool,
    status: String,
}

pub struct Engine<'a> {
    pub paths: &'a Paths,
    pub no_systemd: bool,
}

impl<'a> Engine<'a> {
    pub fn new(paths: &'a Paths) -> Self {
        Engine {
            paths,
            no_systemd: std::env::var_os("SCOURGE_NO_SYSTEMD").is_some(),
        }
    }

    fn check_space(&self, plan: &Plan) -> Result<()> {
        let mut per_fs: HashMap<PathBuf, (u64, u64)> = HashMap::new();
        for m in &plan.mutations {
            let host = self.paths.host(&m.destination)?;
            let parent = host.parent().unwrap_or(&host).to_path_buf();
            let existing = fs::metadata(&host).map(|md| md.len()).unwrap_or(0);
            let need = m.contents.as_ref().map(|c| c.len() as u64).unwrap_or(0) + existing;
            let entry = per_fs.entry(parent).or_insert((0, 0));
            entry.0 = entry.0.saturating_add(need);
            entry.1 = entry.1.saturating_add(1);
        }
        for (parent, (need, inodes)) in per_fs {
            let (free, free_inodes) = free_space(&parent)?;
            if free < need {
                bail!(
                    "not enough free space for {}: need {} bytes, {} available",
                    parent.display(),
                    need,
                    free
                );
            }
            if free_inodes < inodes {
                bail!(
                    "not enough free inodes for {}: need {}, {} available",
                    parent.display(),
                    inodes,
                    free_inodes
                );
            }
        }
        Ok(())
    }

    fn write_journal(file: &mut File, step: &JournalStep) -> Result<()> {
        serde_json::to_writer(&mut *file, step)?;
        file.write_all(b"\n")?;
        file.sync_data()?;
        Ok(())
    }

    fn deactivate_services(&self, plan: &Plan) -> Result<()> {
        if self.no_systemd || plan.services.is_empty() {
            return Ok(());
        }
        let _ = run_systemctl(&["daemon-reload"]);
        for service in &plan.services {
            let _ = run_systemctl(&["stop", &service.unit]);
            if service.enable {
                let _ = run_systemctl(&["disable", &service.unit]);
            }
        }
        Ok(())
    }

    fn activate_services(&self, plan: &Plan, remove: bool) -> Result<()> {
        if self.no_systemd || plan.services.is_empty() {
            return Ok(());
        }
        run_systemctl(&["daemon-reload"])?;
        for service in &plan.services {
            if remove {
                let _ = run_systemctl(&["stop", &service.unit]);
                if service.enable {
                    run_systemctl(&["disable", &service.unit])?;
                }
            } else {
                if service.enable {
                    run_systemctl(&["enable", &service.unit])?;
                }
                match service.start {
                    Some(ServiceStart::Try) => {
                        // A try start is best-effort: a failure to become
                        // active does not roll the transaction back. Phase 1B
                        // records the failed attempt as a soft warning; this
                        // model-only phase does not add a receipt status yet.
                        let _ = run_systemctl(&["restart", &service.unit]);
                    }
                    Some(ServiceStart::Require) => {
                        run_systemctl(&["restart", &service.unit])?;
                        run_systemctl(&["is-active", "--quiet", &service.unit])?;
                    }
                    None => {}
                }
            }
        }
        Ok(())
    }

    pub fn apply(&self, plan: &Plan) -> Result<Receipt> {
        let removing = plan.provenance == "remove";
        self.paths.ensure_dirs()?;
        self.check_space(plan)?;
        let _lock = exclusive_lock(&self.paths.lock())?;
        let txn = new_transaction_id(&plan.id);
        let txn_dir = self.paths.transactions().join(&txn);
        fs::create_dir_all(&txn_dir)?;
        let plan_json = serde_json::to_vec_pretty(&plan.view())?;
        atomic_write(&txn_dir.join("plan.json"), &plan_json, 0o644, 0, 0, None)?;
        atomic_write(&txn_dir.join("pending"), b"pending\n", 0o644, 0, 0, None)?;
        let mut journal = OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(txn_dir.join("journal.jsonl"))?;
        let mount = remount_root_rw(&self.paths.fs_root)?;
        let mut applied: Vec<(Mutation, Option<PathBuf>)> = Vec::new();
        let mut records: Vec<FileRecord> = Vec::new();
        let mut seq = 0u64;
        let mut grant_changed = false;

        let result = (|| -> Result<()> {
            for m in &plan.mutations {
                let host = self.paths.host(&m.destination)?;
                reject_symlink_destination(&host)?;
                let exists = host.exists();
                let prior_sha = if exists {
                    Some(sha256_file(&host)?)
                } else {
                    None
                };
                if let Some(current) = &prior_sha {
                    if let Some(result) = &m.result_sha256 {
                        if current == result {
                            seq += 1;
                            Self::write_journal(
                                &mut journal,
                                &JournalStep {
                                    seq,
                                    destination: m.destination.clone(),
                                    backup: None,
                                    installed_sha: Some(current.clone()),
                                    created: false,
                                    status: "already-present".into(),
                                },
                            )?;
                            continue;
                        }
                    }
                    match &m.expected {
                        Expected::Absent => {
                            bail!("{} appeared while applying", m.destination)
                        }
                        Expected::Sha256 { value } if value == current => {}
                        Expected::Sha256 { value } => bail!(
                            "{} changed during the transaction (want {}, got {})",
                            m.destination,
                            value,
                            current
                        ),
                    }
                } else if matches!(m.expected, Expected::Sha256 { .. }) {
                    bail!("{} disappeared during the transaction", m.destination);
                }

                let backup = if exists {
                    let path = backup_path(
                        self.paths,
                        &plan.id,
                        &txn,
                        seq as usize,
                        &m.destination,
                    )?;
                    copy_file_with_metadata(&host, &path)?;
                    Some(path)
                } else {
                    None
                };
                seq += 1;
                if m.remove {
                    fs::remove_file(&host)
                        .with_context(|| format!("cannot remove {}", host.display()))?;
                    util::fsync_dir(host.parent().unwrap_or(&host))?;
                } else {
                    let contents = m
                        .contents
                        .as_ref()
                        .ok_or_else(|| anyhow::anyhow!("write mutation has no contents"))?;
                    let preserve = if backup.is_some() {
                        backup.as_deref()
                    } else {
                        None
                    };
                    atomic_write(
                        &host,
                        contents,
                        m.mode,
                        m.uid,
                        m.gid,
                        if m.preserve_xattrs { preserve } else { None },
                    )?;
                }
                if let Some(result) = &m.result_sha256 {
                    let got = sha256_file(&host)?;
                    if &got != result {
                        bail!(
                            "{} did not verify after write (want {}, got {})",
                            m.destination,
                            result,
                            got
                        );
                    }
                } else if host.exists() {
                    bail!("{} still exists after remove", m.destination);
                }
                Self::write_journal(
                    &mut journal,
                    &JournalStep {
                        seq,
                        destination: m.destination.clone(),
                        backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                        installed_sha: m.result_sha256.clone(),
                        created: !exists,
                        status: "applied".into(),
                    },
                )?;
                records.push(FileRecord {
                    destination: m.destination.clone(),
                    sha256: m.result_sha256.clone().unwrap_or_default(),
                    operation: if m.remove { "remove" } else { "write" }.into(),
                    prior_sha256: prior_sha,
                    backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                });
                applied.push((m.clone(), backup));
            }

            if !removing {
                let grant = crate::micom::issue(self.paths, &plan.id, &plan.micom)?;
                grant_changed = grant.changed;
                if grant.changed {
                    crate::micom::reload_broker();
                }
            }
            self.activate_services(plan, removing)?;
            if !removing && plan.micom.is_empty() {
                // A package that dropped its MICOM requests on upgrade loses
                // the grant, but only after activation has succeeded.
                if crate::micom::revoke(self.paths, &plan.id).unwrap_or(false) {
                    crate::micom::reload_broker();
                }
            }
            Ok(())
        })();

        if let Err(error) = result {
            if grant_changed {
                let _ = crate::micom::revoke(self.paths, &plan.id);
            }
            let _ = self.deactivate_services(plan);
            let _ = self.rollback(&txn_dir, &mut journal, &applied);
            let _ = mount.restore();
            let receipt = Receipt {
                status: "failed".into(),
                package: plan.id.clone(),
                version: plan.version.clone(),
                transaction: txn.clone(),
                action: "apply".into(),
                changed: Vec::new(),
                operations: plan.operations.clone(),
                requires_reboot: plan.requires_reboot,
                note: format!("rolled back: {error}"),
                finished_at: util::now_epoch(),
            };
            let _ = receipt.save(self.paths);
            return Err(error);
        }

        mount.restore()?;
        let retain = plan.removable && !removing;
        let mut receipt_files = records;
        if retain {
            let current = self.paths.backups().join(&plan.id).join("current");
            fs::create_dir_all(&current)?;
            for rec in &mut receipt_files {
                if let Some(path) = &rec.backup {
                    let src = PathBuf::from(path);
                    if src.exists() {
                        let dst = current.join(
                            src.file_name()
                                .unwrap_or_else(|| std::ffi::OsStr::new("backup")),
                        );
                        copy_file_with_metadata(&src, &dst)?;
                        rec.backup = Some(dst.to_string_lossy().to_string());
                    }
                }
            }
        } else {
            // Protected platform packages have no uninstall path; do not
            // retain a 15 MiB copy of the updater binaries. Remove
            // transactions also drop their in-flight backups after restore.
            let _ = fs::remove_dir_all(self.paths.backups().join(&plan.id).join(&txn));
            if !retain {
                for rec in &mut receipt_files {
                    rec.backup = None;
                }
            }
        }
        atomic_write(&txn_dir.join("complete"), b"complete\n", 0o644, 0, 0, None)?;
        let _ = fs::remove_file(txn_dir.join("pending"));
        let receipt = Receipt {
            status: "ok".into(),
            package: plan.id.clone(),
            version: plan.version.clone(),
            transaction: txn.clone(),
            action: if removing { "remove".into() } else { "apply".into() },
            changed: receipt_files.iter().map(|f| f.destination.clone()).collect(),
            operations: plan.operations.clone(),
            requires_reboot: plan.requires_reboot,
            note: if plan.requires_reboot {
                "installed; reboot required for replaced running binaries".into()
            } else {
                String::new()
            },
            finished_at: util::now_epoch(),
        };
        if !removing {
            let installed = Installed {
                id: plan.id.clone(),
                version: plan.version.clone(),
                display_name: plan.display_name.clone(),
                manifest_sha256: plan.manifest_sha256.clone(),
                provenance: plan.provenance.clone(),
                protected: plan.protected,
                removable: plan.removable,
                requires_reboot: plan.requires_reboot,
                installed_at: util::now_epoch(),
                files: receipt_files,
                operations: plan
                    .operations
                    .iter()
                    .filter_map(|s| {
                        let (name, version) = s.split_once('@')?;
                        Some(OperationRecord {
                            name: name.to_string(),
                            version: version.parse().ok()?,
                            result: "ok".into(),
                        })
                    })
                    .collect(),
                services: plan.services.iter().map(|s| s.unit.clone()).collect(),
                data: Vec::new(),
                micom: crate::micom::operations_for(self.paths, &plan.id).unwrap_or_default(),
            };
            installed.save(self.paths)?;
        }
        receipt.save(self.paths)?;
        Ok(receipt)
    }

    fn rollback(
        &self,
        txn_dir: &Path,
        journal: &mut File,
        applied: &[(Mutation, Option<PathBuf>)],
    ) -> Result<()> {
        for (seq, (m, backup)) in applied.iter().enumerate().rev() {
            let host = self.paths.host(&m.destination)?;
            if let Some(backup) = backup {
                if backup.exists() {
                    let data = read_bytes(backup)?;
                    let meta = fs::metadata(backup)?;
                    atomic_write(
                        &host,
                        &data,
                        meta.mode() & 0o7777,
                        meta.uid(),
                        meta.gid(),
                        Some(backup),
                    )?;
                }
            } else if host.exists() {
                fs::remove_file(&host)?;
            }
            let _ = Self::write_journal(
                journal,
                &JournalStep {
                    seq: seq as u64 + 1,
                    destination: m.destination.clone(),
                    backup: backup.as_ref().map(|p| p.to_string_lossy().to_string()),
                    installed_sha: None,
                    created: false,
                    status: "rolled-back".into(),
                },
            );
        }
        let _ = fs::remove_file(txn_dir.join("pending"));
        atomic_write(&txn_dir.join("rolled-back"), b"rolled-back\n", 0o644, 0, 0, None)?;
        Ok(())
    }

    /// Conservative recovery: any transaction with a pending marker and no
    /// completion marker is rolled back before a new transaction is allowed.
    pub fn recover(&self) -> Result<Vec<String>> {
        self.paths.ensure_dirs()?;
        let mut out = Vec::new();
        for entry in fs::read_dir(self.paths.transactions())? {
            let entry = entry?;
            let dir = entry.path();
            if !dir.is_dir() || !dir.join("pending").exists() {
                continue;
            }
            let txn = entry.file_name().to_string_lossy().to_string();
            if dir.join("complete").exists() {
                let _ = fs::remove_file(dir.join("pending"));
                continue;
            }
            let mut journal = OpenOptions::new()
                .append(true)
                .open(dir.join("journal.jsonl"))?;
            let mut steps: Vec<JournalStep> = Vec::new();
            if let Ok(text) = fs::read_to_string(dir.join("journal.jsonl")) {
                for line in text.lines() {
                    if let Ok(step) = serde_json::from_str::<JournalStep>(line) {
                        steps.push(step);
                    }
                }
            }
            for step in steps.iter().rev() {
                if step.status != "applied" {
                    continue;
                }
                let host = self.paths.host(&step.destination)?;
                if let Some(backup) = &step.backup {
                    let backup = PathBuf::from(backup);
                    if backup.exists() {
                        let data = read_bytes(&backup)?;
                        let meta = fs::metadata(&backup)?;
                        atomic_write(
                            &host,
                            &data,
                            meta.mode() & 0o7777,
                            meta.uid(),
                            meta.gid(),
                            Some(&backup),
                        )?;
                    }
                } else if host.exists() {
                    fs::remove_file(&host)?;
                }
                let _ = Self::write_journal(
                    &mut journal,
                    &JournalStep {
                        seq: step.seq,
                        destination: step.destination.clone(),
                        backup: step.backup.clone(),
                        installed_sha: None,
                        created: false,
                        status: "recovered-rollback".into(),
                    },
                );
            }
            let _ = fs::remove_file(dir.join("pending"));
            atomic_write(&dir.join("rolled-back"), b"rolled-back\n", 0o644, 0, 0, None)?;
            out.push(format!("{txn}: rolled back"));
        }
        Ok(out)
    }

    pub fn remove(&self, id: &str) -> Result<Receipt> {
        let installed = Installed::load(self.paths, id)?
            .ok_or_else(|| anyhow::anyhow!("package {id} is not installed"))?;
        if installed.protected || !installed.removable {
            bail!(
                "{} is a protected platform package; removal is not supported",
                id
            );
        }
        self.paths.ensure_dirs()?;
        let mut mutations = Vec::new();
        for file in &installed.files {
            let host = self.paths.host(&file.destination)?;
            if !host.exists() {
                bail!("{} is missing; refusing to remove", file.destination);
            }
            let current = sha256_file(&host)?;
            if current != file.sha256 {
                bail!(
                    "{} has drifted (want {}, got {}); refusing to remove",
                    file.destination,
                    file.sha256,
                    current
                );
            }
            if let Some(backup) = &file.backup {
                let backup = PathBuf::from(backup);
                if !backup.exists() {
                    bail!("backup for {} is missing; refusing to remove", file.destination);
                }
                let data = read_bytes(&backup)?;
                let meta = fs::metadata(&backup)?;
                mutations.push(Mutation {
                    destination: file.destination.clone(),
                    expected: Expected::Sha256 { value: current },
                    result_sha256: Some(sha256_bytes(&data)),
                    contents: Some(data),
                    mode: meta.mode() & 0o7777,
                    uid: meta.uid(),
                    gid: meta.gid(),
                    preserve_xattrs: true,
                    description: "restore original".into(),
                    remove: false,
                });
            } else {
                mutations.push(Mutation {
                    destination: file.destination.clone(),
                    expected: Expected::Sha256 { value: current },
                    result_sha256: None,
                    contents: None,
                    mode: 0,
                    uid: 0,
                    gid: 0,
                    preserve_xattrs: false,
                    description: "remove package-created file".into(),
                    remove: true,
                });
            }
        }
        let plan = Plan {
            id: installed.id.clone(),
            version: installed.version.clone(),
            display_name: installed.display_name.clone(),
            manifest_sha256: installed.manifest_sha256.clone(),
            protected: false,
            removable: true,
            requires_reboot: installed.requires_reboot,
            provenance: "remove".into(),
            mutations,
            services: installed
                .services
                .iter()
                .map(|unit| ServiceSpec {
                    unit: unit.clone(),
                    enable: true,
                    start: None,
                    runtime_control: false,
                })
                .collect(),
            operations: Vec::new(),
            notes: Vec::new(),
            micom: Vec::new(),
        };
        let receipt = self.apply(&plan)?;
        let _ = crate::micom::revoke(self.paths, id);
        Installed::remove_file(self.paths, id)?;
        let _ = fs::remove_dir_all(self.paths.backups().join(id));
        Ok(receipt)
    }

    pub fn verify(&self, id: &str, gates: &Gates) -> Result<Vec<builtin::VerifyItem>> {
        let installed = Installed::load(self.paths, id)?;
        let mut out = Vec::new();
        if let Some(installed) = &installed {
            for drift in installed.verify_current(self.paths)? {
                out.push(builtin::VerifyItem {
                    name: installed.id.clone(),
                    status: "drift".into(),
                    detail: drift,
                });
            }
            for op in &installed.operations {
                out.extend(builtin::verify(&op.name, op.version, gates, &self.paths.fs_root)?);
            }
        } else if id == "sigfree" {
            out.extend(builtin::verify("update-gates", 1, gates, &self.paths.fs_root)?);
            out.extend(builtin::verify(
                "smack-permissive",
                1,
                gates,
                &self.paths.fs_root,
            )?);
        } else {
            bail!("package {id} is not installed");
        }
        Ok(out)
    }

    pub fn list(&self) -> Result<Vec<ListEntry>> {
        let installed = Installed::all(self.paths)?;
        let mut out: Vec<ListEntry> = installed
            .iter()
            .map(|i| ListEntry {
                id: i.id.clone(),
                version: i.version.clone(),
                display_name: i.display_name.clone(),
                provenance: i.provenance.clone(),
                protected: i.protected,
                removable: i.removable,
                status: if i.verify_current(self.paths).map(|d| d.is_empty()).unwrap_or(false) {
                    "ok".into()
                } else {
                    "drift".into()
                },
            })
            .collect();
        for default in default_packages() {
            if out.iter().any(|i| i.id == default.id) {
                continue;
            }
            out.push(ListEntry {
                id: default.id.clone(),
                version: default.version.clone(),
                display_name: default.display_name.clone(),
                provenance: default.provenance.clone(),
                protected: default.protected,
                removable: false,
                status: "image-baked".into(),
            });
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ListEntry {
    pub id: String,
    pub version: String,
    pub display_name: String,
    pub provenance: String,
    pub protected: bool,
    pub removable: bool,
    pub status: String,
}

fn run_systemctl(args: &[&str]) -> Result<()> {
    let status = Command::new("systemctl")
        .args(args)
        .status()
        .with_context(|| format!("cannot run systemctl {}", args.join(" ")))?;
    if !status.success() {
        bail!("systemctl {} failed", args.join(" "));
    }
    Ok(())
}

/// Load the active package mode without failing if the config is absent.
pub fn package_mode(paths: &Paths) -> Result<String> {
    Ok(Config::load(paths)?.package_mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::{BinaryGate, Gates, Limits, Patch, SmackGate, SmackReplacement};
    use crate::manifest::Bundle;
    use crate::state::Paths;
    use crate::util::{sha256_bytes, sha256_file};
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn unique(prefix: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-txn-{prefix}-{}-{}-{}",
            std::process::id(),
            util::now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn make_bundle(
        root: &Path,
        id: &str,
        protected: bool,
        removable: bool,
        files: &[(&str, &[u8], Option<&str>)],
        operations: &[&str],
    ) -> PathBuf {
        let bundle = root.join("bundle");
        fs::create_dir_all(bundle.join("payload")).unwrap();
        let mut payload = Vec::new();
        let mut specs = Vec::new();
        for (i, (dest, data, prior)) in files.iter().enumerate() {
            let name = format!("f{i}");
            fs::write(bundle.join("payload").join(&name), data).unwrap();
            payload.push(json!({
                "path": name,
                "sha256": sha256_bytes(data),
                "size": data.len(),
            }));
            specs.push(json!({
                "payload": name,
                "destination": dest,
                "sha256": sha256_bytes(data),
                "size": data.len(),
                "mode": 420,
                "prior": match prior {
                    Some(v) => json!({"kind":"sha256","value":v}),
                    None => json!({"kind":"absent"}),
                },
            }));
        }
        let ops: Vec<serde_json::Value> = operations
            .iter()
            .map(|n| json!({"name": n, "version": 1}))
            .collect();
        let manifest = json!({
            "schema": 1,
            "id": id,
            "version": "1.0.0",
            "class": if protected { "platform" } else { "app" },
            "display_name": id,
            "firmware": ["TEST"],
            "arch": ["x86_64"],
            "manager_min": "0.7.0",
            "protected": protected,
            "removable": removable,
            "requires_reboot": false,
            "payload": payload,
            "files": specs,
            "operations": ops,
        });
        fs::write(
            bundle.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        bundle
    }

    fn tiny_gates() -> Gates {
        let stock = b"0123456789ABCDEF".to_vec();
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
    fn create_apply_and_remove() {
        let root = unique("create");
        let paths = Paths::for_test(&root);
        let bundle_dir = make_bundle(&root, "demo", false, true, &[("/etc/demo.conf", b"v1", None)], &[]);
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        let receipt = Engine { paths: &paths, no_systemd: true }.apply(&plan).unwrap();
        assert_eq!(receipt.status, "ok");
        assert_eq!(fs::read_to_string(root.join("etc/demo.conf")).unwrap(), "v1");
        let installed = Installed::load(&paths, "demo").unwrap().unwrap();
        assert_eq!(installed.files.len(), 1);
        Engine { paths: &paths, no_systemd: true }.remove("demo").unwrap_or_else(|e| panic!("{e:#}"));
        assert!(!root.join("etc/demo.conf").exists());
        assert!(Installed::load(&paths, "demo").unwrap().is_none());
    }

    #[test]
    fn schema2_planner_refusal_is_explicit() {
        let root = unique("schema2-refusal");
        let paths = Paths::for_test(&root);
        let bundle_dir = root.join("bundle");
        fs::create_dir_all(&bundle_dir).unwrap();
        let manifest = serde_json::json!({
            "schema": 2,
            "id": "demo2",
            "version": "1.0.0",
            "lineage": "scourge.demo2",
            "class": "app",
            "scope": "package",
            "firmware": ["TEST"],
            "arch": ["x86_64"],
            "manager_min": "0.7.0"
        });
        fs::write(
            bundle_dir.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let err = build_plan(&bundle, &tiny_gates(), &paths, None).unwrap_err();
        assert!(
            err.to_string().contains("planner is not implemented yet"),
            "{err:#}"
        );
    }

    #[test]
    fn replace_then_remove_restores_original() {
        let root = unique("replace");
        let paths = Paths::for_test(&root);
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/demo.conf"), b"old").unwrap();
        let bundle_dir = make_bundle(
            &root,
            "demo",
            false,
            true,
            &[("/etc/demo.conf", b"new", Some(&sha256_bytes(b"old")))],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        Engine { paths: &paths, no_systemd: true }.apply(&plan).unwrap();
        assert_eq!(fs::read_to_string(root.join("etc/demo.conf")).unwrap(), "new");
        Engine { paths: &paths, no_systemd: true }.remove("demo").unwrap_or_else(|e| panic!("{e:#}"));
        assert_eq!(fs::read_to_string(root.join("etc/demo.conf")).unwrap(), "old");
    }

    #[test]
    fn platform_package_applies_and_cannot_be_removed() {
        let root = unique("sigfree");
        let paths = Paths::for_test(&root);
        fs::create_dir_all(root.join("app/bin")).unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("app/bin/AppLauncher"), b"0123456789ABCDEF").unwrap();
        fs::write(root.join("etc/smack_setup.sh"), b"echo Privileged\n").unwrap();
        let bundle_dir = make_bundle(
            &root,
            "sigfree",
            true,
            false,
            &[],
            &["update-gates", "smack-permissive"],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        Engine { paths: &paths, no_systemd: true }.apply(&plan).unwrap();
        assert_eq!(
            sha256_file(&root.join("app/bin/AppLauncher")).unwrap(),
            gates.binaries[0].patched_sha256
        );
        assert!(root.join("etc/smack_permissive").exists());
        assert!(root.join("etc/smack_setup.sh").exists());
        let err = Engine { paths: &paths, no_systemd: true }
            .remove("sigfree")
            .unwrap_err();
        assert!(err.to_string().contains("protected"));
    }

    #[test]
    fn failure_after_first_file_rolls_back() {
        let root = unique("rollback");
        let paths = Paths::for_test(&root);
        let bundle_dir = make_bundle(
            &root,
            "demo",
            false,
            true,
            &[("/etc/a.conf", b"a", None), ("/etc/b.conf", b"b", None)],
            &[],
        );
        let bundle = Bundle::open(&bundle_dir).unwrap();
        let gates = tiny_gates();
        let plan = build_plan(&bundle, &gates, &paths, None).unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        std::os::unix::fs::symlink("somewhere", root.join("etc/b.conf")).unwrap();
        let err = Engine { paths: &paths, no_systemd: true }.apply(&plan).unwrap_err();
        assert!(err.to_string().contains("symlink"), "{err}");
        assert!(!root.join("etc/a.conf").exists());
    }

    #[test]
    fn recovery_restores_a_pending_transaction() {
        let root = unique("recover");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::write(root.join("etc/recover.conf"), b"new").unwrap();
        let backup = paths.backups().join("demo/txn/000-recover.conf");
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(&backup, b"old").unwrap();
        let txn = paths.transactions().join("demo-1-1");
        fs::create_dir_all(&txn).unwrap();
        fs::write(txn.join("pending"), b"pending\n").unwrap();
        let step = serde_json::json!({
            "seq": 1,
            "destination": "/etc/recover.conf",
            "backup": backup.to_string_lossy(),
            "installed_sha": sha256_bytes(b"new"),
            "created": false,
            "status": "applied",
        });
        fs::write(txn.join("journal.jsonl"), format!("{step}\n")).unwrap();
        let out = Engine { paths: &paths, no_systemd: true }.recover().unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(fs::read_to_string(root.join("etc/recover.conf")).unwrap(), "old");
        assert!(txn.join("rolled-back").exists());
    }
}

#[cfg(test)]
mod micom_tests {
    use super::*;
    use crate::gates::Gates;
    use crate::manifest::Bundle;
    use crate::micom::{load as load_policy, Operation, PolicyFile};
    use crate::state::Paths;
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn unique(prefix: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "scourge-micom-txn-{prefix}-{}-{}-{}",
            std::process::id(),
            util::now_epoch(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn bundle(root: &Path, with_request: bool, operation: &str) -> PathBuf {
        let dir = root.join("bundle");
        fs::create_dir_all(dir.join("payload")).unwrap();
        let data = b"v1";
        fs::write(dir.join("payload/f"), data).unwrap();
        let mut manifest = json!({
            "schema": 1, "id": "battery", "version": "1.0.0", "class": "app",
            "display_name": "Battery", "firmware": ["TEST"], "arch": ["x86_64"],
            "manager_min": "0.7.0", "removable": true,
            "payload": [{"path": "f", "sha256": util::sha256_bytes(data), "size": data.len()}],
            "files": [{"payload": "f", "destination": "/etc/micom-demo.conf",
                       "sha256": util::sha256_bytes(data), "size": data.len(),
                       "mode": 420, "prior": {"kind": "absent"}}],
        });
        if with_request {
            manifest["permissions"] = json!({
                "micom": [{
                    "binary": "/rw_data/battery/bin/battery_daemon",
                    "operations": [operation],
                    "reason": "test"
                }]
            });
        }
        fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        dir
    }

    fn gates() -> Gates {
        Gates {
            schema: 1,
            firmware: "TEST".into(),
            generated_by: "test".into(),
            binary_order: vec![],
            binaries: vec![],
            limits: crate::gates::Limits {
                max_payload_file_bytes: 1024,
                max_total_backup_bytes: 4096,
                free_space_margin_bytes: 0,
            },
            smack_permissive: crate::gates::SmackGate {
                script: "/etc/smack_setup.sh".into(),
                flag: "/etc/smack_permissive".into(),
                flag_text: "flag\n".into(),
                stock_sha256: None,
                provisioned: false,
                replacements: vec![],
            },
        }
    }

    fn catalog(paths: &Paths) {
        let mut policy = PolicyFile::default();
        policy.operations.insert(
            "battery.preheat".into(),
            Operation {
                argv: vec!["/bin/true".into()],
                max_args: 0,
                requires: vec!["park".into()],
                description: "test".into(),
            },
        );
        crate::micom::save(paths, &policy).unwrap();
    }

    #[test]
    fn apply_issues_and_remove_revokes() {
        std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
        let root = unique("grant");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        catalog(&paths);
        let b = Bundle::open(&bundle(&root, true, "battery.preheat")).unwrap();
        let plan = build_plan(&b, &gates(), &paths, None).unwrap();
        assert_eq!(plan.micom.len(), 1);
        Engine { paths: &paths, no_systemd: true }.apply(&plan).unwrap();
        let policy = load_policy(&paths).unwrap();
        let grant = policy.grants.get("battery").expect("grant");
        assert_eq!(grant.operations, vec!["battery.preheat"]);
        assert!(paths.root.join("micom/tokens/battery.token").exists());
        let installed = Installed::load(&paths, "battery").unwrap().unwrap();
        assert_eq!(installed.micom, vec!["battery.preheat"]);
        Engine { paths: &paths, no_systemd: true }.remove("battery").unwrap();
        assert!(load_policy(&paths).unwrap().grants.get("battery").is_none());
        assert!(!paths.root.join("micom/tokens/battery.token").exists());
    }

    #[test]
    fn missing_catalog_operation_rolls_back_files_and_grant() {
        std::env::set_var("SCOURGE_NO_SYSTEMD", "1");
        let root = unique("missing");
        let paths = Paths::for_test(&root);
        paths.ensure_dirs().unwrap();
        catalog(&paths);
        let b = Bundle::open(&bundle(&root, true, "battery.open_door")).unwrap();
        let plan = build_plan(&b, &gates(), &paths, None).unwrap();
        let err = Engine { paths: &paths, no_systemd: true }
            .apply(&plan)
            .unwrap_err();
        assert!(err.to_string().contains("not in the broker catalog"), "{err:#}");
        assert!(!root.join("etc/micom-demo.conf").exists());
        assert!(load_policy(&paths).unwrap().grants.get("battery").is_none());
    }
}
