// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! abrp-forwarder — A Better Routeplanner telemetry bridge.

use std::collections::VecDeque;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::os::unix::io::FromRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const VERSION: &str = "2026-12-16.2";
const FEED_MAGIC: u32 = 0x3154_4650;
const FEED_VERSION: u16 = 1;
const SPOOL_MAGIC: u32 = 0x3152_5041;
const SPOOL_VERSION: u16 = 1;
const MAX_BATCH: usize = 10;
const MAX_MEM_POINTS: usize = 1024;
const DEFAULT_API_URL: &str = "https://api.iternio.com/1/tlm/bulk";
const DEFAULT_SPOOL_DIR: &str = "/log_data/scourge/abrp/spool";
const DEFAULT_METRICS_PATH: &str = "/log_data/scourge/abrp/metrics.json";
const DEFAULT_SPOOL_MAX_BYTES: u64 = 25 * 1024 * 1024;
const DEFAULT_CONFIG_PATH: &str = "/rw_data/abrp/config.json";
const OPENSSL: &str = "/usr/bin/openssl";
const CA_FILE: &str = "/etc/ssl/certs/ca-certificates.crt";

const VALID_SPEED: u32 = 1 << 0;
const VALID_GPS: u32 = 1 << 1;
const VALID_ELEVATION: u32 = 1 << 2;
const VALID_HEADING: u32 = 1 << 3;
const VALID_SOC: u32 = 1 << 4;
const VALID_TEMP_MIN: u32 = 1 << 5;
const VALID_HV: u32 = 1 << 7;
const VALID_OUTSIDE: u32 = 1 << 8;
const VALID_GEAR: u32 = 1 << 10;
const VALID_CHARGING: u32 = 1 << 15;

#[repr(C)]
#[derive(Clone, Copy)]
struct FeedRecord {
    magic: u32,
    version: u16,
    size: u16,
    seq: u32,
    valid_mask: u32,
    utc_ms: i64,
    mono_ms: i64,
    speed_kmh: f64,
    lat: f64,
    lon: f64,
    elevation_m: f64,
    heading_deg: f64,
    soc_pct: f64,
    batt_min_c: f64,
    batt_max_c: f64,
    batt_temp_b2_c: f64,
    batt_temp_b4_c: f64,
    hv_voltage_v: f64,
    hv_current_a: f64,
    hv_power_kw: f64,
    outside_temp_c: f64,
    charge_kw: f64,
    gear: i32,
    precond_raw: i32,
    batt_cond: i32,
    door_state: i32,
    door_warn: i32,
    door_opt: i32,
    ready: i32,
    utility: i32,
    cable: i32,
    charging: i32,
    parked: i32,
    factory_nav: i32,
    raw_2fc: [u8; 8],
    raw_gear: [u8; 8],
    raw_cluster: [u8; 8],
    has_raw_2fc: u8,
    has_raw_gear: u8,
    has_raw_cluster: u8,
    reserved: [u8; 5],
    temp_source: [u8; 24],
    src_speed_ms: i64,
    src_gps_ms: i64,
    src_soc_ms: i64,
    src_temp_ms: i64,
    src_outside_ms: i64,
    src_charge_ms: i64,
    src_charge_kw_ms: i64,
    src_gear_ms: i64,
    src_precond_ms: i64,
    src_batt_cond_ms: i64,
    src_door_ms: i64,
    src_ready_ms: i64,
    src_utility_ms: i64,
    src_cluster_ms: i64,
}

const _: () = assert!(std::mem::size_of::<FeedRecord>() == 368);

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Point {
    utc_ms: i64,
    valid_mask: u32,
    seq: u32,
    speed_kmh: f64,
    lat: f64,
    lon: f64,
    elevation_m: f64,
    heading_deg: f64,
    soc_pct: f64,
    batt_min_c: f64,
    outside_temp_c: f64,
    charge_kw: f64,
    hv_voltage_v: f64,
    hv_current_a: f64,
    hv_power_kw: f64,
    gear: i32,
    ready: i32,
    charging: i32,
    parked: i32,
    driving_slot: u8,
    reserved: [u8; 3],
}

#[derive(Clone, Copy)]
#[repr(C)]
struct SpoolRecord {
    magic: u32,
    version: u16,
    size: u16,
    point: Point,
}

fn zeroed<T>() -> T {
    // Every aggregate stored in a file or sent over the feed is a repr(C)
    // byte record; zeroing it before assigning fields also initialises
    // padding so no uninitialised bytes reach the disk/socket.
    unsafe { std::mem::zeroed() }
}

#[derive(Clone)]
struct Config {
    api_key: String,
    user_token: String,
    car_model: String,
    api_url: String,
    spool_dir: PathBuf,
    metrics_path: PathBuf,
    feed_socket: PathBuf,
    scheme: String,
    host: String,
    path: String,
    port: u16,
    cadence_driving: Duration,
    cadence_charging: Duration,
    cadence_parked: Duration,
    memory_max_points: usize,
    spool_max_bytes: u64,
    segment_bytes: u64,
    status_port: u16,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            api_key: String::new(),
            user_token: String::new(),
            car_model: String::new(),
            api_url: DEFAULT_API_URL.into(),
            spool_dir: PathBuf::from(DEFAULT_SPOOL_DIR),
            metrics_path: PathBuf::from(DEFAULT_METRICS_PATH),
            feed_socket: PathBuf::from("/run/power-telemetry/feed.sock"),
            scheme: String::new(),
            host: String::new(),
            path: String::new(),
            port: 0,
            cadence_driving: Duration::from_millis(3000),
            cadence_charging: Duration::from_millis(60_000),
            cadence_parked: Duration::from_secs(86_400),
            memory_max_points: 600,
            spool_max_bytes: DEFAULT_SPOOL_MAX_BYTES,
            segment_bytes: 16 * 1024,
            status_port: 8099,
        }
    }
}


#[repr(C)]
struct SockaddrUn {
    sun_family: u16,
    sun_path: [u8; 108],
}

extern "C" {
    fn socket(domain: i32, ty: i32, protocol: i32) -> i32;
    fn connect(fd: i32, addr: *const SockaddrUn, len: u32) -> i32;
    fn close(fd: i32) -> i32;
}

fn seqpacket_connect(path: &str) -> io::Result<UnixStream> {
    let bytes = path.as_bytes();
    if bytes.len() >= 108 { return Err(io::Error::from(io::ErrorKind::InvalidInput)); }
    const AF_UNIX: i32 = 1;
    const SOCK_SEQPACKET: i32 = 5;
    const SOCK_CLOEXEC: i32 = 0x80000;
    let fd = unsafe { socket(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0) };
    if fd < 0 { return Err(io::Error::last_os_error()); }
    let mut sun: SockaddrUn = unsafe { std::mem::zeroed() };
    sun.sun_family = AF_UNIX as u16;
    sun.sun_path[..bytes.len()].copy_from_slice(bytes);
    let len = (2 + bytes.len() + 1) as u32;
    if unsafe { connect(fd, &sun, len) } < 0 {
        let err = io::Error::last_os_error();
        unsafe { close(fd); }
        return Err(err);
    }
    Ok(unsafe { UnixStream::from_raw_fd(fd) })
}

fn json_escape(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    for c in src.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn parse_json_string(s: &str, p: &mut usize) -> Option<String> {
    let b = s.as_bytes();
    while *p < b.len() && b[*p].is_ascii_whitespace() { *p += 1; }
    if *p >= b.len() || b[*p] != b'"' { return None; }
    *p += 1;
    let mut out = String::new();
    while *p < b.len() {
        let c = b[*p];
        *p += 1;
        if c == b'"' { return Some(out); }
        if c == b'\\' {
            if *p >= b.len() { return None; }
            let e = b[*p]; *p += 1;
            out.push(match e {
                b'n' => '\n', b'r' => '\r', b't' => '\t',
                b'"' => '"', b'\\' => '\\', b'/' => '/',
                _ => return None,
            });
        } else {
            // The config keys/values are UTF-8; reconstruct a char when
            // needed rather than treating a byte as Latin-1.
            let rest = &s[(*p - 1)..];
            let ch = rest.chars().next()?;
            out.push(ch);
            *p = *p - 1 + ch.len_utf8();
        }
    }
    None
}

fn parse_url(c: &mut Config) -> Result<(), String> {
    let sep = c.api_url.find("://").ok_or_else(|| "api_url invalid".to_string())?;
    let scheme = &c.api_url[..sep];
    if scheme != "http" && scheme != "https" {
        return Err("api_url invalid".into());
    }
    let rest = &c.api_url[sep + 3..];
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rfind(':') {
        Some(i) => {
            let p: u16 = authority[i + 1..].parse()
                .map_err(|_| "api_url invalid".to_string())?;
            (authority[..i].to_string(), p)
        }
        None => (authority.to_string(), if scheme == "https" { 443 } else { 80 }),
    };
    if host.is_empty() ||
       !host.chars().all(|ch| ch.is_ascii_alphanumeric() ||
                              matches!(ch, '.' | '-' | '_')) ||
       path.bytes().any(|b| b <= b' ' || b == 0x7f) {
        return Err("api_url invalid".into());
    }
    c.scheme = scheme.to_string();
    c.host = host;
    c.path = path.to_string();
    c.port = port;
    Ok(())
}

fn load_config(path: &Path) -> Result<Config, String> {
    let mut cfg = Config::default();
    let meta = fs::symlink_metadata(path).map_err(|_| "config open failed".to_string())?;
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Err("config not a regular file".into());
    }
    if (meta.mode() & 0o777) != 0o600 {
        return Err("config permissions must be 0600".into());
    }
    if meta.len() == 0 || meta.len() > 65536 {
        return Err("config size invalid".into());
    }
    let text = fs::read_to_string(path).map_err(|_| "config read failed".to_string())?;
    let mut p = 0usize;
    let b = text.as_bytes();
    while p < b.len() && b[p].is_ascii_whitespace() { p += 1; }
    if p >= b.len() || b[p] != b'{' { return Err("config is not a JSON object".into()); }
    p += 1;
    loop {
        while p < b.len() && b[p].is_ascii_whitespace() { p += 1; }
        if p < b.len() && b[p] == b'}' { break; }
        if p < b.len() && b[p] == b',' { p += 1; continue; }
        let key = parse_json_string(&text, &mut p)
            .ok_or_else(|| "config JSON invalid".to_string())?;
        while p < b.len() && b[p].is_ascii_whitespace() { p += 1; }
        if p >= b.len() || b[p] != b':' { return Err("config JSON invalid".into()); }
        p += 1;
        while p < b.len() && b[p].is_ascii_whitespace() { p += 1; }
        if p >= b.len() { return Err("config JSON invalid".into()); }
        if b[p] == b'"' {
            let val = parse_json_string(&text, &mut p)
                .ok_or_else(|| "config JSON invalid".to_string())?;
            match key.as_str() {
                "api_key" => cfg.api_key = val,
                "user_token" => cfg.user_token = val,
                "car_model" => cfg.car_model = val,
                "api_url" => cfg.api_url = val,
                "spool_dir" => cfg.spool_dir = PathBuf::from(val),
                "metrics_path" => cfg.metrics_path = PathBuf::from(val),
                "feed_socket" => cfg.feed_socket = PathBuf::from(val),
                _ => {}
            }
        } else {
            let start = p;
            while p < b.len() && !b[p].is_ascii_whitespace() &&
                  b[p] != b',' && b[p] != b'}' { p += 1; }
            if p == start { return Err("config JSON invalid".into()); }
            let num_text = &text[start..p];
            let n: i64 = num_text.parse().unwrap_or(-1);
            match key.as_str() {
                "cadence_driving_ms" if n >= 100 => cfg.cadence_driving = Duration::from_millis(n as u64),
                "cadence_charging_ms" if n >= 100 => cfg.cadence_charging = Duration::from_millis(n as u64),
                "cadence_parked_ms" if n >= 100 => cfg.cadence_parked = Duration::from_millis(n as u64),
                "memory_max_points" if n >= 1 => cfg.memory_max_points = (n as usize).min(MAX_MEM_POINTS),
                "spool_max_bytes" if n >= 1024 => cfg.spool_max_bytes = n as u64,
                "segment_bytes" if n >= 512 => cfg.segment_bytes = n as u64,
                "status_port" if n > 0 && n < 65536 => cfg.status_port = n as u16,
                _ => {}
            }
        }
        while p < b.len() && b[p].is_ascii_whitespace() { p += 1; }
        if p < b.len() && b[p] != b',' && b[p] != b'}' {
            return Err("config JSON invalid".into());
        }
    }
    while p < b.len() && b[p].is_ascii_whitespace() { p += 1; }
    if p >= b.len() || b[p] != b'}' {
        return Err("config JSON invalid".into());
    }
    p += 1;
    while p < b.len() && b[p].is_ascii_whitespace() { p += 1; }
    if p != b.len() {
        return Err("config JSON invalid".into());
    }
    if cfg.api_key.is_empty() || cfg.user_token.is_empty() {
        return Err("api_key and user_token are required".into());
    }
    parse_url(&mut cfg)?;
    Ok(cfg)
}

fn wall_seconds() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[derive(Default, Clone, Copy)]
struct Metrics {
    driving_slots: u64,
    collected_slots: u64,
    submitted_slots: u64,
    points_attempted: u64,
    points_sent: u64,
    points_failed: u64,
    points_dropped: u64,
    spooled_points: u64,
    bytes_sent: u64,
}

fn json_u64(text: &str, key: &str, default: u64) -> u64 {
    let needle = format!("\"{}\"", key);
    let Some(idx) = text.find(&needle) else { return default; };
    let rest = &text[idx + needle.len()..];
    let Some(colon) = rest.find(':') else { return default; };
    let after = rest[colon + 1..].trim_start();
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().unwrap_or(default)
}

fn load_metrics(path: &Path) -> Metrics {
    let Ok(text) = fs::read_to_string(path) else { return Metrics::default(); };
    Metrics {
        driving_slots: json_u64(&text, "driving_slots", 0),
        collected_slots: json_u64(&text, "collected_slots", 0),
        submitted_slots: json_u64(&text, "submitted_slots", 0),
        points_attempted: json_u64(&text, "points_attempted", 0),
        points_sent: json_u64(&text, "points_sent", 0),
        points_failed: json_u64(&text, "points_failed", 0),
        points_dropped: json_u64(&text, "points_dropped", 0),
        spooled_points: json_u64(&text, "spooled_points", 0),
        bytes_sent: json_u64(&text, "bytes_sent", 0),
    }
}

fn ensure_parent(path: &Path) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
}

fn write_metrics(path: &Path, m: &Metrics) {
    if path.as_os_str().is_empty() { return; }
    ensure_parent(path);
    let body = format!(
        "{{\"driving_slots\":{},\"collected_slots\":{},\"submitted_slots\":{},\
         \"points_attempted\":{},\"points_sent\":{},\"points_failed\":{},         \"points_dropped\":{},\"spooled_points\":{},\"bytes_sent\":{}}}\n",
        m.driving_slots, m.collected_slots, m.submitted_slots,
        m.points_attempted, m.points_sent, m.points_failed, m.points_dropped,
        m.spooled_points, m.bytes_sent
    );
    let tmp = path.with_extension("json.tmp");
    let Ok(mut f) = File::create(&tmp) else { return; };
    if f.write_all(body.as_bytes()).is_err() { let _ = fs::remove_file(&tmp); return; }
    let _ = f.sync_all();
    drop(f);
    let _ = fs::rename(&tmp, path);
}

struct Spool {
    dir: PathBuf,
    max_bytes: u64,
    segment_bytes: u64,
    min_seq: u64,
    max_seq: u64,
    active_seq: u64,
    active_file: Option<File>,
    active_size: u64,
    bytes: u64,
    read_offset: u64,
    spills: u64,
    spooled_points: u64,
    dropped_points: u64,
}

impl Spool {
    fn new(dir: &Path, max_bytes: u64, segment_bytes: u64) -> Self {
        let mut s = Self {
            dir: dir.to_path_buf(), max_bytes, segment_bytes,
            min_seq: 0, max_seq: 0, active_seq: 0, active_file: None,
            active_size: 0, bytes: 0, read_offset: 0, spills: 0,
            spooled_points: 0, dropped_points: 0,
        };
        s.scan();
        s
    }

    fn path_for(&self, seq: u64) -> PathBuf {
        self.dir.join(format!("seg-{:020}.bin", seq))
    }

    fn parse_name(name: &str) -> Option<u64> {
        let rest = name.strip_prefix("seg-")?.strip_suffix(".bin")?;
        rest.parse().ok()
    }

    fn scan(&mut self) {
        let Ok(rd) = fs::read_dir(&self.dir) else { return; };
        for entry in rd.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue; };
            let Some(seq) = Self::parse_name(name) else { continue; };
            let Ok(md) = entry.metadata() else { continue; };
            if !md.is_file() { continue; }
            if self.min_seq == 0 || seq < self.min_seq { self.min_seq = seq; }
            if seq > self.max_seq { self.max_seq = seq; }
            self.bytes += md.len();
        }
    }

    fn has_records(&self) -> bool {
        self.min_seq != 0 && self.min_seq <= self.max_seq
    }

    fn close_active(&mut self) {
        if let Some(f) = self.active_file.take() {
            let _ = f.sync_all();
        }
        self.active_seq = 0;
        self.active_size = 0;
    }

    fn take_dropped(&mut self) -> u64 {
        let n = self.dropped_points;
        self.dropped_points = 0;
        n
    }

    fn trim(&mut self) {
        let rec_size = std::mem::size_of::<SpoolRecord>() as u64;
        while self.bytes > self.max_bytes && self.min_seq != 0 && self.min_seq <= self.max_seq {
            let path = self.path_for(self.min_seq);
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            if self.min_seq == self.active_seq { self.close_active(); }
            if fs::remove_file(&path).is_ok() {
                self.bytes = self.bytes.saturating_sub(size);
                let valid_records = size / rec_size;
                let already_acked = (self.read_offset / rec_size).min(valid_records);
                self.dropped_points += valid_records.saturating_sub(already_acked);
                self.min_seq += 1;
                self.read_offset = 0;
            } else {
                break;
            }
        }
        if self.min_seq == 0 || self.min_seq > self.max_seq {
            self.min_seq = 0;
            self.max_seq = 0;
            self.read_offset = 0;
            self.bytes = 0;
        }
    }

    fn append(&mut self, point: &Point) -> bool {
        if self.dir.as_os_str().is_empty() { return false; }
        if fs::create_dir_all(&self.dir).is_err() { return false; }
        if self.active_file.is_none() || self.active_size >= self.segment_bytes {
            self.close_active();
            let seq = self.max_seq + 1;
            let path = self.path_for(seq);
            let Ok(file) = OpenOptions::new().create(true).append(true).mode(0o600).open(&path)
            else { return false; };
            self.active_file = Some(file);
            self.active_seq = seq;
            self.active_size = 0;
            self.max_seq = seq;
            if self.min_seq == 0 { self.min_seq = seq; }
        }
        let mut rec: SpoolRecord = zeroed();
        rec.magic = SPOOL_MAGIC;
        rec.version = SPOOL_VERSION;
        rec.size = std::mem::size_of::<SpoolRecord>() as u16;
        rec.point = *point;
        let bytes = unsafe {
            std::slice::from_raw_parts(&rec as *const SpoolRecord as *const u8,
                                       std::mem::size_of::<SpoolRecord>())
        };
        let Some(file) = self.active_file.as_mut() else { return false; };
        if file.write_all(bytes).is_err() { return false; }
        self.active_size += bytes.len() as u64;
        self.bytes += bytes.len() as u64;
        self.spills += 1;
        self.spooled_points += 1;
        if self.active_size >= self.segment_bytes { self.close_active(); }
        if self.bytes > self.max_bytes { self.trim(); }
        true
    }

    fn read_batch(&mut self) -> Vec<Point> {
        loop {
            if !self.has_records() { return Vec::new(); }
            let path = self.path_for(self.min_seq);
            let Ok(mut file) = File::open(&path) else {
                self.min_seq += 1;
                self.read_offset = 0;
                continue;
            };
            let size = file.metadata().map(|m| m.len()).unwrap_or(0);
            let rec_size = std::mem::size_of::<SpoolRecord>();
            let valid_len = size / rec_size as u64 * rec_size as u64;
            if self.read_offset >= valid_len {
                self.min_seq += 1;
                self.read_offset = 0;
                if self.min_seq > self.max_seq { self.min_seq = 0; self.max_seq = 0; }
                continue;
            }
            if file.seek(SeekFrom::Start(self.read_offset)).is_err() {
                return Vec::new();
            }
            let mut out = Vec::new();
            while out.len() < MAX_BATCH {
                let mut buf = vec![0u8; rec_size];
                if file.read_exact(&mut buf).is_err() { break; }
                let rec: SpoolRecord = unsafe {
                    std::ptr::read_unaligned(buf.as_ptr() as *const SpoolRecord)
                };
                if rec.magic != SPOOL_MAGIC || rec.version != SPOOL_VERSION as u16 ||
                   rec.size as usize != rec_size {
                    break;
                }
                out.push(rec.point);
            }
            if out.is_empty() {
                // A corrupt/partial segment must not wedge the queue forever.
                let path = self.path_for(self.min_seq);
                let _ = fs::remove_file(&path);
                self.bytes = self.bytes.saturating_sub(size);
                self.min_seq += 1;
                self.read_offset = 0;
                if self.min_seq > self.max_seq {
                    self.min_seq = 0;
                    self.max_seq = 0;
                    self.bytes = 0;
                }
                continue;
            }
            return out;
        }
    }

    fn ack(&mut self, n: usize) {
        if n == 0 || !self.has_records() { return; }
        let rec_size = std::mem::size_of::<SpoolRecord>() as u64;
        self.read_offset += n as u64 * rec_size;
        let path = self.path_for(self.min_seq);
        let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let valid_len = size / rec_size * rec_size;
        if self.read_offset >= valid_len {
            if self.min_seq == self.active_seq { self.close_active(); }
            if fs::remove_file(&path).is_ok() {
                self.bytes = self.bytes.saturating_sub(size);
            } else {
                self.bytes = self.bytes.saturating_sub(valid_len.saturating_sub(
                    self.read_offset.saturating_sub(n as u64 * rec_size)));
            }
            self.min_seq += 1;
            self.read_offset = 0;
        }
        if self.min_seq == 0 || self.min_seq > self.max_seq {
            self.min_seq = 0;
            self.max_seq = 0;
            self.read_offset = 0;
            self.bytes = 0;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Other, Driving, Charging, Parked }

struct App {
    cfg: Config,
    feed: Option<UnixStream>,
    feed_retry: Instant,
    have_latest: bool,
    have_last_point: bool,
    last_point_seq: u32,
    last_point_utc_ms: i64,
    latest: FeedRecord,
    latest_rx: Instant,
    mem: VecDeque<Point>,
    spool: Spool,
    metrics: Metrics,
    mode: Mode,
    next_drive_slot: Instant,
    next_mode_tick: Instant,
    next_try: Instant,
    backoff_s: u64,
    last_error: String,
    last_success_utc: i64,
    feed_records: u64,
    started: Instant,
    last_metrics_flush: Instant,
}

impl App {
    fn new(cfg: Config) -> Self {
        let spool = Spool::new(&cfg.spool_dir, cfg.spool_max_bytes, cfg.segment_bytes);
        let metrics = load_metrics(&cfg.metrics_path);
        let now = Instant::now();
        Self {
            cfg, feed: None, feed_retry: now, have_latest: false,
            have_last_point: false, last_point_seq: 0, last_point_utc_ms: 0,
            latest: zeroed(), latest_rx: now,
            mem: VecDeque::new(), spool, metrics,
            mode: Mode::Other, next_drive_slot: now, next_mode_tick: now,
            next_try: now, backoff_s: 1, last_error: String::new(),
            last_success_utc: 0, feed_records: 0, started: now,
            last_metrics_flush: now,
        }
    }

    fn feed_tick(&mut self, now: Instant) {
        if self.feed.is_some() { return; }
        if now < self.feed_retry { return; }
        self.feed_retry = now + Duration::from_secs(1);
        match self.cfg.feed_socket.to_str().map(seqpacket_connect) {
            Some(Ok(stream)) => {
                if stream.set_nonblocking(true).is_ok() {
                    self.feed = Some(stream);
                }
            }
            _ => {}
        }
    }

    fn feed_read(&mut self, now: Instant) {
        let Some(mut stream) = self.feed.take() else { return; };
        let rec_size = std::mem::size_of::<FeedRecord>();
        let mut buf = vec![0u8; rec_size.max(1)];
        let mut disconnect = false;
        loop {
            match stream.read(&mut buf) {
                Ok(0) => { disconnect = true; break; }
                Ok(n) => {
                    if n != rec_size { continue; }
                    let rec: FeedRecord = unsafe {
                        std::ptr::read_unaligned(buf.as_ptr() as *const FeedRecord)
                    };
                    if rec.magic == FEED_MAGIC && rec.version == FEED_VERSION &&
                       rec.size as usize == rec_size {
                        self.latest = rec;
                        self.latest_rx = now;
                        self.have_latest = true;
                        self.feed_records += 1;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => { disconnect = true; break; }
            }
        }
        if !disconnect { self.feed = Some(stream); }
    }

    /// Age of the latest sample per its own UTC timestamp, in milliseconds.
    /// Returns None when the record's timestamp is missing, in the future
    /// (beyond a small clock-skew tolerance), or absurdly old.
    fn sample_age_ms(&self) -> Option<i64> {
        if !self.have_latest { return None; }
        let utc_ms = self.latest.utc_ms;
        if utc_ms <= 0 { return None; }
        let now_utc_ms = SystemTime::now().duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64).unwrap_or(0);
        if now_utc_ms <= 0 { return None; }
        let age = now_utc_ms - utc_ms;
        if age < -5_000 || age > 86_400_000 { return None; }
        Some(age.max(0))
    }

    fn fresh(&self, now: Instant, max: Duration) -> bool {
        if !self.have_latest { return false; }
        // Liveness bound: a record must have arrived recently.
        if now.saturating_duration_since(self.latest_rx) > max { return false; }
        // Sample freshness: the record's own timestamp must be within max
        // age.  Receipt time alone is not enough — a recently-received but
        // stale sample (replayed spool, backed-up producer) is not fresh.
        match self.sample_age_ms() {
            Some(age) => age <= max.as_millis() as i64,
            None => false,
        }
    }

    fn make_point(&self, driving_slot: bool) -> Option<Point> {
        if !self.have_latest { return None; }
        let r = &self.latest;
        let mut p: Point = zeroed();
        p.utc_ms = r.utc_ms;
        p.valid_mask = r.valid_mask;
        p.seq = r.seq;
        p.speed_kmh = r.speed_kmh;
        p.lat = r.lat;
        p.lon = r.lon;
        p.elevation_m = r.elevation_m;
        p.heading_deg = r.heading_deg;
        p.soc_pct = r.soc_pct;
        p.batt_min_c = r.batt_min_c;
        p.outside_temp_c = r.outside_temp_c;
        p.charge_kw = r.charge_kw;
        p.hv_voltage_v = r.hv_voltage_v;
        p.hv_current_a = r.hv_current_a;
        p.hv_power_kw = r.hv_power_kw;
        p.gear = r.gear;
        p.ready = r.ready;
        p.charging = r.charging;
        p.parked = r.parked;
        p.driving_slot = u8::from(driving_slot);
        let useful = VALID_SPEED | VALID_GPS | VALID_SOC | VALID_TEMP_MIN |
                     VALID_OUTSIDE | VALID_CHARGING | VALID_GEAR;
        if (p.valid_mask & useful) == 0 { None } else { Some(p) }
    }

    fn enqueue_latest(&mut self, driving_slot: bool) -> bool {
        let Some(pt) = self.make_point(driving_slot) else { return false; };
        // Never fabricate a second point from the same feed sample (for
        // example after a slow POST or while the feed is between records).
        if self.have_last_point && pt.seq == self.last_point_seq
            && pt.utc_ms == self.last_point_utc_ms {
            return false;
        }
        self.have_last_point = true;
        self.last_point_seq = pt.seq;
        self.last_point_utc_ms = pt.utc_ms;
        if driving_slot { self.metrics.collected_slots += 1; }
        self.mem.push_back(pt);
        while self.mem.len() > self.cfg.memory_max_points {
            let Some(old) = self.mem.pop_front() else { break; };
            if !self.spool.append(&old) {
                self.metrics.points_dropped += 1;
            }
            self.metrics.points_dropped += self.spool.take_dropped();
        }
        true
    }

    fn sample_tick(&mut self, now: Instant) {
        if !self.have_latest { self.mode = Mode::Other; return; }
        let fresh = self.fresh(now, Duration::from_millis(4500));
        let r = &self.latest;
        let speed_ok = fresh && (r.valid_mask & VALID_SPEED) != 0 &&
            r.speed_kmh.is_finite() && r.speed_kmh >= 3.0;
        let charging = fresh && (r.valid_mask & VALID_CHARGING) != 0 &&
            r.charging != 0;
        let parked = fresh && (r.valid_mask & VALID_GEAR) != 0 && r.parked != 0;
        let mode = if speed_ok { Mode::Driving }
                   else if charging { Mode::Charging }
                   else if parked { Mode::Parked }
                   else { Mode::Other };
        if mode != self.mode {
            if self.mode == Mode::Driving && mode != Mode::Driving {
                write_metrics(&self.cfg.metrics_path, &self.metrics);
                self.last_metrics_flush = now;
            }
            self.mode = mode;
            match mode {
                Mode::Driving => {
                    self.metrics.driving_slots += 1;
                    self.enqueue_latest(true);
                    self.next_drive_slot = now + self.cfg.cadence_driving;
                }
                Mode::Charging => {
                    self.enqueue_latest(false);
                    self.next_mode_tick = now + self.cfg.cadence_charging;
                }
                Mode::Parked => {
                    self.enqueue_latest(false);
                    self.next_mode_tick = now + self.cfg.cadence_parked;
                }
                Mode::Other => {}
            }
            return;
        }
        match mode {
            Mode::Driving => {
                if now >= self.next_drive_slot {
                    let mut elapsed = 0u32;
                    while now >= self.next_drive_slot && elapsed < 1000 {
                        self.next_drive_slot += self.cfg.cadence_driving;
                        elapsed += 1;
                    }
                    if elapsed > 0 {
                        self.metrics.driving_slots += elapsed as u64;
                        // Only the current elapsed slot is collected. Earlier
                        // slots missed while a send was blocked stay as
                        // missed coverage instead of re-emitting the same
                        // latest feed sample for every slot.
                        if self.fresh(now, Duration::from_millis(4500)) {
                            self.enqueue_latest(true);
                        }
                    }
                }
            }
            Mode::Charging | Mode::Parked => {
                if now >= self.next_mode_tick {
                    if self.fresh(now, Duration::from_millis(4500)) {
                        self.enqueue_latest(false);
                    }
                    self.next_mode_tick = now + if mode == Mode::Charging {
                        self.cfg.cadence_charging
                    } else {
                        self.cfg.cadence_parked
                    };
                }
            }
            Mode::Other => {}
        }
    }

    fn maybe_send(&mut self, now: Instant) {
        if now < self.next_try { return; }
        if !self.spool.has_records() && self.mem.is_empty() { return; }
        let from_spool = self.spool.has_records();
        let batch: Vec<Point>;
        if from_spool {
            batch = self.spool.read_batch();
            if batch.is_empty() { return; }
        } else {
            batch = self.mem.iter().take(MAX_BATCH).copied().collect();
        }
        self.metrics.points_attempted += batch.len() as u64;
        match abrp_send_batch(&self.cfg, &batch) {
            Ok(bytes) => {
                for p in &batch {
                    if p.driving_slot != 0 { self.metrics.submitted_slots += 1; }
                }
                if from_spool {
                    self.spool.ack(batch.len());
                } else {
                    for _ in 0..batch.len() { self.mem.pop_front(); }
                }
                self.metrics.points_sent += batch.len() as u64;
                self.metrics.bytes_sent += bytes;
                self.last_success_utc = wall_seconds();
                self.last_error.clear();
                self.backoff_s = 1;
                if self.spool.has_records() || !self.mem.is_empty() {
                    self.next_try = now + Duration::from_millis(250);
                } else {
                    self.next_try = now;
                }
            }
            Err(e) => {
                self.metrics.points_failed += batch.len() as u64;
                self.last_error = e;
                self.next_try = now + Duration::from_secs(self.backoff_s);
                self.backoff_s = (self.backoff_s * 2).min(30);
            }
        }
    }

    fn status_json(&self, now: Instant) -> String {
        let collected_pct = if self.metrics.driving_slots > 0 {
            100.0 * self.metrics.collected_slots as f64 / self.metrics.driving_slots as f64
        } else { 0.0 };
        let submitted_pct = if self.metrics.driving_slots > 0 {
            100.0 * self.metrics.submitted_slots as f64 / self.metrics.driving_slots as f64
        } else { 0.0 };
        let feed_age = if self.have_latest {
            now.saturating_duration_since(self.latest_rx).as_millis() as i64
        } else { -1 };
        let mode = match self.mode {
            Mode::Driving => "driving", Mode::Charging => "charging",
            Mode::Parked => "parked", Mode::Other => "other",
        };
        let spool_dir = self.cfg.spool_dir.to_string_lossy();
        let metrics_path = self.cfg.metrics_path.to_string_lossy();
        format!(
            "{{\"ok\":true,\"version\":\"{}\",\"uptime_ms\":{},\
             \"feed_connected\":{},\"feed_age_ms\":{},\"feed_records\":{},\
             \"mode\":\"{}\",\"paths\":{{\"spool_dir\":\"{}\",\
             \"metrics_path\":\"{}\"}},\"queue\":{{\"memory\":{},\"memory_max\":{},\
             \"spool_records_bytes\":{},\"spool_max_bytes\":{},\
             \"spool_spills\":{}}},\"points\":{{\"attempted\":{},\"sent\":{},\
             \"failed\":{},\"dropped\":{},\"spooled\":{},\"bytes_sent\":{}}},\
             \"last_success_utc\":{},\"last_error\":\"{}\",\
             \"coverage\":{{\"driving_slots\":{},\"collected_slots\":{},\
             \"submitted_slots\":{},\"collected_pct\":{:.2},\
             \"submitted_pct\":{:.2}}},\"cadence_ms\":{{\"driving\":{},\
             \"charging\":{},\"parked\":{}}},\"retry_s\":{}}}\n",
            VERSION,
            now.saturating_duration_since(self.started).as_millis(),
            self.feed.is_some(), feed_age, self.feed_records, mode,
            json_escape(&spool_dir), json_escape(&metrics_path),
            self.mem.len(), self.cfg.memory_max_points,
            self.spool.bytes, self.cfg.spool_max_bytes, self.spool.spills,
            self.metrics.points_attempted, self.metrics.points_sent,
            self.metrics.points_failed, self.metrics.points_dropped,
            self.metrics.spooled_points, self.metrics.bytes_sent,
            self.last_success_utc, json_escape(&self.last_error),
            self.metrics.driving_slots, self.metrics.collected_slots,
            self.metrics.submitted_slots, collected_pct, submitted_pct,
            self.cfg.cadence_driving.as_millis(),
            self.cfg.cadence_charging.as_millis(),
            self.cfg.cadence_parked.as_millis(),
            self.backoff_s
        )
    }
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn build_point_json(cfg: &Config, p: &Point) -> Option<String> {
    if p.utc_ms <= 0 { return None; }
    let mut s = format!("{{\"utc\":{}", p.utc_ms / 1000);
    // Skip any non-finite numeric field: NaN/inf would emit invalid JSON
    // literals that ABRP rejects and that hide the remaining good fields.
    if p.valid_mask & VALID_GPS != 0 && p.lat.is_finite() && p.lon.is_finite() {
        s.push_str(&format!(",\"lat\":{:.6},\"lon\":{:.6}", p.lat, p.lon));
    }
    if p.valid_mask & VALID_ELEVATION != 0 && p.elevation_m.is_finite() {
        s.push_str(&format!(",\"elevation\":{:.2}", p.elevation_m));
    }
    if p.valid_mask & VALID_HEADING != 0 && p.heading_deg.is_finite() {
        s.push_str(&format!(",\"heading\":{:.2}", p.heading_deg));
    }
    if p.valid_mask & VALID_SPEED != 0 && p.speed_kmh.is_finite() {
        s.push_str(&format!(",\"speed\":{:.2}", p.speed_kmh));
    }
    if p.valid_mask & VALID_SOC != 0 && p.soc_pct.is_finite() {
        s.push_str(&format!(",\"soc\":{:.1}", p.soc_pct));
    }
    if p.valid_mask & VALID_TEMP_MIN != 0 && p.batt_min_c.is_finite() {
        s.push_str(&format!(",\"batt_temp\":{:.1}", p.batt_min_c));
    }
    if p.valid_mask & VALID_OUTSIDE != 0 && p.outside_temp_c.is_finite() {
        s.push_str(&format!(",\"ext_temp\":{:.1}", p.outside_temp_c));
    }
    if p.valid_mask & VALID_CHARGING != 0 {
        s.push_str(&format!(",\"is_charging\":{}", p.charging != 0));
    }
    if p.valid_mask & VALID_GEAR != 0 {
        s.push_str(&format!(",\"is_parked\":{}", p.parked != 0));
    }
    // Only a real HV source may populate ABRP's signed battery power; the
    // head-unit 0x30E DC charge-power value is not net pack power.
    if p.valid_mask & VALID_HV != 0 && p.hv_voltage_v.is_finite() &&
       p.hv_current_a.is_finite() && p.hv_power_kw.is_finite() {
        s.push_str(&format!(",\"voltage\":{:.1},\"current\":{:.2},\"power\":{:.2}",
                            p.hv_voltage_v, p.hv_current_a, p.hv_power_kw));
    }
    if !cfg.car_model.is_empty() {
        s.push_str(&format!(",\"car_model\":\"{}\"", json_escape(&cfg.car_model)));
    }
    s.push('}');
    Some(s)
}

fn build_bulk_body(cfg: &Config, batch: &[Point]) -> Option<String> {
    let mut body = format!("{{\"data\":[{{\"token\":\"{}\",\"tlm_list\":[",
                           json_escape(&cfg.user_token));
    for (i, p) in batch.iter().enumerate() {
        if i > 0 { body.push(','); }
        body.push_str(&build_point_json(cfg, p)?);
    }
    body.push_str("]}]}");
    Some(body)
}

fn response_ok(resp: &[u8]) -> bool {
    let text = String::from_utf8_lossy(resp);
    let Some(line_end) = text.find("\r\n") else { return false; };
    let first = &text[..line_end];
    if !first.starts_with("HTTP/1.") { return false; }
    let Some(sp) = first.find(' ') else { return false; };
    if first[sp + 1..].trim() != "200 OK" && !first[sp + 1..].starts_with("200") {
        return false;
    }
    let body = match text.find("\r\n\r\n") {
        Some(i) => &text[i + 4..], None => &text[..],
    };
    let Some(idx) = body.find("\"status\"") else { return false; };
    let rest = body[idx + 8..].trim_start();
    let Some(rest) = rest.strip_prefix(':') else { return false; };
    rest.trim_start().starts_with("\"ok\"")
}

fn plain_post(host: &str, port: u16, request: &str) -> Result<Vec<u8>, String> {
    let ip: Ipv4Addr = host.parse().map_err(|_| "http host must be IPv4".to_string())?;
    let addr = SocketAddrV4::new(ip, port);
    let mut stream = TcpStream::connect_timeout(&addr.into(), Duration::from_secs(4))
        .map_err(|_| "http connect failed".to_string())?;
    stream.set_read_timeout(Some(Duration::from_secs(6))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(4))).ok();
    stream.write_all(request.as_bytes()).map_err(|_| "http write failed".to_string())?;
    let mut resp = Vec::new();
    let mut take = stream.take(65535);
    take.read_to_end(&mut resp).map_err(|_| "http read failed".to_string())?;
    Ok(resp)
}

fn openssl_bin() -> String {
    // Env-overridable so host tests can substitute a stalling fake openssl.
    env::var("ABRP_OPENSSL").unwrap_or_else(|_| OPENSSL.to_string())
}

fn tls_post(host: &str, port: u16, request: &str) -> Result<Vec<u8>, String> {
    let connect = format!("{}:{}", host, port);
    let mut child = Command::new(openssl_bin())
        .args(["s_client", "-quiet", "-connect", &connect,
               "-servername", host, "-verify_hostname", host,
               "-verify_return_error", "-CAfile", CA_FILE])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|_| "tls helper unavailable".to_string())?;

    // One end-to-end deadline covers the stdin write, the stdout read and
    // the child wait.  The previous code bounded only the stdout read;
    // a child that never reads stdin or never exits could block forever.
    const TOTAL_TIMEOUT: Duration = Duration::from_secs(8);
    let deadline = Instant::now() + TOTAL_TIMEOUT;

    fn kill_child(child: &mut std::process::Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    // Write the request in a worker thread: a child stalled before reading
    // stdin (e.g. stuck TLS handshake) must not block past the deadline.
    let (write_tx, write_rx) = mpsc::channel();
    let has_stdin = child.stdin.is_some();
    if let Some(mut stdin) = child.stdin.take() {
        let body = request.as_bytes().to_vec();
        std::thread::spawn(move || {
            let res = stdin.write_all(&body).map_err(|_| "tls write failed".to_string());
            let _ = write_tx.send(res);
        });
    }

    // Read the response in a worker thread.
    let (read_tx, read_rx) = mpsc::channel();
    let mut stdout = child.stdout.take().ok_or_else(|| "tls read failed".to_string())?;
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut take = (&mut stdout).take(65535);
        let res = take.read_to_end(&mut buf)
            .map(|_| buf)
            .map_err(|_| "tls read failed".to_string());
        let _ = read_tx.send(res);
    });

    if has_stdin {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match write_rx.recv_timeout(remaining) {
            Ok(Ok(())) => {}
            Ok(Err(e)) => { kill_child(&mut child); return Err(e); }
            Err(_) => { kill_child(&mut child); return Err("tls timeout".into()); }
        }
    }

    let remaining = deadline.saturating_duration_since(Instant::now());
    let buf = match read_rx.recv_timeout(remaining) {
        Ok(Ok(buf)) => buf,
        Ok(Err(e)) => { kill_child(&mut child); return Err(e); }
        Err(_) => { kill_child(&mut child); return Err("tls timeout".into()); }
    };

    // Bound the final wait: poll try_wait until the child exits or the
    // deadline passes, then kill.  A child that inherited the stdout pipe
    // or ignores EOF must not hang the caller.
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return Ok(buf),
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill_child(&mut child);
                    return Err("tls timeout".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(_) => return Ok(buf),
        }
    }
}

fn abrp_send_batch(cfg: &Config, batch: &[Point]) -> Result<u64, String> {
    let body = build_bulk_body(cfg, batch).ok_or_else(|| "batch encode failed".to_string())?;
    let key = url_encode(&cfg.api_key);
    let sep = if cfg.path.contains('?') { '&' } else { '?' };
    let path = format!("{}{}api_key={}", cfg.path, sep, key);
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{}",
        path, cfg.host, body.len(), body
    );
    let resp = if cfg.scheme == "https" {
        tls_post(&cfg.host, cfg.port, &request)?
    } else {
        plain_post(&cfg.host, cfg.port, &request)?
    };
    if !response_ok(&resp) {
        return Err("ABRP rejected or non-ok response".into());
    }
    Ok(request.len() as u64)
}

fn http_reply(stream: &mut TcpStream, code: u16, body: &str) {
    let reason = match code { 200 => "OK", 404 => "Not Found", _ => "Bad Request" };
    let hdr = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        code, reason, body.len()
    );
    let _ = stream.write_all(hdr.as_bytes());
    let _ = stream.write_all(body.as_bytes());
}

fn handle_status_connection(stream: &mut TcpStream, app: &App, now: Instant) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let mut buf = [0u8; 2048];
    let Ok(n) = stream.read(&mut buf) else { return; };
    if n == 0 { return; }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut parts = req.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let path = target.split('?').next().unwrap_or("");
    if method == "GET" && path == "/health" {
        http_reply(stream, 200, "{\"ok\":true}\n");
    } else if method == "GET" && path == "/status" {
        http_reply(stream, 200, &app.status_json(now));
    } else {
        http_reply(stream, 404, "{\"ok\":false,\"error\":\"not found\"}\n");
    }
}

fn usage(argv0: &str) {
    println!("usage: {} --config PATH [--status-port PORT] [--check-config]\n       {} --version | --help", argv0, argv0);
}

fn main() {
    install_signals();
    let args: Vec<String> = env::args().collect();
    let mut config_path = PathBuf::from(DEFAULT_CONFIG_PATH);
    let mut port_override: Option<u16> = None;
    let mut check = false;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--config" if i + 1 < args.len() => { config_path = PathBuf::from(&args[i + 1]); i += 2; }
            "--status-port" if i + 1 < args.len() => {
                port_override = args[i + 1].parse().ok(); i += 2;
            }
            "--check-config" => { check = true; i += 1; }
            "--version" | "-v" => { println!("abrp-forwarder {}", VERSION); return; }
            "--help" | "-h" => { usage(&args[0]); return; }
            _ => { i += 1; }
        }
    }
    let mut cfg = match load_config(&config_path) {
        Ok(c) => c,
        Err(e) => {
            if check { println!("config=error reason={}", e); }
            std::process::exit(1);
        }
    };
    if let Some(p) = port_override { cfg.status_port = p; }
    if check {
        println!("config=ok api_key=present user_token=present car_model={}",
                 if cfg.car_model.is_empty() { "absent" } else { "present" });
        return;
    }
    let listener = match TcpListener::bind(("127.0.0.1", cfg.status_port)) {
        Ok(l) => l,
        Err(_) => std::process::exit(1),
    };
    let _ = listener.set_nonblocking(true);
    let mut app = App::new(cfg);
    let mut next_metrics_flush = Instant::now() + Duration::from_secs(300);
    while !SHOULD_STOP.load(std::sync::atomic::Ordering::Relaxed) {
        let now = Instant::now();
        loop {
            match listener.accept() {
                Ok((mut stream, _)) => handle_status_connection(&mut stream, &app, now),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        app.feed_tick(now);
        app.feed_read(now);
        app.sample_tick(now);
        app.maybe_send(now);
        if app.mode != Mode::Driving && now >= next_metrics_flush &&
           app.metrics.driving_slots > 0 {
            write_metrics(&app.cfg.metrics_path, &app.metrics);
            app.last_metrics_flush = now;
            next_metrics_flush = now + Duration::from_secs(300);
        }
        let _ = app.last_metrics_flush;
        std::thread::sleep(Duration::from_millis(50));
    }
    write_metrics(&app.cfg.metrics_path, &app.metrics);
    app.spool.close_active();
}

static SHOULD_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn handle_signal(_: i32) {
    SHOULD_STOP.store(true, std::sync::atomic::Ordering::Relaxed);
}

extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
}

fn install_signals() {
    unsafe {
        signal(2, handle_signal as *const () as usize); // SIGINT
        signal(15, handle_signal as *const () as usize); // SIGTERM
        signal(13, 1); // SIGPIPE: SIG_IGN is 1 on Linux
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Exercise both newly bounded phases through the real tls_post helper:
    /// a child that never reads a large stdin request (write bound), and a
    /// child that closes stdout after replying but never exits (wait bound).
    #[test]
    fn tls_post_bounds_write_and_child_wait() {
        let dir = std::env::temp_dir().join(format!(
            "abrp-tls-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let script = dir.join("fake-openssl.sh");
        fs::write(&script, "#!/bin/sh\n\
case \"$*\" in\n\
  *127.0.0.1:1*) exec sleep 999;;\n\
  *127.0.0.1:2*) printf 'HTTP/1.1 200 OK\\r\\nContent-Length: 0\\r\\n\\r\\n'; exec 1>&-; exec sleep 999;;\n\
  *) exit 1;;\n\
esac\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let old = env::var("ABRP_OPENSSL").ok();
        env::set_var("ABRP_OPENSSL", &script);

        let large = "x".repeat(1024 * 1024);
        let began = Instant::now();
        let write_err = tls_post("127.0.0.1", 1, &large).unwrap_err();
        let write_elapsed = began.elapsed();
        assert!(write_err.contains("timeout"), "{write_err}");
        assert!(write_elapsed >= Duration::from_secs(7), "{write_elapsed:?}");
        assert!(write_elapsed < Duration::from_secs(12), "{write_elapsed:?}");

        let began = Instant::now();
        let wait_err = tls_post("127.0.0.1", 2, "small request").unwrap_err();
        let wait_elapsed = began.elapsed();
        assert!(wait_err.contains("timeout"), "{wait_err}");
        assert!(wait_elapsed >= Duration::from_secs(7), "{wait_elapsed:?}");
        assert!(wait_elapsed < Duration::from_secs(12), "{wait_elapsed:?}");

        match old {
            Some(v) => env::set_var("ABRP_OPENSSL", v),
            None => env::remove_var("ABRP_OPENSSL"),
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
