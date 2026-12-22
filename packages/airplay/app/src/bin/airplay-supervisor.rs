// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Supervise the UxPlay AirPlay receiver and the vendor display pipeline.
//!
//! The supervisor is started only by the package unit (default disabled and
//! inactive). It owns the loopback status endpoint on the configured
//! `http_bind`, starts UxPlay, forwards the local RTP stream through a small
//! loopback proxy and launches a separate vendor `gst-launch` display child
//! only while a client is connected. Keeping the vendor `mfxsink` in its own
//! process prevents its startup preroll from blocking the RTSP server; keeping
//! everything behind an explicit unit start keeps the package non-interfering
//! at vehicle startup.
//!
//! Car observations from 2026-12-16 drive the lifecycle here:
//! - `mfxsink` creates surface 4020 in the gstreamer window pool; the helper
//!   raises it with display index -1, not 1.
//! - Destroying the foreground video surface does not make the vendor window
//!   manager restore Home; the supervisor explicitly requests
//!   `AppHomeScreen` after disconnect/stop.
//! - Rotating the sender changes the H264 SPS; the display child is restarted
//!   and the proxy replays the recent RTP packets from the latest SPS so the
//!   new decoder starts on a keyframe instead of holding a dead pipeline.
//! - UxPlay audio uses `-vsync no` so its `alsasink` runs `sync=false`; the
//!   timestamp-synchronised path was silent on the car.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use scourge_airplay::config::{Settings, VideoPolicy};
use scourge_airplay::policy::ParkGate;
use scourge_airplay::status::Status;

const DEFAULT_CONFIG: &str = "/rw_data/airplay/config.json";
const RTP_INGEST_PORT: u16 = 5000;
const RTP_DISPLAY_PORT: u16 = 5001;
const DISPLAY_RESTART_DELAY: Duration = Duration::from_millis(250);
const REPLAY_DELAY: Duration = Duration::from_millis(350);
const FOCUS_RETRY_DELAY: Duration = Duration::from_millis(400);
const FOCUS_ATTEMPTS: u8 = 5;
const STALL_TIMEOUT: Duration = Duration::from_millis(2500);
const REPLAY_MAX_PACKETS: usize = 2048;
const HOME_APP_ID: &str = "AppHomeScreen";

fn main() {
    if let Err(error) = run() {
        log::error!("airplay-supervisor: {error:#}");
        std::process::exit(1);
    }
}

#[derive(Default)]
struct ProxyState {
    last_packet: Option<Instant>,
    packets: u64,
    frames: u64,
    sps: Option<Vec<u8>>,
    sps_changes: u64,
    replay: Vec<Vec<u8>>,
}

impl ProxyState {
    fn reset_stream(&mut self) {
        self.last_packet = None;
        self.packets = 0;
        self.sps = None;
        self.sps_changes = 0;
        self.replay.clear();
    }
}

/// Media-session evidence for the status endpoint.
///
/// A bare established TCP connection on the RTSP ports is transport, not an
/// AirPlay session: probes, scanners and health checks must not mark the
/// receiver's audio or video open. Video is reported open only once RTP
/// media for the current connection has actually arrived through the
/// supervisor's loopback ingest, which only the receiver child sends to and
/// only during a live AirPlay session. Audio is never asserted here: the
/// receiver decodes audio inside its own process and the supervisor has no
/// audio tap, so reporting it open would be a guess.
#[derive(Default)]
struct MediaEvidence {
    reported_open: bool,
}

impl MediaEvidence {
    /// Returns Some(new state) when the reported video session state changes
    /// and None when it stays the same. `packets_since_connect` counts valid
    /// RTP packets for the current connection; `media_fresh` requires the
    /// latest RTP packet to be recent so a stalled stream closes the claim.
    fn update(&mut self, connected: bool, packets_since_connect: u64,
              media_fresh: bool) -> Option<bool> {
        let open = connected && packets_since_connect > 0 && media_fresh;
        if open == self.reported_open {
            return None;
        }
        self.reported_open = open;
        Some(open)
    }
}

enum ProxyCommand {
    Replay,
}

fn run() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let config_path = config_path()?;
    let settings = Settings::load_or_create(&config_path)?;
    let logs = settings.data_dir.join("logs");
    std::fs::create_dir_all(&logs)
        .with_context(|| format!("cannot create {}", logs.display()))?;

    let bin_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("/app/share/scourge/packages/airplay/bin"));
    let uxplay_bin = std::env::var_os("AIRPLAY_UXPLAY_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| bin_dir.join("airplay-receiver"));
    if !uxplay_bin.is_file() {
        bail!("UxPlay binary not found: {}", uxplay_bin.display());
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the async runtime")?;
    runtime.block_on(async move {
        let status_path = settings.data_dir.join("status.json");
        // Never inherit a previous session's cached mirror while starting.
        let _ = std::fs::remove_file(&status_path);
        let status = Status::new(
            settings.port,
            settings.interface.clone(),
            settings.surface_id,
            "vendor",
        );
        status.set_bind(settings.bind.clone());
        status.set_policy_override_allowed(settings.allow_policy_override);
        status.set_mdns("starting", Some("waiting for UxPlay RTSP".to_owned()));

        // Park gating is deliberately removed from AirPlay. Keep a
        // compatibility ParkInfo in the status schema, but it never blocks
        // the display or UxPlay and is never refreshed from Battery state.
        let gate = ParkGate::new(
            settings.battery_status_file.clone(),
            Duration::from_millis(settings.policy_stale_ms),
            VideoPolicy::Always,
        );

        if let Err(error) = scourge_airplay::http::start(
            &settings.http_bind,
            Arc::clone(&status),
            Arc::clone(&gate),
            config_path.clone(),
        )
        .await
        {
            log::warn!("status endpoint unavailable: {error:#}");
        }
        let mirror = scourge_airplay::status::start_mirror(
            Arc::clone(&status),
            Arc::clone(&gate),
            status_path.clone(),
        );

        let ingest = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, RTP_INGEST_PORT))
            .await
            .with_context(|| {
                format!("cannot bind loopback RTP ingest 127.0.0.1:{RTP_INGEST_PORT}")
            })?;
        let display_sink = tokio::net::UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .context("cannot bind loopback RTP forward socket")?;
        let proxy_state = Arc::new(Mutex::new(ProxyState::default()));
        let (proxy_tx, proxy_rx) = tokio::sync::mpsc::unbounded_channel();
        let proxy_task = tokio::spawn(forward_rtp(
            ingest,
            display_sink,
            Arc::clone(&proxy_state),
            proxy_rx,
        ));

        let env = child_environment(&settings);
        let mut uxplay = spawn_uxplay(&settings, &uxplay_bin, &logs, &env)
            .context("cannot start UxPlay")?;
        log::info!(
            "UxPlay started (pid {}), status http://{}/status",
            uxplay.id(),
            settings.http_bind
        );

        let rtsp_ports = [
            settings.port,
            settings.port.saturating_add(1),
            settings.port.saturating_add(2),
        ];
        let mut ready = false;
        let mut connected = false;
        let mut media_evidence = MediaEvidence::default();
        let mut display: Option<Child> = None;
        let mut display_error: Option<String> = None;
        let mut next_display_attempt = Instant::now();
        let mut replay_at: Option<Instant> = None;
        let mut focus_started = false;
        let mut frames_at_connect: u64 = 0;
        let mut packets_at_connect: u64 = 0;
        let mut frames_at_spawn: u64 = 0;
        let mut focus_after = Instant::now();
        let mut focus_attempts_remaining: u8 = 0;
        let mut next_focus_at = Instant::now();
        let mut seen_sps_changes: u64 = 0;
        let mut stall_restart_packets: u64 = 0;
        let mut video_frames_applied: u64 = 0;
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        let mut sigint = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
        let mut ticker = tokio::time::interval(Duration::from_millis(250));

        let result = loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if let Ok(Some(exit)) = uxplay.try_wait() {
                        status.error(format!("UxPlay exited ({exit})"));
                        break Err(anyhow::anyhow!("UxPlay exited ({exit})"));
                    }

                    let now = Instant::now();
                    let listening = rtsp_ports.iter().any(|port| listener_present(*port));
                    if listening && !ready {
                        ready = true;
                        status.set_mdns("vendor", Some("vendor mdnsd".to_owned()));
                        log::info!("UxPlay RTSP listener is up");
                    }
                    let now_connected = rtsp_ports.iter().any(|port| connection_present(*port));
                    if now_connected != connected {
                        connected = now_connected;
                        if connected {
                            // Transport only: a bare TCP connection is not
                            // status evidence (see MediaEvidence).
                            log::info!("AirPlay client connected");
                            let state = lock_proxy(&proxy_state);
                            frames_at_connect = state.frames;
                            packets_at_connect = state.packets;
                            seen_sps_changes = state.sps_changes;
                            stall_restart_packets = state.packets;
                            drop(state);
                            display_error = None;
                            next_display_attempt = Instant::now();
                        } else {
                            // The media-evidence check below closes the
                            // reported video session on this same tick.
                            log::info!("AirPlay client disconnected");
                            if let Some(mut child) = display.take() {
                                stop_child(&mut child);
                                restore_home(&settings, &env, 2);
                            }
                            {
                                let mut state = lock_proxy(&proxy_state);
                                state.reset_stream();
                            }
                            focus_started = false;
                            focus_attempts_remaining = 0;
                            replay_at = None;
                            seen_sps_changes = 0;
                            stall_restart_packets = 0;
                            next_display_attempt = Instant::now();
                        }
                    }

                    let (proxy_frames, proxy_packets, proxy_last_packet, proxy_sps_changes) = {
                        let state = lock_proxy(&proxy_state);
                        (
                            state.frames,
                            state.packets,
                            state.last_packet,
                            state.sps_changes,
                        )
                    };
                    while video_frames_applied < proxy_frames {
                        status.video_frame();
                        video_frames_applied = video_frames_applied.saturating_add(1);
                    }
                    // Status evidence is media-scoped, not transport-scoped:
                    // video opens only when fresh RTP media for this connection
                    // has arrived through the loopback ingest, and closes when
                    // the connection or the media is gone/stalled.
                    let media_fresh = proxy_last_packet
                        .map(|last| now.duration_since(last) < STALL_TIMEOUT)
                        .unwrap_or(false);
                    if let Some(open) = media_evidence.update(
                        connected,
                        proxy_packets.saturating_sub(packets_at_connect),
                        media_fresh,
                    ) {
                        if open {
                            status.video_opened();
                        } else {
                            status.video_closed();
                        }
                    }

                    let display_exit = match display.as_mut() {
                        Some(child) => match child.try_wait() {
                            Ok(Some(exit)) => Some(exit),
                            Ok(None) => None,
                            Err(error) => {
                                log::warn!("display pipeline wait failed: {error}");
                                None
                            }
                        },
                        None => None,
                    };
                    if let Some(exit) = display_exit {
                        display = None;
                        let message = format!("display pipeline exited ({exit})");
                        status.error(message.clone());
                        display_error = Some(message);
                        focus_started = false;
                        focus_attempts_remaining = 0;
                        replay_at = None;
                        restore_home(&settings, &env, 2);
                        next_display_attempt = Instant::now() + Duration::from_secs(3);
                    }

                    if connected && display.is_some() {
                        let mut restart_reason: Option<String> = None;
                        if proxy_sps_changes != seen_sps_changes {
                            seen_sps_changes = proxy_sps_changes;
                            restart_reason = Some(
                                "video SPS changed (rotation/resolution change)".to_owned(),
                            );
                        } else if let Some(last) = proxy_last_packet {
                            if proxy_packets > 0
                                && proxy_packets != stall_restart_packets
                                && now.duration_since(last) >= STALL_TIMEOUT
                            {
                                restart_reason = Some("video RTP stream stalled".to_owned());
                            }
                        }
                        if let Some(reason) = restart_reason {
                            log::info!("restarting display pipeline: {reason}");
                            if let Some(mut child) = display.take() {
                                stop_child(&mut child);
                                // The old surface was likely foreground; do not
                                // leave the head unit black if respawn is slow
                                // or fails.
                                restore_home(&settings, &env, 1);
                            }
                            focus_started = false;
                            focus_attempts_remaining = 0;
                            replay_at = None;
                            stall_restart_packets = proxy_packets;
                            next_display_attempt = now + DISPLAY_RESTART_DELAY;
                        }
                    }

                    if connected && display.is_none() && now >= next_display_attempt {
                        match spawn_display(&settings, &logs, &env) {
                            Ok(child) => {
                                log::info!("display pipeline started (pid {})", child.id());
                                display = Some(child);
                                display_error = None;
                                status.clear_error();
                                let spawned_at = Instant::now();
                                replay_at = Some(spawned_at + REPLAY_DELAY);
                                focus_after = spawned_at + Duration::from_millis(700);
                                focus_started = false;
                                focus_attempts_remaining = 0;
                                let state = lock_proxy(&proxy_state);
                                frames_at_spawn = state.frames;
                                seen_sps_changes = state.sps_changes;
                                stall_restart_packets = state.packets;
                            }
                            Err(error) => {
                                let message = format!(
                                    "display pipeline not started: {error:#}"
                                );
                                if display_error.as_deref() != Some(message.as_str()) {
                                    log::warn!("{message}");
                                    status.error(message.clone());
                                    display_error = Some(message);
                                }
                                next_display_attempt =
                                    Instant::now() + Duration::from_secs(3);
                            }
                        }
                    }

                    if let Some(at) = replay_at {
                        if display.is_some() && now >= at {
                            replay_at = None;
                            if proxy_tx.send(ProxyCommand::Replay).is_err() {
                                log::warn!("RTP proxy stopped before replay");
                            }
                        }
                    }

                    if connected
                        && display.is_some()
                        && !focus_started
                        && (proxy_frames > frames_at_spawn
                            || (proxy_frames > frames_at_connect && now >= focus_after))
                    {
                        // Do not foreground an empty mfxsink surface before
                        // media exists; a restart may receive buffered replay
                        // frames without a new live marker, so allow that
                        // fallback once this session has produced frames.
                        focus_started = true;
                        focus_attempts_remaining = FOCUS_ATTEMPTS;
                        next_focus_at = now + Duration::from_millis(250);
                    }

                    if connected
                        && display.is_some()
                        && focus_attempts_remaining > 0
                        && now >= next_focus_at
                    {
                        if let Err(error) = request_focus(&settings, &env) {
                            log::warn!("ivi foreground request failed: {error:#}");
                        }
                        focus_attempts_remaining =
                            focus_attempts_remaining.saturating_sub(1);
                        next_focus_at = now + FOCUS_RETRY_DELAY;
                    }
                }
                _ = sigterm.recv() => { break Ok(()); }
                _ = sigint.recv() => { break Ok(()); }
            }
        };

        if let Some(mut child) = display.take() {
            stop_child(&mut child);
            restore_home(&settings, &env, 3);
        }
        stop_child(&mut uxplay);
        proxy_task.abort();
        let _ = proxy_task.await;
        mirror.abort();
        let _ = mirror.await;
        // The process is gone now; leave no cached On/Streaming mirror behind.
        let _ = std::fs::remove_file(&status_path);
        result
    })
}

fn lock_proxy(state: &Arc<Mutex<ProxyState>>) -> std::sync::MutexGuard<'_, ProxyState> {
    state
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn config_path() -> Result<PathBuf> {
    let mut args = std::env::args().skip(1);
    let mut path = PathBuf::from(DEFAULT_CONFIG);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                let value = args.next().context("--config needs a path")?;
                path = PathBuf::from(value);
            }
            "-h" | "--help" => {
                println!("usage: airplay-supervisor [--config PATH]");
                std::process::exit(0);
            }
            other => bail!("unknown argument: {other}"),
        }
    }
    Ok(path)
}

fn child_environment(settings: &Settings) -> Vec<(String, String)> {
    let mut env = vec![
        (
            "PATH".to_owned(),
            "/app/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_owned(),
        ),
        ("LD_LIBRARY_PATH".to_owned(), settings.lib_path.clone()),
        (
            "LIBVA_DRIVER_NAME".to_owned(),
            settings.libva_driver.clone(),
        ),
        (
            "LIBVA_DRIVERS_PATH".to_owned(),
            settings.libva_path.clone(),
        ),
        ("XDG_RUNTIME_DIR".to_owned(), settings.runtime_dir.clone()),
        (
            "WAYLAND_DISPLAY".to_owned(),
            settings.wayland_display.clone(),
        ),
    ];
    if !settings.ld_preload.trim().is_empty() {
        env.push(("LD_PRELOAD".to_owned(), settings.ld_preload.clone()));
    }
    env
}

fn log_file(path: &Path) -> Result<Stdio> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    Ok(Stdio::from(file))
}

fn uxplay_args(settings: &Settings, pin: Option<String>) -> Vec<String> {
    let width = settings.display_width;
    let height = settings.display_height;
    let mut args = vec![
        "-n".to_owned(),
        settings.name.clone(),
        "-nh".to_owned(),
        "-p".to_owned(),
        settings.port.to_string(),
        "-s".to_owned(),
        format!("{width}x{height}@30"),
        "-fps".to_owned(),
        "30".to_owned(),
        "-vp".to_owned(),
        "h264parse config-interval=1".to_owned(),
        "-vrtp".to_owned(),
        format!("! udpsink host=127.0.0.1 port={RTP_INGEST_PORT}"),
        // Car observation: with the timestamp-synchronised alsasink path the
        // audio pipeline opened but produced no audible sound. Disable audio
        // sync for the local UDP/ALSA path; the vendor mixer still receives
        // 48 kHz S16LE from UxPlay's resampler.
        "-vsync".to_owned(),
        "no".to_owned(),
        "-al".to_owned(),
        "0.25".to_owned(),
        "-as".to_owned(),
        format!(
            "capsfilter caps=audio/x-raw,format=S16LE,rate=48000,channels=2 ! alsasink device={}",
            settings.audio_sink
        ),
        "-FPSdata".to_owned(),
    ];
    if let Some(pin) = pin {
        args.push("-pin".to_owned());
        args.push(pin);
    }
    args
}

fn spawn_uxplay(
    settings: &Settings,
    binary: &Path,
    logs: &Path,
    env: &[(String, String)],
) -> Result<Child> {
    let args = uxplay_args(settings, read_pin(settings));
    let mut command = Command::new(binary);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(log_file(&logs.join("receiver.log"))?)
        .stderr(log_file(&logs.join("receiver.log"))?)
        .envs(env.iter().map(|(key, value)| (key.as_str(), value.as_str())))
        .env(
            "GST_REGISTRY",
            settings.data_dir.join("gst-registry.bin").display().to_string(),
        );
    command.spawn().with_context(|| format!("cannot spawn {}", binary.display()))
}

fn read_pin(settings: &Settings) -> Option<String> {
    let path = settings.data_dir.join("pin");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return None;
    };
    let pin = text.trim();
    if pin.len() == 4 && pin.chars().all(|ch| ch.is_ascii_digit()) {
        Some(pin.to_owned())
    } else {
        log::warn!("ignoring invalid PIN file {}", path.display());
        None
    }
}

fn display_args(settings: &Settings) -> Vec<String> {
    let width = settings.display_width;
    let height = settings.display_height;
    vec![
        "-q".to_owned(),
        "udpsrc".to_owned(),
        "address=127.0.0.1".to_owned(),
        format!("port={RTP_DISPLAY_PORT}"),
        "buffer-size=1048576".to_owned(),
        "caps=application/x-rtp,media=video,clock-rate=90000,encoding-name=H264,payload=96"
            .to_owned(),
        "!".to_owned(),
        "rtph264depay".to_owned(),
        "!".to_owned(),
        "h264parse".to_owned(),
        "!".to_owned(),
        "video/x-h264,stream-format=byte-stream".to_owned(),
        "!".to_owned(),
        settings.video_decoder.clone(),
        "live-mode=true".to_owned(),
        "!".to_owned(),
        "videoconvert".to_owned(),
        "!".to_owned(),
        "videoscale".to_owned(),
        "add-borders=true".to_owned(),
        "!".to_owned(),
        format!("video/x-raw,width={width},height={height},pixel-aspect-ratio=1/1"),
        "!".to_owned(),
        settings.video_sink.clone(),
        "display=2".to_owned(),
        format!("ivi-surface-id={}", settings.surface_id),
        "window-x-coord=0".to_owned(),
        "window-y-coord=0".to_owned(),
        format!("window-width={width}"),
        format!("window-height={height}"),
        "force-aspect-ratio=false".to_owned(),
        "fullscreen=true".to_owned(),
        "full-color-range=true".to_owned(),
    ]
}

fn spawn_display(
    settings: &Settings,
    logs: &Path,
    env: &[(String, String)],
) -> Result<Child> {
    let args = display_args(settings);
    let mut command = Command::new(&settings.gst_launch);
    command
        .args(&args)
        .stdin(Stdio::null())
        .stdout(log_file(&logs.join("display.log"))?)
        .stderr(log_file(&logs.join("display.log"))?)
        .envs(env.iter().map(|(key, value)| (key.as_str(), value.as_str())))
        .env(
            "GST_REGISTRY",
            settings
                .data_dir
                .join("gst-registry-display.bin")
                .display()
                .to_string(),
        );
    command
        .spawn()
        .with_context(|| format!("cannot spawn {}", settings.gst_launch))
}

fn run_helper(
    settings: &Settings,
    env: &[(String, String)],
    args: &[String],
) -> Result<()> {
    let output = Command::new(&settings.helper_path)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .envs(env.iter().map(|(key, value)| (key.as_str(), value.as_str())))
        .output()
        .with_context(|| format!("cannot run {}", settings.helper_path))?;
    if !output.status.success() {
        bail!(
            "airplay-helper {} failed ({}): {}",
            args.join(" "),
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

fn request_focus(settings: &Settings, env: &[(String, String)]) -> Result<()> {
    run_helper(
        settings,
        env,
        &["fg".to_owned(), settings.surface_id.to_string()],
    )
}

fn request_home(settings: &Settings, env: &[(String, String)]) -> Result<()> {
    run_helper(
        settings,
        env,
        &["home".to_owned(), HOME_APP_ID.to_owned()],
    )
}

fn restore_home(settings: &Settings, env: &[(String, String)], attempts: u8) {
    for attempt in 0..attempts {
        if let Err(error) = request_home(settings, env) {
            log::warn!("ivi home request failed: {error:#}");
        }
        if attempt + 1 < attempts {
            std::thread::sleep(Duration::from_millis(120));
        }
    }
}

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn rtp_payload(packet: &[u8]) -> Option<(bool, &[u8])> {
    if packet.len() < 12 || packet[0] >> 6 != 2 {
        return None;
    }
    let marker = packet[1] & 0x80 != 0;
    let mut offset = 12usize + 4usize * (packet[0] & 0x0f) as usize;
    if packet[0] & 0x10 != 0 {
        if packet.len() < offset + 4 {
            return None;
        }
        let words = u16::from_be_bytes([packet[offset + 2], packet[offset + 3]]) as usize;
        offset = offset.checked_add(4)?.checked_add(words.checked_mul(4)?)?;
    }
    if packet.len() <= offset {
        return None;
    }
    Some((marker, &packet[offset..]))
}

fn sps_from_h264_payload(payload: &[u8]) -> Option<&[u8]> {
    let first = *payload.first()?;
    match first & 0x1f {
        7 => Some(payload),
        24 => {
            let mut cursor = 1usize;
            while cursor + 2 <= payload.len() {
                let size = u16::from_be_bytes([payload[cursor], payload[cursor + 1]]) as usize;
                cursor += 2;
                if size == 0 || cursor + size > payload.len() {
                    return None;
                }
                let nal = &payload[cursor..cursor + size];
                if !nal.is_empty() && (nal[0] & 0x1f) == 7 {
                    return Some(nal);
                }
                cursor += size;
            }
            None
        }
        _ => None,
    }
}

fn record_packet(state: &mut ProxyState, packet: &[u8]) -> bool {
    let Some((marker, payload)) = rtp_payload(packet) else {
        return false;
    };
    state.last_packet = Some(Instant::now());
    state.packets = state.packets.saturating_add(1);
    let mut starts_replay = false;
    if marker {
        state.frames = state.frames.saturating_add(1);
    }
    if let Some(sps) = sps_from_h264_payload(payload) {
        let signature = sps.to_vec();
        if let Some(previous) = state.sps.as_ref() {
            if previous != &signature {
                state.sps_changes = state.sps_changes.saturating_add(1);
            }
        }
        state.sps = Some(signature);
        starts_replay = true;
    }
    if starts_replay {
        state.replay.clear();
    }
    state.replay.push(packet.to_vec());
    if state.replay.len() > REPLAY_MAX_PACKETS {
        let excess = state.replay.len() - REPLAY_MAX_PACKETS;
        state.replay.drain(..excess);
    }
    true
}

async fn forward_rtp(
    ingest: tokio::net::UdpSocket,
    outbound: tokio::net::UdpSocket,
    state: Arc<Mutex<ProxyState>>,
    mut commands: tokio::sync::mpsc::UnboundedReceiver<ProxyCommand>,
) {
    let destination = SocketAddr::from((Ipv4Addr::LOCALHOST, RTP_DISPLAY_PORT));
    let mut buffer = vec![0u8; 65535];
    loop {
        tokio::select! {
            received = ingest.recv_from(&mut buffer) => {
                let Ok((length, _)) = received else {
                    continue;
                };
                if length == 0 {
                    continue;
                }
                let packet = &buffer[..length];
                {
                    let mut guard = state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if !record_packet(&mut guard, packet) {
                        continue;
                    }
                }
                let _ = outbound.send_to(packet, destination).await;
            }
            command = commands.recv() => {
                match command {
                    Some(ProxyCommand::Replay) => {
                        let packets = {
                            let guard = state
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            guard.replay.clone()
                        };
                        log::info!("replaying {} buffered RTP packet(s)", packets.len());
                        for packet in packets {
                            let _ = outbound.send_to(&packet, destination).await;
                        }
                    }
                    None => break,
                }
            }
        }
    }
}

/// True when a TCP socket is listening on `port` (IPv4 or IPv6) in this
/// network namespace. Used to confirm UxPlay's RTSP server is up without
/// opening a probe connection that the receiver would treat as a client.
fn listener_present(port: u16) -> bool {
    socket_present(port, "0A")
}

/// True when a client has an ESTABLISHED TCP connection to the receiver.
fn connection_present(port: u16) -> bool {
    socket_present(port, "01")
}

fn socket_present(port: u16, state: &str) -> bool {
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(table) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 4 {
                continue;
            }
            if fields[3] != state {
                continue;
            }
            let Some((_, port_hex)) = fields[1].rsplit_once(':') else {
                continue;
            };
            if u16::from_str_radix(port_hex, 16).ok() == Some(port) {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rtp_packet(payload: &[u8], marker: bool, csrc: u8, extension: bool) -> Vec<u8> {
        let mut packet = vec![0u8; 12];
        packet[0] = 0x80 | (csrc & 0x0f) | if extension { 0x10 } else { 0 };
        packet[1] = if marker { 0x80 } else { 0 } | 96;
        for _ in 0..csrc {
            packet.extend_from_slice(&[0u8; 4]);
        }
        if extension {
            packet.extend_from_slice(&[0x12, 0x34, 0x00, 0x01, 0xaa, 0xbb, 0xcc, 0xdd]);
        }
        packet.extend_from_slice(payload);
        packet
    }

    #[test]
    fn rtp_parser_reads_payload_and_marker_with_csrc_extension() {
        let payload = [0x67u8, 0x42, 0x00, 0x1e];
        let packet = rtp_packet(&payload, true, 2, true);
        let (marker, parsed) = rtp_payload(&packet).unwrap();
        assert!(marker);
        assert_eq!(parsed, payload);
        assert_eq!(sps_from_h264_payload(parsed), Some(&payload[..]));
    }

    #[test]
    fn rtp_parser_finds_sps_inside_stap_a() {
        let sps = [0x67u8, 0x64, 0x00, 0x28];
        let pps = [0x68u8, 0xee, 0x3c, 0x80];
        let mut payload = vec![24u8];
        payload.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        payload.extend_from_slice(&sps);
        payload.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        payload.extend_from_slice(&pps);
        let packet = rtp_packet(&payload, false, 0, false);
        let (_, parsed) = rtp_payload(&packet).unwrap();
        assert_eq!(sps_from_h264_payload(parsed), Some(&sps[..]));
    }

    #[test]
    fn proxy_tracks_frames_and_restarts_replay_on_sps_change() {
        let sps_a = [0x67u8, 0x42, 0x00, 0x1e];
        let sps_b = [0x67u8, 0x42, 0x00, 0x28];
        let mut state = ProxyState::default();
        record_packet(&mut state, &rtp_packet(&sps_a, false, 0, false));
        let idr_a = rtp_packet(&[0x65, 0x88, 0x11], true, 0, false);
        record_packet(&mut state, &idr_a);
        assert_eq!(state.frames, 1);
        assert_eq!(state.sps_changes, 0);
        assert_eq!(state.replay.len(), 2);

        // Repeating the same SPS refreshes replay but is not a rotation.
        record_packet(&mut state, &rtp_packet(&sps_a, false, 0, false));
        assert_eq!(state.sps_changes, 0);
        assert_eq!(state.replay.len(), 1);

        record_packet(&mut state, &rtp_packet(&sps_b, false, 0, false));
        let idr_b = rtp_packet(&[0x65, 0x99, 0x22], true, 0, false);
        record_packet(&mut state, &idr_b);
        assert_eq!(state.frames, 2);
        assert_eq!(state.sps_changes, 1);
        assert_eq!(state.replay.len(), 2);
        assert_eq!(state.replay[0], rtp_packet(&sps_b, false, 0, false));
        assert_eq!(state.replay[1], idr_b);
    }

    #[test]
    fn stream_reset_keeps_cumulative_frame_count() {
        let mut state = ProxyState::default();
        record_packet(&mut state, &rtp_packet(&[0x65, 0x01], true, 0, false));
        state.reset_stream();
        assert_eq!(state.frames, 1);
        assert!(state.replay.is_empty());
        assert_eq!(state.packets, 0);
        assert_eq!(state.sps_changes, 0);
    }

    #[test]
    fn uxplay_args_disable_audio_sync_and_use_loopback_ingest() {
        let settings = Settings::default();
        let args = uxplay_args(&settings, Some("1234".to_owned()));
        let vsync = args.iter().position(|a| a == "-vsync").unwrap();
        assert_eq!(args[vsync + 1], "no");
        let ingest = args
            .iter()
            .find(|a| a.contains("udpsink"))
            .expect("udpsink pipeline");
        assert!(ingest.contains("port=5000"), "{ingest}");
        let audio = args.iter().find(|a| a.contains("alsasink")).unwrap();
        assert!(audio.contains("device=media_mixer"), "{audio}");
        let pin = args.iter().position(|a| a == "-pin").unwrap();
        assert_eq!(args[pin + 1], "1234");
    }

    #[test]
    fn display_listens_on_proxy_output_port() {
        let settings = Settings::default();
        let args = display_args(&settings);
        assert!(args.iter().any(|a| a == "port=5001"), "{args:?}");
        assert!(args.iter().any(|a| a == "buffer-size=1048576"));
        assert!(args.iter().any(|a| a == "ivi-surface-id=4020"));
    }

    #[test]
    fn non_rtp_datagram_is_not_media_evidence() {
        let mut state = ProxyState::default();
        assert!(!record_packet(&mut state, b"not-rtp"));
        assert_eq!(state.packets, 0);
        assert_eq!(state.frames, 0);
        assert!(state.last_packet.is_none());
        assert!(state.replay.is_empty());
        assert!(record_packet(&mut state, &rtp_packet(&[0x65], true, 0, false)));
        assert_eq!(state.packets, 1);
        assert_eq!(state.frames, 1);
    }

    #[test]
    fn bare_tcp_connection_is_not_media_evidence() {
        let mut evidence = MediaEvidence::default();
        // Connected transport with no media packets never opens the session.
        assert_eq!(evidence.update(true, 0, false), None);
        assert_eq!(evidence.update(true, 0, false), None);
        // Disconnecting a session that never opened is silent too.
        assert_eq!(evidence.update(false, 0, false), None);
    }

    #[test]
    fn media_opens_and_disconnect_closes_the_reported_session() {
        let mut evidence = MediaEvidence::default();
        assert_eq!(evidence.update(true, 0, false), None);
        assert_eq!(evidence.update(true, 3, true), Some(true));
        // Steady media keeps the session open without repeated transitions.
        assert_eq!(evidence.update(true, 9, true), None);
        assert_eq!(evidence.update(false, 9, false), Some(false));
        assert_eq!(evidence.update(false, 0, false), None);
    }

    #[test]
    fn media_stall_closes_and_fresh_packet_reopens() {
        let mut evidence = MediaEvidence::default();
        assert_eq!(evidence.update(true, 3, true), Some(true));
        assert_eq!(evidence.update(true, 3, false), Some(false));
        assert_eq!(evidence.update(true, 3, false), None);
        assert_eq!(evidence.update(true, 4, true), Some(true));
    }

    #[test]
    fn reconnect_without_new_media_stays_closed() {
        // A previous session streamed; cumulative counters must not reopen
        // the reported session on a bare reconnect (probe/scanner false
        // positive). Only fresh media for the new connection reopens it.
        let mut evidence = MediaEvidence::default();
        assert_eq!(evidence.update(true, 5, true), Some(true));
        assert_eq!(evidence.update(false, 5, false), Some(false));
        assert_eq!(evidence.update(true, 0, false), None);
        assert_eq!(evidence.update(true, 0, false), None);
        assert_eq!(evidence.update(true, 2, true), Some(true));
    }
}
