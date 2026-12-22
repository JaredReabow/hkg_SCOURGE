// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Receiver configuration and the small amount of policy it owns.

use std::net::IpAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoPolicy {
    /// Video is only shown when the vehicle reports Park. Unknown blocks it.
    ParkOnly,
    /// Video is shown regardless of the vehicle state. This is an explicit
    /// owner override; the stock head unit would normally keep video off.
    Always,
}

impl Default for VideoPolicy {
    fn default() -> Self {
        Self::ParkOnly
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MdnsMode {
    /// Register with the vendor mDNSResponder through libdns_sd.
    Vendor,
    /// Let rust-airplay's in-process mdns-sd responder advertise.
    Builtin,
    /// Do not advertise. For bench tests only.
    Off,
}

impl Default for MdnsMode {
    fn default() -> Self {
        Self::Vendor
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Name shown in the iPhone's Screen Mirroring list.
    pub name: String,
    /// Control port. Keep clear of the OEM CarPlay AirPlay listener on 7000.
    pub port: u16,
    /// Wireless interface used for binding and advertisement.
    pub interface: String,
    /// Explicit bind address. Empty/None derives the first IPv4 from `interface`.
    pub bind: Option<String>,
    /// Free ivi surface id for mfxsink. AppProjection uses 4010.
    pub surface_id: i32,
    pub display_width: u32,
    pub display_height: u32,
    pub max_fps: u64,
    pub refresh_rate: f64,
    /// None disables PIN pairing, which is the supported default; the WPA2 AP
    /// is the gate. Some(n) sets a fixed four-digit PIN.
    pub pin: Option<u16>,
    pub video: bool,
    pub audio: bool,
    /// Non-DRM HLS video (AirPlay video). Off until the M3 test path exists.
    pub hls: bool,
    /// Advertise HEVC screen coding. The vendor mfxdecode accepts H.265.
    pub h265: bool,
    pub video_policy: VideoPolicy,
    /// The package variant may allow the owner to switch to `always` at
    /// runtime. The normal package ships `false`; the separate owner-override
    /// variant ships `true`. A config that says `always` while this is false is
    /// reported as `park_only` and the HTTP setter refuses the change.
    pub allow_policy_override: bool,
    /// How the receiver is announced.
    pub mdns: MdnsMode,
    /// If the libdns_sd helper cannot start, use rust-airplay's built-in
    /// responder. This can conflict with the vendor mdnsd; it is a fallback.
    pub mdns_fallback: bool,
    pub helper_path: String,
    pub gst_launch: String,
    /// Vendor library search path (media-libva, app libs, navi libs).
    pub lib_path: String,
    /// libva driver name, as the stock AppProjection sets it.
    pub libva_driver: String,
    /// libva driver search path.
    pub libva_path: String,
    /// EGL preload the stock media stack uses for mfxsink.
    pub ld_preload: String,
    /// Session runtime directory for the Wayland/ivi socket.
    pub runtime_dir: String,
    /// Wayland display name. Empty leaves the child's environment alone.
    pub wayland_display: String,
    pub video_sink: String,
    pub video_decoder: String,
    /// Letterbox a 16:9 mirror inside the 1920x720 panel instead of stretching it.
    pub force_aspect_ratio: bool,
    /// ALSA PCM for the vendor mixer. `media_mixer` is the media source path;
    /// `default` and `main_mixer` are diagnostic alternatives.
    pub audio_sink: String,
    /// Raw-AAC appsrc helper, used for AAC-ELD because the vendor
    /// `avdec_aac` rejects the LOAS caps its own `aacparse` produces.
    pub audio_helper_path: String,
    /// Optional length-prefixed dump of the frames sent to the audio helper.
    /// This is a diagnostic only; it contains coded audio, not keys.
    pub audio_helper_dump: Option<PathBuf>,
    pub audio_latency_ms: u64,
    pub initial_volume: f64,
    pub battery_status_file: PathBuf,
    pub policy_stale_ms: u64,
    pub http_bind: String,
    pub data_dir: PathBuf,
    pub trace_log: Option<PathBuf>,
    pub dump_video: Option<PathBuf>,
    pub dump_audio: Option<PathBuf>,
    /// Diagnostic host spike: accept every stream and write the dumps, without
    /// opening GStreamer or the ivi display. Never the default on the car.
    pub null_renderer: bool,
    pub feedback_timeout_secs: Option<u64>,
    pub nohold: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self::variant_defaults(false)
    }
}

impl Settings {
    /// Defaults for the installed variant. The owner override gets `always`,
    /// its own data tree and its own helper paths; everything else is shared.
    fn variant_defaults(owner_override: bool) -> Self {
        Self::variant_defaults_with_root(owner_override, &Self::owner_override_root())
    }

    fn variant_defaults_with_root(owner_override: bool, root: &Path) -> Self {
        let mut settings = Self {
            name: "IONIQ5 AirPlay".to_owned(),
            port: 7100,
            interface: "wlan0".to_owned(),
            bind: None,
            surface_id: 4020,
            display_width: 1920,
            display_height: 720,
            max_fps: 60,
            refresh_rate: 60.0,
            pin: None,
            video: true,
            audio: true,
            hls: false,
            h265: false,
            video_policy: VideoPolicy::ParkOnly,
            allow_policy_override: false,
            mdns: MdnsMode::Vendor,
            mdns_fallback: false,
            helper_path: "/app/share/scourge/packages/airplay/bin/airplay-helper".to_owned(),
            gst_launch: "/usr/bin/gst-launch-1.0".to_owned(),
            lib_path: "/usr/lib/media-libva/:/app/lib:/navi/navi/Lib".to_owned(),
            libva_driver: "iHD".to_owned(),
            libva_path: "/usr/lib".to_owned(),
            ld_preload: "/usr/lib/libEGL.so.1".to_owned(),
            runtime_dir: "/var/run/user/root".to_owned(),
            wayland_display: "wayland-0".to_owned(),
            video_sink: "mfxsink".to_owned(),
            video_decoder: "mfxdecode".to_owned(),
            force_aspect_ratio: true,
            audio_sink: "media_mixer".to_owned(),
            audio_helper_path: "/app/share/scourge/packages/airplay/bin/airplay-audio"
                .to_owned(),
            audio_helper_dump: None,
            audio_latency_ms: 250,
            initial_volume: 0.5,
            battery_status_file: PathBuf::from("/rw_data/battery/status.json"),
            policy_stale_ms: 5_000,
            http_bind: "127.0.0.1:8096".to_owned(),
            data_dir: PathBuf::from("/rw_data/airplay"),
            trace_log: None,
            dump_video: None,
            dump_audio: None,
            null_renderer: false,
            feedback_timeout_secs: Some(15),
            nohold: true,
        };
        if owner_override {
            settings.video_policy = VideoPolicy::Always;
            settings.allow_policy_override = true;
            settings.data_dir = PathBuf::from(Self::OWNER_OVERRIDE_DATA_DIR);
            settings.helper_path = root.join("bin/airplay-helper").display().to_string();
            settings.audio_helper_path =
                root.join("bin/airplay-audio").display().to_string();
        }
        settings
    }

    /// Marker installed only by the separate airplay-owner-override bundle.
    /// The normal package never contains it, so a normal config cannot select
    /// the owner override merely by editing JSON.
    pub const OWNER_OVERRIDE_MARKER: &'static str =
        "/app/share/scourge/packages/airplay-owner-override/UNSAFE-OWNER-OVERRIDE.txt";
    pub const OWNER_OVERRIDE_DATA_DIR: &'static str = "/rw_data/airplay-owner-override";

    fn owner_override_root() -> PathBuf {
        Path::new(Self::OWNER_OVERRIDE_MARKER)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| {
                PathBuf::from("/app/share/scourge/packages/airplay-owner-override")
            })
    }

    /// Loads a JSON config, creating a default file when none exists.
    pub fn load_or_create(path: &Path) -> Result<Self> {
        Self::load_or_create_with_marker(path, Path::new(Self::OWNER_OVERRIDE_MARKER))
    }

    fn load_or_create_with_marker(path: &Path, marker: &Path) -> Result<Self> {
        let owner_override = marker.exists();
        let existed = path.exists();
        let mut settings = if !existed {
            // First start must not inherit the other variant's data tree or
            // helper paths. The marker is the installed package, so it also
            // seeds the owner config as `always`.
            let root = marker
                .parent()
                .unwrap_or_else(|| Path::new(Self::OWNER_OVERRIDE_MARKER));
            Self::variant_defaults_with_root(owner_override, root)
        } else {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("cannot read {}", path.display()))?;
            serde_json::from_str(&text)
                .with_context(|| format!("cannot parse {}", path.display()))?
        };
        // The installed package variant owns this gate, not the editable
        // config: only the owner-override bundle carries the marker. This
        // also fails closed if an owner override was removed but its
        // /rw_data config selected `always`.
        settings.allow_policy_override = owner_override;
        if !existed {
            settings.save(path)?;
        }
        settings.validate()?;
        Ok(settings)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        let mut text = serde_json::to_string_pretty(self)?;
        text.push('\n');
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text.as_bytes())
            .with_context(|| format!("cannot write {}", temporary.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = std::fs::metadata(&temporary)?.permissions();
            permissions.set_mode(0o600);
            std::fs::set_permissions(&temporary, permissions)?;
        }
        std::fs::rename(&temporary, path)
            .with_context(|| format!("cannot replace {}", path.display()))?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        if self.port == 0 {
            bail!("port must not be zero");
        }
        if self.name.trim().is_empty() {
            bail!("name must not be empty");
        }
        if self.name.len() > 128 {
            bail!("name is too long");
        }
        if !(4000..=5999).contains(&self.surface_id) {
            bail!("surface_id must be in the vendor GStreamer id pool 4000..=5999");
        }
        if self.display_width < 320 || self.display_height < 240 {
            bail!("display dimensions are implausibly small");
        }
        if self.max_fps == 0 || self.max_fps > 120 {
            bail!("max_fps must be 1..=120");
        }
        if !(1.0..=240.0).contains(&self.refresh_rate) {
            bail!("refresh_rate must be 1..=240");
        }
        if !(0.0..=1.0).contains(&self.initial_volume) {
            bail!("initial_volume must be 0..=1");
        }
        if self.audio_latency_ms > 4_000 {
            bail!("audio_latency_ms must be <= 4000");
        }
        if self.policy_stale_ms < 500 || self.policy_stale_ms > 60_000 {
            bail!("policy_stale_ms must be 500..=60000");
        }
        let http: std::net::SocketAddr = self
            .http_bind
            .parse()
            .with_context(|| format!("http_bind is not a socket address: {}", self.http_bind))?;
        if !http.ip().is_loopback() {
            bail!("http_bind must be a loopback address (the policy endpoint has no remote auth)");
        }
        if !Path::new(&self.helper_path).is_absolute() {
            bail!("helper_path must be absolute");
        }
        if !Path::new(&self.gst_launch).is_absolute() {
            bail!("gst_launch must be absolute");
        }
        if !Path::new(&self.audio_helper_path).is_absolute() {
            bail!("audio_helper_path must be absolute");
        }
        if let Some(dump) = &self.audio_helper_dump {
            if !dump.is_absolute() {
                bail!("audio_helper_dump must be absolute");
            }
        }
        if !Path::new(&self.lib_path).is_absolute() {
            bail!("lib_path must be absolute");
        }
        if !Path::new(&self.libva_path).is_absolute() {
            bail!("libva_path must be absolute");
        }
        if !self.libva_driver.trim().is_empty() && !self.libva_driver.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("libva_driver must be a plain driver name");
        }
        if !self.ld_preload.is_empty() && !Path::new(&self.ld_preload).is_absolute() {
            bail!("ld_preload must be absolute or empty");
        }
        if !Path::new(&self.runtime_dir).is_absolute() {
            bail!("runtime_dir must be absolute");
        }
        if self.video_sink.trim().is_empty() || self.video_decoder.trim().is_empty() {
            bail!("video sink/decoder must not be empty");
        }
        if self.video_policy == VideoPolicy::Always && !self.allow_policy_override {
            log::warn!(
                "video_policy=always is present but allow_policy_override is false; \
                 the packaged receiver will remain park_only"
            );
        }
        if let Some(pin) = self.pin {
            // PinMode::Fixed uses the low four decimal digits.
            if pin > 9999 {
                bail!("pin must be a four-digit value");
            }
        }
        Ok(())
    }

    /// The IPv4 address this receiver should bind and advertise, if one exists.
    pub fn resolve_bind(&self) -> Option<IpAddr> {
        if let Some(bind) = self.bind.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            if let Ok(address) = bind.parse::<IpAddr>() {
                return Some(address);
            }
            log::warn!("config bind is not an IP address: {bind}");
        }
        let interfaces = if_addrs::get_if_addrs().ok()?;
        let mut fallback = None;
        for interface in interfaces {
            if interface.name != self.interface {
                continue;
            }
            let if_addrs::IfAddr::V4(v4) = interface.addr else {
                continue;
            };
            let address = IpAddr::V4(v4.ip);
            if !v4.ip.is_loopback() {
                if v4.ip.is_link_local() {
                    fallback.get_or_insert(address);
                    continue;
                }
                return Some(address);
            }
        }
        fallback
    }

    /// Feature bitmap, matching rust-airplay's Config::advertised_features().
    pub fn advertised_features(&self) -> u64 {
        let mut features = rust_airplay::server::DEFAULT_FEATURES;
        if self.h265 {
            features |= 1 << 42;
        }
        if self.hls {
            features |= (1 << 0) | (1 << 4);
        }
        features
    }

    pub fn display(&self) -> rust_airplay::server::Display {
        rust_airplay::server::Display {
            width: u64::from(self.display_width),
            height: u64::from(self.display_height),
            refresh_rate: self.refresh_rate,
            max_fps: self.max_fps,
            overscanned: false,
        }
    }

    /// The policy this package may actually enforce. The normal package has no
    /// owner override; the separate airplay-owner-override bundle sets
    /// `allow_policy_override` in its config.
    pub fn effective_video_policy(&self) -> VideoPolicy {
        if self.allow_policy_override {
            self.video_policy
        } else {
            VideoPolicy::ParkOnly
        }
    }

    pub fn pin_mode(&self) -> rust_airplay::server::PinMode {
        match self.pin {
            Some(pin) => rust_airplay::server::PinMode::Fixed(pin),
            None => rust_airplay::server::PinMode::Disabled,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_the_supported_policy() {
        let settings = Settings::default();
        assert_eq!(settings.video_policy, VideoPolicy::ParkOnly);
        assert_eq!(settings.mdns, MdnsMode::Vendor);
        assert_eq!(settings.port, 7100);
        assert_eq!(settings.surface_id, 4020);
        assert!(settings.pin.is_none());
        settings.validate().unwrap();
    }

    #[test]
    fn surface_id_must_stay_in_the_gstreamer_pool() {
        let mut settings = Settings::default();
        settings.surface_id = 4010;
        settings.validate().unwrap();
        settings.surface_id = 7000;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn an_explicit_bind_address_wins() {
        let mut settings = Settings::default();
        settings.bind = Some("10.42.0.1".to_owned());
        assert_eq!(settings.resolve_bind(), Some("10.42.0.1".parse().unwrap()));
    }

    #[test]
    fn pin_maps_to_a_fixed_four_digit_mode() {
        let mut settings = Settings::default();
        assert_eq!(settings.pin_mode(), rust_airplay::server::PinMode::Disabled);
        settings.pin = Some(3939);
        assert_eq!(
            settings.pin_mode(),
            rust_airplay::server::PinMode::Fixed(3939)
        );
    }

    #[test]
    fn the_policy_endpoint_must_bind_loopback() {
        let mut settings = Settings::default();
        settings.http_bind = "0.0.0.0:8096".to_owned();
        assert!(settings.validate().is_err());
        settings.http_bind = "127.0.0.1:8096".to_owned();
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn a_config_cannot_enable_the_owner_override_without_the_package_marker() {
        let dir = std::env::temp_dir().join(format!(
            "scourge-airplay-config-override-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let marker = dir.join("missing-owner-marker");
        let mut settings = Settings::default();
        settings.allow_policy_override = true;
        settings.video_policy = VideoPolicy::Always;
        settings.save(&path).unwrap();
        let loaded = Settings::load_or_create_with_marker(&path, &marker).unwrap();
        assert!(!loaded.allow_policy_override);
        assert_eq!(loaded.effective_video_policy(), VideoPolicy::ParkOnly);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_first_start_owner_package_uses_its_own_tree_and_always() {
        let dir = std::env::temp_dir().join(format!(
            "scourge-airplay-config-owner-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let package = dir.join("airplay-owner-override");
        std::fs::create_dir_all(&package).unwrap();
        let marker = package.join("UNSAFE-OWNER-OVERRIDE.txt");
        std::fs::write(&marker, "test marker\n").unwrap();
        let path = package.join("rw_data/config.json");

        let loaded = Settings::load_or_create_with_marker(&path, &marker).unwrap();
        assert_eq!(loaded.video_policy, VideoPolicy::Always);
        assert!(loaded.allow_policy_override);
        assert_eq!(loaded.effective_video_policy(), VideoPolicy::Always);
        assert_eq!(
            loaded.data_dir,
            PathBuf::from(Settings::OWNER_OVERRIDE_DATA_DIR)
        );
        assert_eq!(
            loaded.helper_path,
            package.join("bin/airplay-helper").display().to_string()
        );
        assert_eq!(
            loaded.audio_helper_path,
            package.join("bin/airplay-audio").display().to_string()
        );
        assert!(path.is_file(), "first start must seed the owner config");

        let reloaded = Settings::load_or_create_with_marker(&path, &marker).unwrap();
        assert_eq!(reloaded.data_dir, loaded.data_dir);
        assert_eq!(reloaded.video_policy, VideoPolicy::Always);

        let normal_path = dir.join("airplay/config.json");
        let normal_marker = dir.join("absent-owner-marker");
        let normal =
            Settings::load_or_create_with_marker(&normal_path, &normal_marker).unwrap();
        assert_eq!(normal.video_policy, VideoPolicy::ParkOnly);
        assert_eq!(normal.data_dir, PathBuf::from("/rw_data/airplay"));
        assert!(!normal.allow_policy_override);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_the_owner_override_package_can_select_always() {
        let mut settings = Settings::default();
        settings.video_policy = VideoPolicy::Always;
        settings.validate().unwrap();
        assert_eq!(settings.effective_video_policy(), VideoPolicy::ParkOnly);
        settings.allow_policy_override = true;
        assert_eq!(settings.effective_video_policy(), VideoPolicy::Always);
    }

    #[cfg(unix)]
    #[test]
    fn a_saved_config_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!(
            "scourge-airplay-config-mode-{}.json",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        Settings::default().save(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = std::fs::remove_file(path);
    }
}
