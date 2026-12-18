// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Daemon network policy: loopback-only by default, LAN only for pinned
//! AirPlay/CarPlay media grants (docs/28).
//!
//! Three layers, in decreasing strength:
//!
//! 1. the daemon binds a loopback address itself (first-party services);
//! 2. `scourged` renders an `nft` table from the *approved inventory* and
//!    replaces it atomically at boot and after each commit, so the ports this
//!    platform keeps private are unreachable from any non-loopback interface
//!    even when a unit binds `0.0.0.0`;
//! 3. `scourged` audits the live listener table from `/proc/net/*` against the
//!    inventory and logs every unexpected non-loopback listener.
//!
//! A manifest `listen` block is a declaration, not enforcement. The planner
//! rejects any non-loopback declaration that is not a pinned grant.

use crate::manifest::{FileSpec, Manifest, ServiceSpec};
use crate::state::Paths;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::CStr;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Table name rendered into `nft`. One table, replaced wholesale.
pub const TABLE: &str = "scourge_net";
/// Owner-facing audit/log cap. Rotation keeps this bounded (docs/18).
pub const LOG_MAX_BYTES: u64 = 64 * 1024;
/// Present on the head unit; a host build without nft stays audit-only.
const NFT_CANDIDATES: [&str; 3] = ["/usr/sbin/nft", "/sbin/nft", "/usr/bin/nft"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListenScope {
    /// Reachable from this unit only. The default and the safe answer.
    #[default]
    Loopback,
    /// Reachable from the car's client-mode network. Allowlisted only.
    Lan,
}

/// One declared listener in a schema-2 `services[].listen` entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListenSpec {
    /// `tcp` or `udp`.
    pub protocol: String,
    /// Literal IPv4/IPv6 address. `0.0.0.0`/`::` mean "every address".
    pub address: String,
    pub port: u16,
    #[serde(default)]
    pub scope: ListenScope,
    /// Interface the LAN grant is pinned to. Empty for loopback.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub interface: String,
}

impl ListenSpec {
    pub fn is_loopback(&self) -> bool {
        is_loopback_address(&self.address)
    }

    pub fn describe(&self) -> String {
        format!("{} {}:{}", self.protocol, self.address, self.port)
    }
}

/// A pinned LAN exception. Identity is the tuple below, not the package name:
/// a different unit or executable in the same package still matches nothing.
#[derive(Clone, Copy, Debug)]
pub struct LanGrant {
    pub package: &'static str,
    pub unit: &'static str,
    pub executable: &'static str,
    pub protocol: &'static str,
    pub interface: &'static str,
    /// `0.0.0.0` means "any IPv4 on `interface`"; the AP subnet is assigned at
    /// runtime, so the address element of the grant is the wildcard and the
    /// interface element is what we pin.
    pub address: &'static str,
    pub ports: &'static [u16],
    pub rationale: &'static str,
}

/// The only LAN exceptions in the platform. AirPlay/CarPlay media only; the
/// AirPlay control/status API stays on loopback.
pub const LAN_GRANTS: &[LanGrant] = &[
    LanGrant {
        package: "airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "tcp",
        interface: "wlan0",
        address: "0.0.0.0",
        ports: &[7100, 7101, 7102],
        rationale: "UxPlay RTSP/control/data media on the client-mode AP; supervisor status API stays loopback",
    },
    LanGrant {
        package: "airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "udp",
        interface: "wlan0",
        address: "0.0.0.0",
        ports: &[7100, 7101, 7102],
        rationale: "UxPlay audio/timing media on the client-mode AP",
    },
    LanGrant {
        package: "airplay-owner-override",
        unit: "airplay-owner-override.service",
        executable: "/app/share/scourge/packages/airplay-owner-override/bin/airplay-receiver",
        protocol: "tcp",
        interface: "wlan0",
        address: "0.0.0.0",
        ports: &[7100],
        rationale: "explicit UNSAFE variant of the same media grant; control API stays loopback",
    },
];

/// Owner of an inventory row. `platform:` rows are stock or owner-installed
/// services outside the package platform; `scourge.` rows are first-party.
#[derive(Clone, Copy, Debug)]
pub struct ApprovedListener {
    pub owner: &'static str,
    pub unit: &'static str,
    pub executable: &'static str,
    pub protocol: &'static str,
    /// Ingress interface the row is pinned to; `lo` for a loopback row.
    pub interface: &'static str,
    pub address: &'static str,
    pub port: u16,
    pub scope: ListenScope,
    pub rationale: &'static str,
}

/// The approved inventory. Runtime enforcement renders from this, never from a
/// manifest, so a package cannot widen the ruleset by declaring more.
pub const INVENTORY: &[ApprovedListener] = &[
    ApprovedListener {
        owner: "scourge.manager",
        unit: "scourged.service",
        executable: "/app/share/scourge/bin/scourged",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8094,
        scope: ListenScope::Loopback,
        rationale: "package manager API; loopback only, no remote auth",
    },
    ApprovedListener {
        owner: "scourge.manager",
        unit: "scourge-term.service",
        executable: "/app/share/scourge/bin/scourge-term",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8095,
        scope: ListenScope::Loopback,
        rationale: "owner terminal; loopback only, never a remote shell",
    },
    ApprovedListener {
        owner: "scourge.tweaks",
        unit: "tweaks-core.service",
        executable: "/app/share/scourge/packages/tweaks-core/bin/tweaks-core",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8091,
        scope: ListenScope::Loopback,
        rationale: "Tweaks control plane; loopback only (docs/25 §6)",
    },
    ApprovedListener {
        owner: "scourge.reboot",
        unit: "reboot-daemon.service",
        executable: "/app/share/scourge/packages/reboot/bin/reboot_daemon",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8092,
        scope: ListenScope::Loopback,
        rationale: "Reboot control plane; loopback only",
    },
    ApprovedListener {
        owner: "scourge.netbridge",
        unit: "netbridge-daemon.service",
        executable: "/app/share/scourge/packages/netbridge/bin/netbridge_daemon",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8097,
        scope: ListenScope::Loopback,
        rationale: "Pi Netbridge status/control API; loopback only",
    },
    ApprovedListener {
        owner: "scourge.power-telemetry",
        unit: "power-telemetryd.service",
        executable: "/app/share/scourge/packages/power-telemetry/bin/power-telemetryd",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8098,
        scope: ListenScope::Loopback,
        rationale: "Power telemetry snapshot/status API; loopback only",
    },
    ApprovedListener {
        owner: "scourge.abrp",
        unit: "abrp-forwarder.service",
        executable: "/app/share/scourge/packages/abrp/bin/abrp-forwarder",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8099,
        scope: ListenScope::Loopback,
        rationale: "ABRP forwarder status/coverage API; loopback only",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-supervisor",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8096,
        scope: ListenScope::Loopback,
        rationale: "AirPlay supervisor status/policy API; loopback only, Host header pinned to loopback",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "tcp",
        interface: "wlan0",
        address: "0.0.0.0",
        port: 7100,
        scope: ListenScope::Lan,
        rationale: "UxPlay RTSP media on the client-mode AP; granted in LAN_GRANTS",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "tcp",
        interface: "wlan0",
        address: "0.0.0.0",
        port: 7101,
        scope: ListenScope::Lan,
        rationale: "UxPlay control/data media on the client-mode AP; granted in LAN_GRANTS",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "tcp",
        interface: "wlan0",
        address: "0.0.0.0",
        port: 7102,
        scope: ListenScope::Lan,
        rationale: "UxPlay mirror media on the client-mode AP; granted in LAN_GRANTS",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "udp",
        interface: "wlan0",
        address: "0.0.0.0",
        port: 7100,
        scope: ListenScope::Lan,
        rationale: "UxPlay audio/timing media on the client-mode AP; granted in LAN_GRANTS",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "udp",
        interface: "wlan0",
        address: "0.0.0.0",
        port: 7101,
        scope: ListenScope::Lan,
        rationale: "UxPlay audio/timing media on the client-mode AP; granted in LAN_GRANTS",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-receiver.service",
        executable: "/app/share/scourge/packages/airplay/bin/airplay-receiver",
        protocol: "udp",
        interface: "wlan0",
        address: "0.0.0.0",
        port: 7102,
        scope: ListenScope::Lan,
        rationale: "UxPlay audio/timing media on the client-mode AP; granted in LAN_GRANTS",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-owner-override.service",
        executable: "/app/share/scourge/packages/airplay-owner-override/bin/airplay-receiver",
        protocol: "tcp",
        interface: "lo",
        address: "127.0.0.1",
        port: 8096,
        scope: ListenScope::Loopback,
        rationale: "owner-override status/policy API; loopback only",
    },
    ApprovedListener {
        owner: "scourge.airplay",
        unit: "airplay-owner-override.service",
        executable: "/app/share/scourge/packages/airplay-owner-override/bin/airplay-receiver",
        protocol: "tcp",
        interface: "wlan0",
        address: "0.0.0.0",
        port: 7100,
        scope: ListenScope::Lan,
        rationale: "owner-override media on the client-mode AP; granted in LAN_GRANTS",
    },

];

/// Platform-owned listeners that pre-date this policy. They are recorded, not
/// granted: the platform does not own these units and must not break them.
#[derive(Clone, Copy, Debug)]
pub struct PlatformException {
    pub owner: &'static str,
    pub protocol: &'static str,
    pub interface: &'static str,
    pub port: u16,
    pub rationale: &'static str,
}

pub const PLATFORM_EXCEPTIONS: &[PlatformException] = &[
    PlatformException {
        owner: "platform:wifi-ssh",
        protocol: "tcp",
        interface: "wlan0",
        port: 22,
        rationale: "owner SSH on the CarPlay AP; started and firewalled by the WiFi payload (docs/25 §5)",
    },
    PlatformException {
        owner: "platform:usb-ssh",
        protocol: "tcp",
        interface: "usb0",
        port: 22,
        rationale: "USB recovery SSH lane; present before any package is installed",
    },
    PlatformException {
        owner: "platform:vendor-mdnsd",
        protocol: "udp",
        interface: "*",
        port: 5353,
        rationale: "stock mDNS responder; CarPlay and AirPlay registration go through it (docs/27)",
    },
    PlatformException {
        owner: "platform:vendor-carplay",
        protocol: "tcp",
        interface: "wlan0",
        port: 7000,
        rationale: "stock CarPlay AirPlay listener; OEM-owned, unmodified by us",
    },
];

pub fn is_loopback_address(address: &str) -> bool {
    match address.trim().parse::<IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => false,
    }
}

pub fn grants_for(package: &str) -> Vec<&'static LanGrant> {
    LAN_GRANTS
        .iter()
        .filter(|grant| grant.package == package)
        .collect()
}

/// The grant's executable must be installed at the granted path by the same
/// package; a unit that ships a different binary keeps no LAN grant.
fn grant_installs_executable(grant: &LanGrant, files: &[FileSpec]) -> bool {
    files
        .iter()
        .any(|file| file.destination == grant.executable)
}

fn grant_covers(grant: &LanGrant, unit: &str, spec: &ListenSpec, files: &[FileSpec]) -> bool {
    grant.unit == unit
        && grant.protocol == spec.protocol
        && grant.interface == spec.interface
        && grant.ports.contains(&spec.port)
        && grant_installs_executable(grant, files)
        && (spec.address == grant.address
            || (grant.address == "0.0.0.0"
                && spec
                    .address
                    .parse::<IpAddr>()
                    .map(|ip| ip.is_ipv4() && !ip.is_loopback() && !ip.is_unspecified())
                    .unwrap_or(false)))
}

/// Shape validation. Runs while the manifest is parsed: protocol, literal
/// address, port range, scope/address agreement, duplicates.
pub fn validate_declarations(package: &str, services: &[ServiceSpec]) -> Result<()> {
    let mut seen: BTreeSet<(String, String, u16)> = BTreeSet::new();
    for service in services {
        for (index, spec) in service.listen.iter().enumerate() {
            let unit = &service.unit;
            if !matches!(spec.protocol.as_str(), "tcp" | "udp") {
                bail!(
                    "package {package} unit {unit} listen entry {index}: protocol {:?} is not tcp or udp",
                    spec.protocol
                );
            }
            if spec.address.trim().parse::<IpAddr>().is_err() {
                bail!(
                    "package {package} unit {unit} listen entry {index}: {:?} is not a literal IPv4/IPv6 address",
                    spec.address
                );
            }
            if spec.port == 0 {
                bail!("package {package} unit {unit} listen entry {index}: port must not be zero");
            }
            match spec.scope {
                ListenScope::Loopback => {
                    if !spec.is_loopback() {
                        bail!(
                            "package {package} unit {unit} listen entry {index}: address {} is not loopback but the scope is loopback",
                            spec.address
                        );
                    }
                    if !spec.interface.is_empty() {
                        bail!(
                            "package {package} unit {unit} listen entry {index}: a loopback listener names no interface"
                        );
                    }
                }
                ListenScope::Lan => {
                    if spec.is_loopback() {
                        bail!(
                            "package {package} unit {unit} listen entry {index}: address {} is loopback but the scope is lan",
                            spec.address
                        );
                    }
                    if spec.interface.trim().is_empty() {
                        bail!(
                            "package {package} unit {unit} listen entry {index}: a lan listener must name its interface"
                        );
                    }
                }
            }
            let key = (
                spec.protocol.clone(),
                spec.address.clone(),
                spec.port,
            );
            if !seen.insert(key) {
                bail!(
                    "package {package} unit {unit} listen entry {index}: duplicate declaration for {}",
                    spec.describe()
                );
            }
        }
    }
    Ok(())
}

/// Plan-time authorization. LAN declarations must match a pinned grant and the
/// grant set for the package must be declared exactly — declarations are
/// compared against the approved inventory, never the other way round.
pub fn authorize(manifest: &Manifest) -> Result<()> {
    let package = manifest.id.as_str();
    let services = &manifest.services;
    validate_declarations(package, services)?;
    for service in services {
        for spec in &service.listen {
            if spec.is_loopback() {
                continue;
            }
            let grant_for_unit = grants_for(package)
                .into_iter()
                .find(|grant| {
                    grant.unit == service.unit
                        && grant.protocol == spec.protocol
                        && grant.interface == spec.interface
                        && grant.ports.contains(&spec.port)
                })
                .copied();
            if let Some(grant) = grant_for_unit {
                if !grant_installs_executable(&grant, &manifest.files) {
                    bail!(
                        "package {package} unit {} declares {} outside loopback but does not install the granted executable {}; the LAN grant is pinned to that binary",
                        service.unit,
                        spec.describe(),
                        grant.executable
                    );
                }
            }
            if !grants_for(package)
                .into_iter()
                .any(|grant| grant_covers(grant, &service.unit, spec, &manifest.files))
            {
                bail!(
                    "package {package} unit {} declares {} outside loopback; the docs/28 LAN allowlist grants AirPlay/CarPlay media only to the pinned unit and executable, and this declaration matches none",
                    service.unit,
                    spec.describe()
                );
            }
        }
    }
    for grant in grants_for(package) {
        if !grant_installs_executable(grant, &manifest.files) {
            bail!(
                "package {package} unit {} cannot hold its LAN grant for {} {}:{} on {} because {} is not installed by this package",
                grant.unit,
                grant.protocol,
                grant.address,
                grant.ports[0],
                grant.interface,
                grant.executable
            );
        }
        for &port in grant.ports {
            let declared = services.iter().any(|service| {
                service.unit == grant.unit
                    && service.listen.iter().any(|spec| {
                        spec.port == port
                            && grant_covers(grant, &service.unit, spec, &manifest.files)
                    })
            });
            if !declared {
                bail!(
                    "package {package} unit {} does not declare its approved LAN grant {} {}:{} on {}; manifest listen must equal the approved inventory exactly",
                    grant.unit,
                    grant.protocol,
                    grant.address,
                    port,
                    grant.interface
                );
            }
        }
    }
    Ok(())
}

pub fn inventory_ports(scope: ListenScope, protocol: &str) -> Vec<u16> {
    let mut ports: Vec<u16> = INVENTORY
        .iter()
        .filter(|entry| entry.scope == scope && entry.protocol == protocol)
        .map(|entry| entry.port)
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

fn port_set(ports: &[u16]) -> String {
    let list: Vec<String> = ports.iter().map(|p| p.to_string()).collect();
    match list.len() {
        0 => String::new(),
        1 => list[0].clone(),
        _ => format!("{{ {} }}", list.join(", ")),
    }
}

/// The ruleset text. Loopback traffic is accepted, pinned LAN grants and
/// platform-owned exceptions are accepted, and every inventory loopback port
/// is dropped on a non-loopback ingress interface.
pub fn render_ruleset() -> String {
    let mut text = String::new();
    text.push_str("#!/usr/sbin/nft -f\n");
    text.push_str("# generated by scourged from the approved inventory (docs/28)\n");
    text.push_str("# do not edit: rewritten at boot and after every commit\n");
    text.push_str(&format!("add table inet {TABLE}\n"));
    text.push_str(&format!("delete table inet {TABLE}\n"));
    text.push_str(&format!("table inet {TABLE} {{\n"));
    text.push_str("  chain input {\n");
    text.push_str("    type filter hook input priority 0; policy accept;\n");
    text.push_str("    iifname \"lo\" accept\n");
    // Grants that share an interface and port set render once.
    let mut lan_rules: BTreeSet<(&str, &str, Vec<u16>)> = BTreeSet::new();
    for grant in LAN_GRANTS {
        lan_rules.insert((grant.interface, grant.protocol, grant.ports.to_vec()));
    }
    for (interface, protocol, ports) in &lan_rules {
        text.push_str(&format!(
            "    iifname \"{}\" {} dport {} accept\n",
            interface,
            protocol,
            port_set(ports)
        ));
    }
    // The grant is confined to its interface: the same port is dropped when it
    // arrives on any other interface, even if the daemon bound 0.0.0.0.
    for (interface, protocol, ports) in lan_rules {
        text.push_str(&format!(
            "    iifname != \"{}\" {} dport {} drop\n",
            interface,
            protocol,
            port_set(&ports)
        ));
    }
    for exception in PLATFORM_EXCEPTIONS {
        if exception.interface == "*" {
            text.push_str(&format!(
                "    {} dport {} accept\n",
                exception.protocol, exception.port
            ));
        } else {
            text.push_str(&format!(
                "    iifname \"{}\" {} dport {} accept\n",
                exception.interface, exception.protocol, exception.port
            ));
        }
    }
    for protocol in ["tcp", "udp"] {
        let ports = inventory_ports(ListenScope::Loopback, protocol);
        if ports.is_empty() {
            continue;
        }
        text.push_str(&format!(
            "    iifname != \"lo\" {} dport {} drop\n",
            protocol,
            port_set(&ports)
        ));
    }
    text.push_str("  }\n}");
    text.push('\n');
    text
}

pub fn ruleset_path(paths: &Paths) -> PathBuf {
    paths.state().join("netpolicy.nft")
}

pub fn report_path(paths: &Paths) -> PathBuf {
    paths.state().join("netpolicy.json")
}

pub fn log_path(paths: &Paths) -> PathBuf {
    paths.logs().join("netpolicy.log")
}

fn nft_binary() -> Option<String> {
    // A test or a rescue image can point at a different binary; an empty value
    // means "no nft", which fails closed instead of silently skipping.
    if let Ok(value) = std::env::var("SCOURGE_NFT") {
        let value = value.trim();
        return if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        };
    }
    NFT_CANDIDATES
        .iter()
        .copied()
        .find(|candidate| Path::new(candidate).is_file())
        .map(str::to_string)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct BoundSocket {
    pub protocol: String,
    pub address: String,
    pub port: u16,
    /// `/proc/net` inode; 0 when the table did not carry one.
    #[serde(default)]
    pub inode: u64,
}

impl BoundSocket {
    pub fn is_loopback(&self) -> bool {
        is_loopback_address(&self.address)
    }

    pub fn describe(&self) -> String {
        format!("{} {}:{}", self.protocol, self.address, self.port)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Violation {
    pub protocol: String,
    pub address: String,
    pub port: u16,
    pub detail: String,
}

/// Parse one `/proc/net/{tcp,tcp6,udp,udp6}` table. Only listening sockets are
/// reported: `0A` for TCP and `07` (unconnected) for UDP.
pub fn parse_proc_table(text: &str, protocol: &str, family: u8) -> Vec<BoundSocket> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 4 {
            continue;
        }
        let state = fields[3];
        let listening = if protocol == "tcp" { state == "0A" } else { state == "07" };
        if !listening {
            continue;
        }
        let Some((raw_address, raw_port)) = fields[1].split_once(':') else {
            continue;
        };
        let Ok(port) = u16::from_str_radix(raw_port, 16) else {
            continue;
        };
        let Some(address) = decode_proc_address(raw_address, family) else {
            continue;
        };
        let inode = fields
            .get(9)
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        out.push(BoundSocket {
            protocol: protocol.to_string(),
            address,
            port,
            inode,
        });
    }
    out
}

fn decode_proc_address(raw: &str, family: u8) -> Option<String> {
    if family == 4 {
        if raw.len() != 8 {
            return None;
        }
        let value = u32::from_str_radix(raw, 16).ok()?;
        let octets = value.to_le_bytes();
        Some(format!(
            "{}.{}.{}.{}",
            octets[0], octets[1], octets[2], octets[3]
        ))
    } else {
        if raw.len() != 32 {
            return None;
        }
        let mut bytes = [0u8; 16];
        for word in 0..4 {
            let chunk = &raw[word * 8..word * 8 + 8];
            let value = u32::from_str_radix(chunk, 16).ok()?;
            bytes[word * 4..word * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        Some(std::net::Ipv6Addr::from(bytes).to_string())
    }
}

/// Live listeners, read from a `/proc` root (a directory override makes the
/// audit unit-testable without root).
pub fn read_bound_sockets(proc_root: &Path) -> Vec<BoundSocket> {
    let mut out = Vec::new();
    for (name, protocol, family) in [
        ("net/tcp", "tcp", 4u8),
        ("net/tcp6", "tcp", 6u8),
        ("net/udp", "udp", 4u8),
        ("net/udp6", "udp", 6u8),
    ] {
        let path = proc_root.join(name);
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        out.extend(parse_proc_table(&text, protocol, family));
    }
    out.sort_by(|a, b| {
        (a.protocol.as_str(), a.port, a.address.as_str())
            .cmp(&(b.protocol.as_str(), b.port, b.address.as_str()))
    });
    out.dedup_by(|a, b| {
        a.protocol == b.protocol && a.port == b.port && a.address == b.address
    });
    out
}

fn violation(socket: &BoundSocket, detail: String) -> Violation {
    Violation {
        protocol: socket.protocol.clone(),
        address: socket.address.clone(),
        port: socket.port,
        detail,
    }
}

fn is_unspecified(address: &str) -> bool {
    address
        .parse::<IpAddr>()
        .map(|ip| ip.is_unspecified())
        .unwrap_or(false)
}

fn interface_for<'a>(
    interfaces: &'a BTreeMap<String, Vec<IpAddr>>,
    address: &str,
) -> Option<&'a str> {
    let ip: IpAddr = address.parse().ok()?;
    interfaces
        .iter()
        .find(|(_, addresses)| addresses.contains(&ip))
        .map(|(name, _)| name.as_str())
}

/// A non-loopback socket is expected only when a platform exception names its
/// protocol and port, or when a pinned LAN grant covers it *on its approved
/// interface* and the owning executable is the granted one. Everything else is
/// a violation; an owner that cannot be resolved is a violation, not a pass.
pub fn audit(
    bound: &[BoundSocket],
    interfaces: &BTreeMap<String, Vec<IpAddr>>,
    owners: &HashMap<u64, String>,
) -> Vec<Violation> {
    let mut out = Vec::new();
    for socket in bound {
        if socket.is_loopback() {
            continue;
        }
        if PLATFORM_EXCEPTIONS
            .iter()
            .any(|exception| exception.protocol == socket.protocol && exception.port == socket.port)
        {
            continue;
        }
        let grants: Vec<&LanGrant> = LAN_GRANTS
            .iter()
            .filter(|grant| grant.protocol == socket.protocol && grant.ports.contains(&socket.port))
            .collect();
        if grants.is_empty() {
            out.push(violation(
                socket,
                format!(
                    "unexpected non-loopback listener {}:{} ({}) — no approved inventory row",
                    socket.address, socket.port, socket.protocol
                ),
            ));
            continue;
        }
        if is_unspecified(&socket.address) {
            out.push(violation(
                socket,
                format!(
                    "{}:{} binds every interface ({}); the grant is pinned to {} — bind the interface address",
                    socket.address, socket.port, socket.protocol, grants[0].interface
                ),
            ));
            continue;
        }
        let Some(interface) = interface_for(interfaces, &socket.address) else {
            out.push(violation(
                socket,
                format!(
                    "{}:{} ({}) is not assigned to any local interface; the grant is pinned to {}",
                    socket.address, socket.port, socket.protocol, grants[0].interface
                ),
            ));
            continue;
        };
        // Several grants may share a port (airplay and its owner-override both
        // hold tcp/7100 on wlan0); the listener is legitimate when its owner is
        // any of the granted executables for this interface.
        let candidates: Vec<&LanGrant> = grants
            .iter()
            .copied()
            .filter(|grant| grant.interface == interface)
            .collect();
        if candidates.is_empty() {
            out.push(violation(
                socket,
                format!(
                    "{}:{} ({}) is reachable on {}, but the grant is pinned to {}",
                    socket.address, socket.port, socket.protocol, interface, grants[0].interface
                ),
            ));
            continue;
        }
        let expected: Vec<&str> = candidates.iter().map(|grant| grant.executable).collect();
        match owners.get(&socket.inode) {
            Some(owner) if expected.contains(&owner.as_str()) => {}
            Some(owner) => out.push(violation(
                socket,
                format!(
                    "{}:{} ({}) is owned by {}, none of the granted executables ({})",
                    socket.address,
                    socket.port,
                    socket.protocol,
                    owner,
                    expected.join(", ")
                ),
            )),
            None => out.push(violation(
                socket,
                format!(
                    "{}:{} ({}) owner is unverified (inode {} has no /proc fd match); cannot prove one of ({}) owns it",
                    socket.address,
                    socket.port,
                    socket.protocol,
                    socket.inode,
                    expected.join(", ")
                ),
            )),
        }
    }
    out
}

/// Interface -> addresses, from `getifaddrs`. The audit uses it to prove a
/// granted media listener sits on the approved interface.
pub fn interface_addresses() -> BTreeMap<String, Vec<IpAddr>> {
    let mut map: BTreeMap<String, Vec<IpAddr>> = BTreeMap::new();
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 {
            return map;
        }
        let mut cursor = head;
        while !cursor.is_null() {
            let entry = &*cursor;
            if !entry.ifa_addr.is_null() {
                let name = CStr::from_ptr(entry.ifa_name).to_string_lossy().to_string();
                let family = (*entry.ifa_addr).sa_family as i32;
                if family == libc::AF_INET {
                    let sock = &*(entry.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(u32::from_be(sock.sin_addr.s_addr));
                    map.entry(name).or_default().push(IpAddr::V4(ip));
                } else if family == libc::AF_INET6 {
                    let sock = &*(entry.ifa_addr as *const libc::sockaddr_in6);
                    let ip = Ipv6Addr::from(sock.sin6_addr.s6_addr);
                    map.entry(name).or_default().push(IpAddr::V6(ip));
                }
            }
            cursor = entry.ifa_next;
        }
        libc::freeifaddrs(head);
    }
    map
}

/// Socket inode -> executable path, scanned from `/proc/<pid>/fd`. Unreadable
/// processes are simply absent; the audit treats a missing owner as a
/// violation because it cannot prove the granted executable owns the socket.
pub fn socket_owners(proc_root: &Path) -> HashMap<u64, String> {
    let mut owners = HashMap::new();
    let Ok(entries) = fs::read_dir(proc_root) else {
        return owners;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let pid_dir = entry.path();
        let exe = fs::read_link(pid_dir.join("exe"))
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default();
        let Ok(fds) = fs::read_dir(pid_dir.join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(target) = fs::read_link(fd.path()) else {
                continue;
            };
            let target = target.to_string_lossy();
            let Some(inode) = target
                .strip_prefix("socket:[")
                .and_then(|rest| rest.strip_suffix(']'))
            else {
                continue;
            };
            if let Ok(inode) = inode.parse::<u64>() {
                owners.entry(inode).or_insert_with(|| exe.clone());
            }
        }
    }
    owners
}

/// `scourged`/`scourge-term` refuse a bind outside loopback. The flag exists
/// for tests and diagnostics, not for exposing the API.
pub fn validate_bind(bind: &str) -> Result<()> {
    let address = bind
        .rsplit_once(':')
        .map(|(host, _)| host.trim_matches(['[', ']']))
        .with_context(|| format!("{bind} is not host:port"))?;
    if !is_loopback_address(address) {
        bail!(
            "{bind} is not a loopback address; docs/28 keeps every control plane on loopback (use 127.0.0.1:<port>)"
        );
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub at: u64,
    pub ruleset_path: String,
    pub ruleset_sha256: String,
    /// False when `nft` is missing or the kernel refused the replace.
    pub ruleset_applied: bool,
    pub apply_detail: String,
    pub listeners: Vec<BoundSocket>,
    pub violations: Vec<Violation>,
}

impl Report {
    /// Fail closed: a clean audit is not a pass unless the ruleset is actually
    /// loaded. `--apply` exits non-zero when nft is missing or refused.
    pub fn ok(&self) -> bool {
        self.ruleset_applied && self.violations.is_empty()
    }

    pub fn audit_clean(&self) -> bool {
        self.violations.is_empty()
    }
}

pub fn load_report(paths: &Paths) -> Option<Report> {
    let text = fs::read_to_string(report_path(paths)).ok()?;
    serde_json::from_str(&text).ok()
}

fn log(paths: &Paths, line: &str) {
    let stamp = crate::util::now_epoch();
    let _ = crate::util::append_bounded(
        &log_path(paths),
        &format!("{stamp} {line}"),
        LOG_MAX_BYTES,
    );
}

fn apply_ruleset(path: &Path) -> (bool, String) {
    let Some(binary) = nft_binary() else {
        return (
            false,
            "nft not installed; ruleset written but not applied".to_string(),
        );
    };
    match Command::new(&binary).arg("-f").arg(path).output() {
        Ok(output) if output.status.success() => (true, format!("{binary} -f ok")),
        Ok(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            (
                false,
                format!(
                    "{binary} -f failed ({}): {}",
                    output.status,
                    stderr.trim().lines().next().unwrap_or("")
                ),
            )
        }
        Err(error) => (false, format!("{binary} -f could not run: {error}")),
    }
}

/// Render, replace and audit. Called at boot and after each commit; a failure
/// is recorded and logged, never fatal to the transaction that triggered it.
pub fn refresh(paths: &Paths) -> Result<Report> {
    refresh_with(paths, Path::new("/proc"), true)
}

pub fn refresh_with(paths: &Paths, proc_root: &Path, apply: bool) -> Result<Report> {
    refresh_scoped(paths, proc_root, &interface_addresses(), apply)
}

/// Audit-injectable refresh: `interfaces` stands in for `getifaddrs` so the
/// audit can be tested with a synthetic wlan0/eth0 layout.
pub fn refresh_scoped(
    paths: &Paths,
    proc_root: &Path,
    interfaces: &BTreeMap<String, Vec<IpAddr>>,
    apply: bool,
) -> Result<Report> {
    let ruleset = render_ruleset();
    let ruleset_file = ruleset_path(paths);
    crate::util::ensure_parent(&ruleset_file)?;
    fs::write(&ruleset_file, ruleset.as_bytes())
        .with_context(|| format!("cannot write {}", ruleset_file.display()))?;
    let (applied, detail) = if apply {
        apply_ruleset(&ruleset_file)
    } else {
        (false, "apply disabled".to_string())
    };
    let listeners = read_bound_sockets(proc_root);
    let owners = socket_owners(proc_root);
    let violations = audit(&listeners, interfaces, &owners);
    let report = Report {
        at: crate::util::now_epoch(),
        ruleset_path: ruleset_file.display().to_string(),
        ruleset_sha256: crate::util::sha256_bytes(ruleset.as_bytes()),
        ruleset_applied: applied,
        apply_detail: detail,
        listeners,
        violations,
    };
    fs::write(report_path(paths), serde_json::to_vec_pretty(&report)?)?;
    log(
        paths,
        &format!(
            "refresh table={TABLE} applied={} listeners={} violations={} detail={}",
            report.ruleset_applied,
            report.listeners.len(),
            report.violations.len(),
            report.apply_detail
        ),
    );
    for violation in &report.violations {
        log(paths, &format!("VIOLATION {}", violation.detail));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Manifest, PriorState, ServiceSpec};

    fn service(unit: &str, listen: Vec<ListenSpec>) -> ServiceSpec {
        ServiceSpec {
            unit: unit.to_string(),
            enable: false,
            start: None,
            runtime_control: false,
            listen,
        }
    }

    fn spec(protocol: &str, address: &str, port: u16, scope: ListenScope) -> ListenSpec {
        ListenSpec {
            protocol: protocol.to_string(),
            address: address.to_string(),
            port,
            scope,
            interface: if scope == ListenScope::Lan {
                "wlan0".to_string()
            } else {
                String::new()
            },
        }
    }

    fn file(destination: &str) -> FileSpec {
        FileSpec {
            payload: "p".to_string(),
            destination: destination.to_string(),
            sha256: "0".repeat(64),
            size: 0,
            mode: 0o644,
            uid: 0,
            gid: 0,
            prior: PriorState::Absent,
            preserve_xattrs: false,
        }
    }

    fn manifest(id: &str, services: Vec<ServiceSpec>, files: Vec<FileSpec>) -> Manifest {
        serde_json::from_value(serde_json::json!({
            "schema": 2,
            "id": id,
            "version": "1.0.0",
            "services": services,
            "files": files,
        }))
        .unwrap()
    }

    fn bed_socket(protocol: &str, address: &str, port: u16, inode: u64) -> BoundSocket {
        BoundSocket {
            protocol: protocol.to_string(),
            address: address.to_string(),
            port,
            inode,
        }
    }

    fn interfaces() -> BTreeMap<String, Vec<IpAddr>> {
        let mut map: BTreeMap<String, Vec<IpAddr>> = BTreeMap::new();
        map.insert("lo".to_string(), vec!["127.0.0.1".parse().unwrap()]);
        map.insert("wlan0".to_string(), vec!["198.51.100.20".parse().unwrap()]);
        map.insert("eth0".to_string(), vec!["198.51.100.30".parse().unwrap()]);
        map
    }

    fn airplay_manifest(files: Vec<FileSpec>) -> Manifest {
        manifest(
            "airplay",
            vec![service(
                "airplay-receiver.service",
                vec![
                    spec("tcp", "127.0.0.1", 8096, ListenScope::Loopback),
                    spec("tcp", "0.0.0.0", 7100, ListenScope::Lan),
                    spec("tcp", "0.0.0.0", 7101, ListenScope::Lan),
                    spec("tcp", "0.0.0.0", 7102, ListenScope::Lan),
                    spec("udp", "0.0.0.0", 7100, ListenScope::Lan),
                    spec("udp", "0.0.0.0", 7101, ListenScope::Lan),
                    spec("udp", "0.0.0.0", 7102, ListenScope::Lan),
                ],
            )],
            files,
        )
    }

    #[test]
    fn loopback_detection_covers_v4_v6_and_wildcards() {
        assert!(is_loopback_address("127.0.0.1"));
        assert!(is_loopback_address("127.9.9.9"));
        assert!(is_loopback_address("::1"));
        assert!(!is_loopback_address("0.0.0.0"));
        assert!(!is_loopback_address("::"));
        assert!(!is_loopback_address("198.51.100.9"));
        assert!(!is_loopback_address("localhost"));
    }

    #[test]
    fn validate_bind_accepts_only_loopback() {
        assert!(validate_bind("127.0.0.1:8094").is_ok());
        assert!(validate_bind("[::1]:8094").is_ok());
        assert!(validate_bind("0.0.0.0:8094").is_err());
        assert!(validate_bind("198.51.100.9:8094").is_err());
        assert!(validate_bind("localhost:8094").is_err());
        assert!(validate_bind("nonsense").is_err());
    }

    #[test]
    fn shape_rejects_lan_scope_on_a_loopback_address() {
        let error = validate_declarations(
            "demo",
            &[service(
                "demo.service",
                vec![spec("tcp", "127.0.0.1", 9000, ListenScope::Lan)],
            )],
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("demo.service"), "{error}");
        assert!(error.contains("127.0.0.1"), "{error}");
    }

    #[test]
    fn shape_rejects_wildcard_declared_as_loopback() {
        let error = validate_declarations(
            "demo",
            &[service(
                "demo.service",
                vec![spec("tcp", "0.0.0.0", 9000, ListenScope::Loopback)],
            )],
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("0.0.0.0"), "{error}");
        assert!(error.contains("not loopback"), "{error}");
    }

    #[test]
    fn shape_rejects_hostnames_and_duplicates() {
        assert!(validate_declarations(
            "demo",
            &[service(
                "demo.service",
                vec![spec("tcp", "localhost", 9000, ListenScope::Loopback)]
            )]
        )
        .is_err());
        assert!(validate_declarations(
            "demo",
            &[service(
                "demo.service",
                vec![
                    spec("tcp", "127.0.0.1", 9000, ListenScope::Loopback),
                    spec("tcp", "127.0.0.1", 9000, ListenScope::Loopback),
                ]
            )]
        )
        .is_err());
    }

    #[test]
    fn authorize_rejects_lan_for_a_package_that_is_not_allowlisted() {
        let error = authorize(&manifest(
            "demo",
            vec![service(
                "demo.service",
                vec![spec("tcp", "0.0.0.0", 9000, ListenScope::Lan)],
            )],
            vec![file("/etc/systemd/system/demo.service")],
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("demo.service"), "{error}");
        assert!(error.contains("0.0.0.0:9000"), "{error}");
        assert!(error.contains("allowlist"), "{error}");
        assert!(error.contains("matches none"), "{error}");
    }

    #[test]
    fn authorize_accepts_loopback_only_packages() {
        authorize(&manifest(
            "demo",
            vec![service(
                "demo.service",
                vec![spec("tcp", "127.0.0.1", 9000, ListenScope::Loopback)],
            )],
            vec![file("/etc/systemd/system/demo.service")],
        ))
        .unwrap();
    }

    #[test]
    fn authorize_accepts_the_airplay_media_grant_and_keeps_control_loopback() {
        let grant = &LAN_GRANTS[0];
        authorize(&airplay_manifest(vec![
            file("/etc/systemd/system/airplay-receiver.service"),
            file(grant.executable),
        ]))
        .unwrap();
    }

    #[test]
    fn authorize_rejects_a_partial_airplay_media_grant() {
        let grant = &LAN_GRANTS[0];
        let error = authorize(&manifest(
            "airplay",
            vec![service(
                "airplay-receiver.service",
                vec![
                    spec("tcp", "127.0.0.1", 8096, ListenScope::Loopback),
                    spec("tcp", "0.0.0.0", 7100, ListenScope::Lan),
                    spec("udp", "0.0.0.0", 7100, ListenScope::Lan),
                ],
            )],
            vec![file(grant.executable)],
        ))
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("does not declare its approved LAN grant"),
            "{error}"
        );
        assert!(error.contains("0.0.0.0:7101"), "{error}");
    }

    #[test]
    fn authorize_rejects_an_airplay_media_port_the_grant_does_not_name() {
        let grant = &LAN_GRANTS[0];
        let error = authorize(&manifest(
            "airplay",
            vec![service(
                "airplay-receiver.service",
                vec![
                    spec("tcp", "127.0.0.1", 8096, ListenScope::Loopback),
                    spec("tcp", "0.0.0.0", 7100, ListenScope::Lan),
                    spec("tcp", "0.0.0.0", 7101, ListenScope::Lan),
                    spec("tcp", "0.0.0.0", 7102, ListenScope::Lan),
                    spec("udp", "0.0.0.0", 7100, ListenScope::Lan),
                    spec("udp", "0.0.0.0", 7101, ListenScope::Lan),
                    spec("udp", "0.0.0.0", 7102, ListenScope::Lan),
                    spec("tcp", "0.0.0.0", 7000, ListenScope::Lan),
                ],
            )],
            vec![grant.executable.to_string()].iter().map(|p| file(p)).collect(),
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("airplay-receiver.service"), "{error}");
        assert!(error.contains("0.0.0.0:7000"), "{error}");
    }

    #[test]
    fn authorize_rejects_a_second_unit_borrowing_the_grant() {
        let grant = &LAN_GRANTS[0];
        let error = authorize(&manifest(
            "airplay",
            vec![
                service(
                    "airplay-receiver.service",
                    vec![
                        spec("tcp", "127.0.0.1", 8096, ListenScope::Loopback),
                        spec("tcp", "0.0.0.0", 7100, ListenScope::Lan),
                        spec("tcp", "0.0.0.0", 7101, ListenScope::Lan),
                        spec("tcp", "0.0.0.0", 7102, ListenScope::Lan),
                        spec("udp", "0.0.0.0", 7100, ListenScope::Lan),
                        spec("udp", "0.0.0.0", 7101, ListenScope::Lan),
                        spec("udp", "0.0.0.0", 7102, ListenScope::Lan),
                    ],
                ),
                service(
                    "other.service",
                    vec![spec("tcp", "0.0.0.0", 7100, ListenScope::Lan)],
                ),
            ],
            vec![file(grant.executable)],
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("other.service"), "{error}");
    }

    #[test]
    fn authorize_requires_the_grant_to_be_declared() {
        let grant = &LAN_GRANTS[0];
        let error = authorize(&manifest(
            "airplay",
            vec![service(
                "airplay-receiver.service",
                vec![spec("tcp", "127.0.0.1", 8096, ListenScope::Loopback)],
            )],
            vec![file(grant.executable)],
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("airplay-receiver.service"), "{error}");
        assert!(error.contains("7100"), "{error}");
    }

    #[test]
    fn authorize_rejects_a_grant_unit_running_a_different_executable() {
        let grant = &LAN_GRANTS[0];
        let error = authorize(&airplay_manifest(vec![
            file("/etc/systemd/system/airplay-receiver.service"),
            file("/app/share/scourge/packages/airplay/bin/other-receiver"),
        ]))
        .unwrap_err()
        .to_string();
        assert!(error.contains("airplay-receiver.service"), "{error}");
        assert!(error.contains(grant.executable), "{error}");
        assert!(error.contains("does not install the granted executable"), "{error}");
    }

    #[test]
    fn ruleset_pins_grants_exceptions_and_loopback_ports() {
        let text = render_ruleset();
        assert!(text.contains(&format!("table inet {TABLE}")), "{text}");
        assert!(text.contains("iifname \"lo\" accept"), "{text}");
        assert!(text.contains("iifname \"wlan0\" tcp dport 7100 accept"), "{text}");
        assert!(text.contains("iifname != \"lo\" tcp dport"), "{text}");
        for port in ["8091", "8092", "8094", "8095", "8096", "8097", "8098", "8099"] {
            assert!(text.contains(port), "missing drop for {port}: {text}");
        }
        assert!(text.contains("udp dport 5353 accept"), "{text}");
        assert!(text.contains("7000"), "{text}");
    }

    #[test]
    fn ruleset_confines_the_media_port_to_the_approved_interface() {
        let text = render_ruleset();
        assert!(
            text.contains("iifname != \"wlan0\" tcp dport 7100 drop"),
            "media port must be dropped on other interfaces: {text}"
        );
    }

    #[test]
    fn proc_parsing_handles_v4_and_v6_listeners() {
        let tcp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   \
 0: 0100007F:1FA0 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1 1 0\n   \
 1: 00000000:1F9A 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 1 1 0\n   \
 2: 0100007F:1F9B 00000000:0000 01 00000000:00000000 00:00000000 00000000     0        0 1 1 0\n";
        let sockets = parse_proc_table(tcp, "tcp", 4);
        assert_eq!(sockets.len(), 2);
        assert_eq!(sockets[0].address, "127.0.0.1");
        assert_eq!(sockets[0].port, 8096);
        assert_eq!(sockets[0].inode, 1);
        assert!(sockets[0].is_loopback());
        assert_eq!(sockets[1].address, "0.0.0.0");
        assert_eq!(sockets[1].port, 8090);
        assert!(!sockets[1].is_loopback());

        let tcp6 = "  sl  local_address                         remote_address                        st\n   \
 0: 00000000000000000000000001000000:1FA0 00000000000000000000000000000000:0000 0A\n   \
 1: 00000000000000000000000000000000:1F9A 00000000000000000000000000000000:0000 0A\n";
        let sockets = parse_proc_table(tcp6, "tcp", 6);
        assert_eq!(sockets.len(), 2);
        assert_eq!(sockets[0].address, "::1");
        assert_eq!(sockets[1].address, "::");
        assert!(sockets[0].is_loopback());
        assert!(!sockets[1].is_loopback());
    }

    #[test]
    fn audit_flags_unexpected_non_loopback_listeners_only() {
        let bound = vec![
            bed_socket("tcp", "127.0.0.1", 8094, 1),
            bed_socket("tcp", "0.0.0.0", 22, 2),
            bed_socket("udp", "0.0.0.0", 5353, 3),
            bed_socket("tcp", "198.51.100.20", 9001, 4),
        ];
        let violations = audit(&bound, &interfaces(), &HashMap::new());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert_eq!(violations[0].port, 9001);
    }

    #[test]
    fn audit_accepts_the_granted_executable_on_the_approved_interface() {
        let grant = &LAN_GRANTS[0];
        let bound = vec![bed_socket("tcp", "198.51.100.20", 7100, 42)];
        let mut owners = HashMap::new();
        owners.insert(42u64, grant.executable.to_string());
        assert!(audit(&bound, &interfaces(), &owners).is_empty());
    }

    #[test]
    fn audit_flags_the_media_port_on_a_non_approved_interface() {
        let grant = &LAN_GRANTS[0];
        let bound = vec![bed_socket("tcp", "198.51.100.30", 7100, 42)];
        let mut owners = HashMap::new();
        owners.insert(42u64, grant.executable.to_string());
        let violations = audit(&bound, &interfaces(), &owners);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].detail.contains("eth0"), "{violations:?}");
        assert!(violations[0].detail.contains("wlan0"), "{violations:?}");
    }

    #[test]
    fn audit_flags_a_wildcard_media_bind() {
        let grant = &LAN_GRANTS[0];
        let bound = vec![bed_socket("tcp", "0.0.0.0", 7100, 42)];
        let mut owners = HashMap::new();
        owners.insert(42u64, grant.executable.to_string());
        let violations = audit(&bound, &interfaces(), &owners);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(
            violations[0].detail.contains("every interface"),
            "{violations:?}"
        );
    }

    #[test]
    fn audit_flags_the_media_port_owned_by_the_wrong_executable() {
        let bound = vec![bed_socket("tcp", "198.51.100.20", 7100, 42)];
        let mut owners = HashMap::new();
        owners.insert(
            42u64,
            "/app/share/scourge/packages/airplay/bin/other-receiver".to_string(),
        );
        let violations = audit(&bound, &interfaces(), &owners);
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(
            violations[0].detail.contains("none of the granted executables"),
            "{violations:?}"
        );
    }

    #[test]
    fn audit_accepts_the_owner_override_executable() {
        // airplay and airplay-owner-override share tcp/7100 on wlan0; the
        // second package is a legitimate owner, not a wrong executable.
        let grant = LAN_GRANTS
            .iter()
            .find(|grant| grant.package == "airplay-owner-override")
            .unwrap();
        let bound = vec![bed_socket("tcp", "198.51.100.20", 7100, 43)];
        let mut owners = HashMap::new();
        owners.insert(43u64, grant.executable.to_string());
        let violations = audit(&bound, &interfaces(), &owners);
        assert!(violations.is_empty(), "{violations:?}");
    }

    #[test]
    fn inventory_rows_pin_the_interface_and_executable() {
        for entry in INVENTORY {
            assert!(!entry.executable.is_empty(), "{entry:?}");
            match entry.scope {
                ListenScope::Loopback => {
                    assert_eq!(entry.interface, "lo", "{entry:?}");
                    assert_eq!(entry.address, "127.0.0.1", "{entry:?}");
                }
                ListenScope::Lan => {
                    assert_eq!(entry.interface, "wlan0", "{entry:?}");
                    assert_eq!(entry.address, "0.0.0.0", "{entry:?}");
                }
            }
        }
    }

    #[test]
    fn audit_flags_an_unresolvable_owner() {
        let bound = vec![bed_socket("tcp", "198.51.100.20", 7100, 42)];
        let violations = audit(&bound, &interfaces(), &HashMap::new());
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].detail.contains("unverified"), "{violations:?}");
    }

    #[test]
    fn ok_requires_an_applied_ruleset() {
        let base = Report {
            at: 0,
            ruleset_path: "x".into(),
            ruleset_sha256: "0".repeat(64),
            ruleset_applied: true,
            apply_detail: "ok".into(),
            listeners: Vec::new(),
            violations: Vec::new(),
        };
        assert!(base.ok());
        assert!(!Report {
            ruleset_applied: false,
            ..base.clone()
        }
        .ok());
        assert!(!Report {
            violations: vec![Violation {
                protocol: "tcp".into(),
                address: "0.0.0.0".into(),
                port: 9000,
                detail: "x".into(),
            }],
            ..base.clone()
        }
        .ok());
    }

    #[test]
    fn socket_owners_resolves_fd_symlinks() {
        let root = std::env::temp_dir().join(format!(
            "scourge-netpolicy-proc-{}-{}",
            std::process::id(),
            crate::util::now_epoch()
        ));
        let pid = root.join("4321");
        fs::create_dir_all(pid.join("fd")).unwrap();
        std::os::unix::fs::symlink("/app/share/scourge/packages/airplay/bin/airplay-receiver",
            pid.join("exe")).unwrap();
        std::os::unix::fs::symlink("socket:[77]", pid.join("fd/9")).unwrap();
        std::os::unix::fs::symlink("/dev/null", pid.join("fd/10")).unwrap();
        let owners = socket_owners(&root);
        assert_eq!(
            owners.get(&77).map(String::as_str),
            Some("/app/share/scourge/packages/airplay/bin/airplay-receiver")
        );
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn interface_addresses_includes_loopback() {
        let map = interface_addresses();
        assert!(map.contains_key("lo"), "{map:?}");
        assert!(
            map["lo"].iter().any(|ip| ip.is_loopback()),
            "loopback address missing: {map:?}"
        );
    }

    #[test]
    fn refresh_records_a_report_and_logs_violations() {
        let root = std::env::temp_dir().join(format!(
            "scourge-netpolicy-{}-{}",
            std::process::id(),
            crate::util::now_epoch()
        ));
        let paths = Paths {
            root: root.join("rw_data/scourge"),
            fs_root: root.clone(),
        };
        paths.ensure_dirs().unwrap();
        let proc_root = root.join("proc");
        fs::create_dir_all(proc_root.join("net")).unwrap();
        fs::write(
            proc_root.join("net/tcp"),
            "  sl  local_address rem_address st\n   \
 0: 0100007F:1FA0 00000000:0000 0A\n   \
 1: 0100007F:2328 00000000:0000 0A\n",
        )
        .unwrap();
        let report = refresh_scoped(&paths, &proc_root, &interfaces(), false).unwrap();
        assert!(!report.ruleset_applied);
        assert!(!report.ok(), "audit-only is not a pass");
        assert!(report.audit_clean());
        let report = refresh_scoped(&paths, &proc_root, &interfaces(), false).unwrap();
        assert_eq!(report.violations.len(), 0, "{:?}", report.violations);
        // A listener outside the inventory is a violation.
        fs::write(
            proc_root.join("net/tcp"),
            "  sl  local_address rem_address st\n   \
 0: 00000000:2329 00000000:0000 0A\n",
        )
        .unwrap();
        let report = refresh_scoped(&paths, &proc_root, &interfaces(), false).unwrap();
        assert_eq!(report.violations.len(), 1, "{:?}", report.violations);
        assert!(ruleset_path(&paths).is_file());
        let log = fs::read_to_string(log_path(&paths)).unwrap();
        assert!(log.contains("VIOLATION"), "{log}");
        let stored = load_report(&paths).unwrap();
        assert_eq!(stored.violations.len(), 1);
        fs::remove_dir_all(&root).ok();
    }
}
