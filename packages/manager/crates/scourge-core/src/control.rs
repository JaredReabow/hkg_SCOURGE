// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! WS1b: the manager's control route and its one-shot capability.
//!
//! A UI contribution writes only while its `(host, id)` is live in the
//! committed registry and the receipt that owns it is current. The route is
//! reached over `/run/scourge/control.sock` (mode 0600, loopback-only Unix
//! socket) because Qt 5.4 cannot POST to a Unix socket: a package daemon
//! bridges it to `127.0.0.1` and never forwards the capability to QML.
//!
//! Two counters are bound here and never compared to each other:
//!
//! - `state_revision`, the opaque registry generation. The committed value is
//!   authoritative, so a lower value is `stale-generation` and a higher one is
//!   `future-generation` (`docs/26` §6).
//! - `core_rev`, the Tweaks core's own integer. The manager cannot know the
//!   core's counter, so it *binds* the value presented at mint and refuses a
//!   value that moved between mint and redeem (lower `stale-generation`,
//!   higher `future-generation`). Only the core can refuse a value that never
//!   matched its own revision, and it does, at its own mutation boundary.
//!
//! This is registration correctness, not authorization. Every package daemon
//! runs as root on the unit, so `SO_PEERCRED` records that the dialer was root
//! — which is every package — and no code here claims a caller identity. A
//! forged request from a root package is a documented non-goal (`docs/26` §3).

use crate::guard::MutationGuard;
use crate::registry::{self, Registration, HOSTS};
use crate::state::{Installed, Paths};
use crate::util::{atomic_write, exclusive_lock, now_epoch};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;

/// Capability lifetime. Short by design: the bridge mints and redeems in one
/// request, and a capability that outlives a registry generation is useless.
pub const CAPABILITY_TTL_SECONDS: u64 = 30;
/// Capability document version.
pub const CAPABILITY_VERSION: u32 = 1;
/// Socket file name under [`Paths::run`](crate::state::Paths::run).
pub const SOCKET_FILE: &str = "control.sock";

/// Stable refusal codes. `code` is the wire spelling and the test contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Denial {
    pub code: &'static str,
    pub message: String,
}

impl Denial {
    fn new(code: &'static str, message: impl Into<String>) -> Denial {
        Denial {
            code,
            message: message.into(),
        }
    }

    /// The dialer is not the socket owner. Recorded as a refusal, not as a
    /// claim about which package was calling.
    pub fn peer_mismatch(uid: u32, owner: u32) -> Denial {
        Denial::new(
            "peer-mismatch",
            format!("the control socket is owned by uid {owner} but the dialer is uid {uid}"),
        )
    }

    /// `SO_PEERCRED` was unavailable, so the route fails closed.
    pub fn peer_unknown(owner: u32) -> Denial {
        Denial::new(
            "peer-unknown",
            format!("SO_PEERCRED is unavailable; the control socket is owned by uid {owner}"),
        )
    }

    pub fn http_status(&self) -> u16 {
        match self.code {
            "invalid-request" | "capability-mismatch" => 400,
            "unregistered" | "revoked" | "unowned" | "peer-mismatch" | "peer-unknown" => 403,
            _ => 409,
        }
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "ok": false,
            "error": self.code,
            "message": self.message,
        })
    }
}

impl fmt::Display for Denial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for Denial {}

/// The denial a failed control call carries, if the refusal was ours.
pub fn denial_of(error: &anyhow::Error) -> Option<&Denial> {
    error.downcast_ref::<Denial>()
}

fn deny(code: &'static str, message: impl Into<String>) -> anyhow::Error {
    Denial::new(code, message).into()
}

/// The host and control id an apply targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub host: String,
    pub id: String,
}

impl Target {
    pub fn new(host: impl Into<String>, id: impl Into<String>) -> Target {
        Target {
            host: host.into(),
            id: id.into(),
        }
    }
}

/// What the caller wants applied. `value` and `run` are mutually exclusive,
/// exactly as the descriptor contract says (docs/26 §6).
#[derive(Debug, Clone, PartialEq)]
pub struct Intent {
    pub value: Option<serde_json::Value>,
    pub run: bool,
}

impl Intent {
    pub fn value(value: serde_json::Value) -> Intent {
        Intent {
            value: Some(value),
            run: false,
        }
    }

    pub fn run() -> Intent {
        Intent {
            value: None,
            run: true,
        }
    }

    fn kind(&self) -> &'static str {
        if self.run {
            "run"
        } else {
            "value"
        }
    }

    fn digest(&self) -> Result<String> {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "kind": self.kind(),
            "value": self.value,
        }))?;
        Ok(crate::util::sha256_bytes(&bytes))
    }

    fn validate(&self) -> Result<()> {
        match (self.run, self.value.is_some()) {
            (true, true) => bail!(deny(
                "invalid-request",
                "an apply carries either `run` or `value`, never both"
            )),
            (false, false) => bail!(deny("invalid-request", "an apply needs `value` or `run`")),
            _ => Ok(()),
        }
    }
}

/// A minted, not yet redeemed capability. Field names are the wire contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    pub version: u32,
    pub host: String,
    pub id: String,
    pub owner_package: String,
    pub owner_manifest_sha256: String,
    /// Opaque committed registry generation the capability was minted under.
    pub registry_generation: String,
    /// The Tweaks core revision the caller presented at mint time.
    pub core_rev: u64,
    /// Single-use token.
    pub nonce: String,
    /// Unix seconds; at or after this instant the capability is refused.
    pub expiry: u64,
    /// Digest of the `value`/`run` intent the capability authorizes.
    pub intent_sha256: String,
    pub intent_kind: String,
}

/// A redeemed capability: the registration the manager confirmed under the
/// guard. The bridge applies this intent and never returns the capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Redemption {
    pub host: String,
    pub id: String,
    pub owner_package: String,
    pub registry_generation: String,
    pub core_rev: u64,
    pub intent_kind: String,
    pub redeemed_at: u64,
}

/// Both counters a request is bound to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counters {
    /// Registry `state_revision`, opaque string (docs/26 §6).
    pub state_revision: String,
    /// Tweaks core revision, the core's own integer.
    pub core_rev: u64,
}

impl Counters {
    pub fn new(state_revision: impl Into<String>, core_rev: u64) -> Counters {
        Counters {
            state_revision: state_revision.into(),
            core_rev,
        }
    }
}

/// Classify a presented registry generation against the committed one. A
/// missing value is a malformed request; equal is current; a numeric lower or
/// higher value is stale or future. A revision that changed but does not
/// compare numerically is stale: the contract calls it opaque, and a changed
/// opaque value is an older view, never a newer one.
pub fn registry_counter(code_presented: &str, committed: &str) -> Option<&'static str> {
    if code_presented.is_empty() {
        return None;
    }
    if code_presented == committed {
        return None;
    }
    match (
        code_presented.parse::<u64>(),
        committed.parse::<u64>(),
    ) {
        (Ok(presented), Ok(current)) if presented < current => Some("stale-generation"),
        (Ok(_), Ok(_)) => Some("future-generation"),
        _ => Some("stale-generation"),
    }
}

/// Classify the core revision presented at redeem against the minted one.
pub fn core_counter(minted: u64, presented: u64) -> Option<&'static str> {
    if presented < minted {
        Some("stale-generation")
    } else if presented > minted {
        Some("future-generation")
    } else {
        None
    }
}

/// Re-read the committed registry and the owning receipt, and refuse a target
/// that is not live and current. The caller holds the mutation guard.
pub fn resolve(paths: &Paths, target: &Target) -> Result<registry::ContributionOwner> {
    if !HOSTS.iter().any(|(host, _)| *host == target.host) {
        bail!(deny(
            "invalid-request",
            format!("unknown contribution host `{}`", target.host)
        ));
    }
    if target.id.is_empty() {
        bail!(deny("invalid-request", "a control id is required"));
    }
    match registry::resolve(paths, &target.host, &target.id)? {
        Registration::Live(owner) => {
            let receipt = Installed::load(paths, &owner.package)?.ok_or_else(|| {
                deny(
                    "unowned",
                    format!(
                        "the registry attributes {} {} to {}, which is not installed",
                        target.host, target.id, owner.package
                    ),
                )
            })?;
            if !receipt.manifest_sha256.is_empty()
                && !owner.manifest_sha256.is_empty()
                && receipt.manifest_sha256 != owner.manifest_sha256
            {
                bail!(deny(
                    "unowned",
                    format!(
                        "{} {}.{} was published with manifest {} but the receipt records {}",
                        target.host,
                        owner.package,
                        target.id,
                        owner.manifest_sha256,
                        receipt.manifest_sha256
                    )
                ));
            }
            if !declares(&receipt, &target.host, &target.id) {
                bail!(deny(
                    "unowned",
                    format!(
                        "receipt {} no longer declares {} {}",
                        owner.package, target.host, target.id
                    )
                ));
            }
            Ok(owner)
        }
        Registration::Tombstoned(tombstone) => bail!(deny(
            "revoked",
            format!(
                "{} {} was withdrawn from {} at generation {} ({})",
                target.host, target.id, tombstone.prior_package, tombstone.prior_generation,
                tombstone.reason
            )
        )),
        Registration::Unknown => bail!(deny(
            "unregistered",
            format!("{} {} is not a registered contribution", target.host, target.id)
        )),
    }
}

fn declares(receipt: &Installed, host: &str, id: &str) -> bool {
    receipt.ui_contributions.iter().any(|descriptor| {
        descriptor.host == host
            && (descriptor.controls.iter().any(|control| control.id == id)
                || descriptor
                    .contributions
                    .iter()
                    .any(|page| page.id == id))
    })
}

/// One issued nonce and the instant it stops being redeemable.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct NonceLedger {
    #[serde(default = "ledger_schema")]
    schema: u32,
    /// Issued and not yet redeemed.
    #[serde(default)]
    issued: BTreeMap<String, u64>,
    /// Redeemed once; a second redemption is a replay.
    #[serde(default)]
    consumed: BTreeMap<String, u64>,
}

fn ledger_schema() -> u32 {
    1
}

impl NonceLedger {
    fn path(paths: &Paths) -> std::path::PathBuf {
        paths.control_dir().join("nonces.json")
    }

    fn lock(paths: &Paths) -> std::path::PathBuf {
        paths.control_dir().join("nonces.lock")
    }

    fn load(paths: &Paths) -> Result<NonceLedger> {
        let path = NonceLedger::path(paths);
        if !path.exists() {
            return Ok(NonceLedger {
                schema: ledger_schema(),
                ..NonceLedger::default()
            });
        }
        let ledger: NonceLedger = serde_json::from_slice(&fs::read(&path)?)
            .with_context(|| format!("invalid nonce ledger {}", path.display()))?;
        Ok(ledger)
    }

    fn save(&self, paths: &Paths) -> Result<()> {
        atomic_write(
            &NonceLedger::path(paths),
            &serde_json::to_vec_pretty(self)?,
            0o600,
            0,
            0,
            None,
        )
    }

    fn prune(&mut self, now: u64) {
        self.issued.retain(|_, expiry| *expiry > now);
        self.consumed.retain(|_, expiry| *expiry > now);
    }
}

/// Reserve a nonce for one capability and persist it. Expired entries are
/// dropped first, so the ledger cannot grow without bound.
fn reserve_nonce(paths: &Paths, nonce: &str, expiry: u64) -> Result<()> {
    let _lock = exclusive_lock(&NonceLedger::lock(paths))?;
    let now = now_epoch();
    let mut ledger = NonceLedger::load(paths)?;
    ledger.prune(now);
    if ledger.issued.contains_key(nonce) || ledger.consumed.contains_key(nonce) {
        bail!(deny("capability-mismatch", "duplicate nonce"));
    }
    ledger.issued.insert(nonce.to_string(), expiry);
    ledger.save(paths)
}

/// Consume a reserved nonce exactly once. A second call is `replayed-nonce`;
/// a reservation that passed its expiry is `expired-capability`.
fn consume_nonce(paths: &Paths, nonce: &str) -> Result<()> {
    let _lock = exclusive_lock(&NonceLedger::lock(paths))?;
    let now = now_epoch();
    let mut ledger = NonceLedger::load(paths)?;
    ledger.prune(now);
    if ledger.consumed.contains_key(nonce) {
        bail!(deny(
            "replayed-nonce",
            format!("capability nonce {nonce} was already redeemed")
        ));
    }
    let expiry = *ledger.issued.get(nonce).ok_or_else(|| {
        deny(
            "capability-mismatch",
            format!("capability nonce {nonce} was never issued"),
        )
    })?;
    if expiry <= now {
        ledger.issued.remove(nonce);
        ledger.save(paths)?;
        bail!(deny(
            "expired-capability",
            format!("capability nonce {nonce} expired at {expiry}")
        ));
    }
    ledger.issued.remove(nonce);
    ledger.consumed.insert(nonce.to_string(), expiry);
    ledger.save(paths)
}

/// Mint a one-shot capability for a live, current target. The caller holds
/// the mutation guard for the whole operation.
pub fn mint(
    paths: &Paths,
    _guard: &MutationGuard,
    target: &Target,
    intent: &Intent,
    counters: &Counters,
) -> Result<Capability> {
    mint_with_ttl(paths, _guard, target, intent, counters, CAPABILITY_TTL_SECONDS)
}

pub fn mint_with_ttl(
    paths: &Paths,
    _guard: &MutationGuard,
    target: &Target,
    intent: &Intent,
    counters: &Counters,
    ttl: u64,
) -> Result<Capability> {
    intent.validate()?;
    if counters.state_revision.is_empty() {
        bail!(deny(
            "invalid-request",
            "state_revision is required; read the registry before applying"
        ));
    }
    let owner = resolve(paths, target)?;
    let committed = paths.registry_rev()?.to_string();
    if let Some(code) = registry_counter(&counters.state_revision, &committed) {
        bail!(deny(
            code,
            format!(
                "registry generation {} is not the committed generation {committed}",
                counters.state_revision
            )
        ));
    }
    if counters.core_rev == 0 {
        bail!(deny(
            "invalid-request",
            "core_rev is required; the core reports its own revision"
        ));
    }
    let now = now_epoch();
    let expiry = now.saturating_add(ttl);
    let nonce = new_nonce(target, counters, now, expiry);
    reserve_nonce(paths, &nonce, expiry)?;
    Ok(Capability {
        version: CAPABILITY_VERSION,
        host: target.host.clone(),
        id: target.id.clone(),
        owner_package: owner.package,
        owner_manifest_sha256: owner.manifest_sha256,
        registry_generation: committed,
        core_rev: counters.core_rev,
        nonce,
        expiry,
        intent_sha256: intent.digest()?,
        intent_kind: intent.kind().to_string(),
    })
}

/// Redeem a capability: re-resolve under the guard, refuse a capability whose
/// ownership, generation, intent or counter moved, and consume the nonce.
pub fn redeem(
    paths: &Paths,
    _guard: &MutationGuard,
    capability: &Capability,
    intent: &Intent,
    core_rev: u64,
) -> Result<Redemption> {
    intent.validate()?;
    if capability.version != CAPABILITY_VERSION {
        bail!(deny(
            "capability-mismatch",
            format!(
                "capability version {} is not {CAPABILITY_VERSION}",
                capability.version
            )
        ));
    }
    let target = Target::new(capability.host.clone(), capability.id.clone());
    let owner = resolve(paths, &target)?;
    if owner.package != capability.owner_package
        || (!owner.manifest_sha256.is_empty()
            && !capability.owner_manifest_sha256.is_empty()
            && owner.manifest_sha256 != capability.owner_manifest_sha256)
    {
        // The id moved owner (a transfer) or the receipt was replaced: the
        // issuer this capability was minted for no longer owns the target.
        bail!(deny(
            "revoked",
            format!(
                "{} {} is owned by {}, not by the capability's issuer {}",
                capability.host, capability.id, owner.package, capability.owner_package
            )
        ));
    }
    let committed = paths.registry_rev()?.to_string();
    if let Some(code) = registry_counter(&capability.registry_generation, &committed) {
        bail!(deny(
            code,
            format!(
                "the capability was minted under generation {} and the committed generation is {committed}",
                capability.registry_generation
            )
        ));
    }
    if let Some(code) = core_counter(capability.core_rev, core_rev) {
        bail!(deny(
            code,
            format!(
                "the capability binds core revision {} and the request presents {core_rev}",
                capability.core_rev
            )
        ));
    }
    if intent.digest()? != capability.intent_sha256 || intent.kind() != capability.intent_kind {
        bail!(deny(
            "capability-mismatch",
            "the capability does not authorize this value/run intent"
        ));
    }
    if now_epoch() >= capability.expiry {
        consume_nonce_expiring(paths, &capability.nonce)?;
        bail!(deny(
            "expired-capability",
            format!(
                "the capability expired at {}; re-read the registry and apply again",
                capability.expiry
            )
        ));
    }
    consume_nonce(paths, &capability.nonce)?;
    Ok(Redemption {
        host: capability.host.clone(),
        id: capability.id.clone(),
        owner_package: capability.owner_package.clone(),
        registry_generation: committed,
        core_rev: capability.core_rev,
        intent_kind: capability.intent_kind.clone(),
        redeemed_at: now_epoch(),
    })
}

/// Best-effort cleanup of an expired reservation, so a replay of an expired
/// capability still reports `expired-capability` and not a stale reservation.
fn consume_nonce_expiring(paths: &Paths, nonce: &str) -> Result<()> {
    let _lock = exclusive_lock(&NonceLedger::lock(paths))?;
    let mut ledger = NonceLedger::load(paths)?;
    if ledger.issued.remove(nonce).is_some() {
        ledger.save(paths)?;
    }
    Ok(())
}

/// Audit one decision. The route never fails a request because the audit
/// line could not be written.
pub fn audit(paths: &Paths, line: &str) {
    let text = format!("{} {}", now_epoch(), line);
    let _ = crate::util::append_bounded(&paths.audit().join("control.log"), &text, 256 * 1024);
}

/// A nonce unique per mint. Not a security token: it is a one-shot marker,
/// and `docs/26` §3 says caller identity is not claimed.
fn new_nonce(target: &Target, counters: &Counters, now: u64, expiry: u64) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let seed = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        target.host,
        target.id,
        counters.state_revision,
        counters.core_rev,
        now,
        expiry,
        std::process::id(),
        seq
    );
    crate::util::sha256_bytes(seed.as_bytes())[..32].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_counter_rejects_lower_and_higher_independently() {
        assert_eq!(registry_counter("7", "7"), None);
        assert_eq!(registry_counter("6", "7"), Some("stale-generation"));
        assert_eq!(registry_counter("8", "7"), Some("future-generation"));
        // An opaque generation that changed is an older view, never a newer one.
        assert_eq!(
            registry_counter("2026-12-09T00:00:00Z", "2026-12-10T00:00:00Z"),
            Some("stale-generation")
        );
        assert_eq!(registry_counter("", "7"), None);
    }

    #[test]
    fn core_counter_is_bound_separately_from_the_registry_generation() {
        assert_eq!(core_counter(12, 12), None);
        assert_eq!(core_counter(12, 11), Some("stale-generation"));
        assert_eq!(core_counter(12, 13), Some("future-generation"));
    }

    #[test]
    fn an_apply_intent_is_either_a_value_or_a_run() {
        assert!(Intent::value(serde_json::json!(true)).validate().is_ok());
        assert!(Intent::run().validate().is_ok());
        let both = Intent {
            value: Some(serde_json::json!(true)),
            run: true,
        };
        assert!(both.validate().is_err());
        assert!(Intent {
            value: None,
            run: false
        }
        .validate()
        .is_err());
        assert_ne!(
            Intent::value(serde_json::json!(true)).digest().unwrap(),
            Intent::run().digest().unwrap()
        );
    }
}
