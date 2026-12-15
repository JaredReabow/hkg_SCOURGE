// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Supervise the UxPlay AirPlay receiver and the vendor display pipeline.
//!
//! The supervisor is started only by the package unit (default disabled and
//! inactive). It owns the loopback status/policy endpoint on the configured
//! `http_bind`, starts UxPlay and a separate `gst-launch` display pipeline,
//! and stops both when systemd stops the unit. Keeping the vendor `mfxsink`
//! in its own process prevents its startup preroll from blocking the RTSP
//! server; keeping everything behind an explicit unit start keeps the package
//! non-interfering at vehicle startup.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use scourge_airplay::config::Settings;
use scourge_airplay::policy::ParkGate;
use scourge_airplay::status::Status;

const DEFAULT_CONFIG: &str = "/rw_data/airplay/config.json";
const RTP_PORT: &str = "5000";

fn main() {
    if let Err(error) = run() {
        log::error!("airplay-supervisor: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let config_path = config_path()?;
    let settings = Settings::load_or_create(&config_path)?;
    let effective_policy = settings.effective_video_policy();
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

        let gate = ParkGate::new(
            settings.battery_status_file.clone(),
            Duration::from_millis(settings.policy_stale_ms),
            effective_policy,
        );
        gate.start();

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
        let mut display: Option<Child> = None;
        let mut display_error: Option<String> = None;
        let mut blocked_reason: Option<String> = None;
        let mut next_display_attempt = Instant::now();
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
                    // The display child is the only path that puts mirror
                    // video on the ivi surface. Keep it strictly behind the
                    // park gate: never start it while blocked, and tear it
                    // down as soon as a fresh park signal closes the gate.
                    match gate.video_allowed() {
                        Err(reason) => {
                            if let Some(mut child) = display.take() {
                                stop_child(&mut child);
                                status.video_closed();
                            }
                            if blocked_reason.as_deref() != Some(reason.as_str()) {
                                log::info!("park gate blocks video: {reason}");
                                status.error(format!("video blocked: {reason}"));
                                blocked_reason = Some(reason);
                                display_error = None;
                            }
                        }
                        Ok(()) => {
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
                                status.video_closed();
                                let message = format!("display pipeline exited ({exit})");
                                status.error(message.clone());
                                blocked_reason = None;
                                display_error = Some(message);
                                next_display_attempt =
                                    Instant::now() + Duration::from_secs(3);
                            }
                            if display.is_none() && Instant::now() >= next_display_attempt {
                                match spawn_display(&settings, &logs, &env) {
                                    Ok(child) => {
                                        log::info!("display pipeline started (pid {})", child.id());
                                        display = Some(child);
                                        blocked_reason = None;
                                        display_error = None;
                                        status.clear_error();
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
                        }
                    }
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
                            status.audio_opened();
                            if display.is_some() {
                                status.video_opened();
                            }
                            log::info!("AirPlay client connected");
                        } else {
                            status.video_closed();
                            status.audio_closed();
                            log::info!("AirPlay client disconnected");
                        }
                    }
                    if connected && display.is_some() {
                        status.video_opened();
                        status.video_frame();
                    } else if connected {
                        status.video_closed();
                    }
                }
                _ = sigterm.recv() => { break Ok(()); }
                _ = sigint.recv() => { break Ok(()); }
            }
        };

        stop_child(&mut uxplay);
        if let Some(mut child) = display.take() {
            stop_child(&mut child);
        }
        mirror.abort();
        let _ = mirror.await;
        // The process is gone now; leave no cached On/Streaming mirror behind.
        let _ = std::fs::remove_file(&status_path);
        result
    })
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

fn spawn_uxplay(
    settings: &Settings,
    binary: &Path,
    logs: &Path,
    env: &[(String, String)],
) -> Result<Child> {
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
        format!("! udpsink host=127.0.0.1 port={RTP_PORT}"),
        "-vsync".to_owned(),
        "-al".to_owned(),
        "0.25".to_owned(),
        "-as".to_owned(),
        format!(
            "capsfilter caps=audio/x-raw,format=S16LE,rate=48000,channels=2 ! alsasink device={}",
            settings.audio_sink
        ),
        "-FPSdata".to_owned(),
    ];
    if let Some(pin) = read_pin(settings) {
        args.push("-pin".to_owned());
        args.push(pin);
    }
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

fn spawn_display(
    settings: &Settings,
    logs: &Path,
    env: &[(String, String)],
) -> Result<Child> {
    let width = settings.display_width;
    let height = settings.display_height;
    let args = vec![
        "-q".to_owned(),
        "udpsrc".to_owned(),
        "address=127.0.0.1".to_owned(),
        format!("port={RTP_PORT}"),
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
    ];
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

fn stop_child(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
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
    use scourge_airplay::config::VideoPolicy;
    use std::io::Write;

    fn temp_path(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "scourge-airplay-supervisor-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    fn write_battery(path: &Path, park: bool, known: bool) {
        let mut file = std::fs::File::create(path).unwrap();
        writeln!(file, "{{\"park\":{park},\"park_known\":{known}}}").unwrap();
    }

    #[test]
    fn supervisor_gate_blocks_missing_stale_and_not_parked_status() {
        let missing = temp_path("missing");
        let gate = ParkGate::new(missing, Duration::from_secs(5), VideoPolicy::ParkOnly);
        gate.set_policy(VideoPolicy::ParkOnly);
        assert!(gate.video_allowed().unwrap_err().contains("missing or stale"));

        let stale = temp_path("stale");
        write_battery(&stale, true, true);
        let gate = ParkGate::new(stale.clone(), Duration::from_millis(1), VideoPolicy::ParkOnly);
        std::thread::sleep(Duration::from_millis(20));
        gate.set_policy(VideoPolicy::ParkOnly);
        assert!(gate.video_allowed().unwrap_err().contains("stale"));
        let _ = std::fs::remove_file(stale);

        let driving = temp_path("driving");
        write_battery(&driving, false, true);
        let gate = ParkGate::new(driving.clone(), Duration::from_secs(5), VideoPolicy::ParkOnly);
        gate.set_policy(VideoPolicy::ParkOnly);
        assert!(gate.video_allowed().unwrap_err().contains("not in Park"));
        let _ = std::fs::remove_file(driving);

        let parked = temp_path("parked");
        write_battery(&parked, true, true);
        let gate = ParkGate::new(parked.clone(), Duration::from_secs(5), VideoPolicy::ParkOnly);
        gate.set_policy(VideoPolicy::ParkOnly);
        assert!(gate.video_allowed().is_ok());
        let _ = std::fs::remove_file(parked);
    }

    #[test]
    fn normal_config_claiming_always_stays_park_only_in_supervisor_gate() {
        let mut settings = Settings::default();
        settings.video_policy = VideoPolicy::Always;
        settings.allow_policy_override = false;
        let battery = temp_path("normal-always");
        let gate = ParkGate::new(
            battery,
            Duration::from_secs(5),
            settings.effective_video_policy(),
        );
        gate.set_policy(settings.effective_video_policy());
        assert_eq!(gate.info().policy, VideoPolicy::ParkOnly);
        assert!(gate.video_allowed().is_err());
    }
}
