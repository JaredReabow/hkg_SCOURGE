// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! SCOURGE AirPlay receiver (experimental).
//!
//! The daemon owns the AirPlay protocol and the park policy. Playback is a pair
//! of vendor GStreamer child processes: mfxdecode/mfxsink for the mirror and
//! aacparse/avdec_aac/alsasink for the sound. Keeping GStreamer out of this
//! process means a decoder crash cannot take the receiver with it.

mod identity;
mod loas;
mod mdns;
mod render;

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rust_airplay::server::PinMode;
use rust_airplay::{AudioCodec, Config as AirplayConfig, Volume};
use tokio::sync::watch;

use scourge_airplay::config::{MdnsMode, Settings};
use scourge_airplay::policy::ParkGate;
use scourge_airplay::status::Status;
use scourge_airplay::{http, status};

use crate::identity::Identity;
use crate::render::MediaRenderer;

const DEFAULT_CONFIG: &str = "/rw_data/airplay/config.json";
const MAX_LOG_BYTES: u64 = 1024 * 1024;

fn main() -> Result<()> {
    let mut config_path = PathBuf::from(DEFAULT_CONFIG);
    let mut check = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                config_path = args
                    .next()
                    .map(PathBuf::from)
                    .context("--config needs a path")?;
            }
            "--check" => check = true,
            "--version" => {
                println!("scourge-airplay {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--help" | "-h" => {
                println!(
                    "usage: airplay-receiver [--config PATH] [--check]\n\
                     \n\
                     --check    validate the configuration and vendor paths, then exit"
                );
                return Ok(());
            }
            other => bail!("unknown argument: {other}"),
        }
    }

    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info"),
    )
    .format_timestamp_secs()
    .init();

    let settings = Settings::load_or_create(&config_path)?;
    if let Err(error) = settings.validate() {
        bail!("{}: {error}", config_path.display());
    }
    std::fs::create_dir_all(&settings.data_dir)
        .with_context(|| format!("cannot create {}", settings.data_dir.display()))?;
    std::fs::create_dir_all(settings.data_dir.join("logs"))?;
    cap_logs(&settings.data_dir);

    if check {
        return check_environment(&settings);
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the Tokio runtime")?;
    runtime.block_on(run(settings, config_path))
}

fn cap_logs(data_dir: &Path) {
    // The unit redirects the daemon's stderr into receiver.log; truncate it at
    // start rather than renaming a file the shell still holds open.
    let receiver_log = data_dir.join("receiver.log");
    if let Ok(metadata) = receiver_log.metadata() {
        if metadata.len() > MAX_LOG_BYTES {
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&receiver_log);
        }
    }
    let mut paths = Vec::new();
    if let Ok(entries) = std::fs::read_dir(data_dir.join("logs")) {
        paths.extend(entries.flatten().map(|entry| entry.path()));
    }
    for path in paths {
        if !path.is_file() {
            continue;
        }
        if let Ok(metadata) = path.metadata() {
            if metadata.len() > MAX_LOG_BYTES {
                let old = path.with_extension("log.1");
                let _ = std::fs::rename(&path, old);
            }
        }
    }
}

fn check_environment(settings: &Settings) -> Result<()> {
    println!("config:   ok");
    println!("data:     {}", settings.data_dir.display());
    println!("bind:     {:?}", settings.resolve_bind());
    println!("helper:   {} ({})", settings.helper_path, exists(&settings.helper_path));
    println!("gst:      {} ({})", settings.gst_launch, exists(&settings.gst_launch));
    println!("lib:      {} ({})", settings.lib_path, exists(&settings.lib_path));
    println!(
        "mdns:     {:?} (vendor mdnsd socket: {})",
        settings.mdns,
        exists("/var/run/mdnsd")
    );
    println!("policy:   {:?} (override {})", settings.effective_video_policy(),
             if settings.allow_policy_override { "enabled" } else { "disabled" });
    println!("surface:  {}", settings.surface_id);
    Ok(())
}

fn exists(path: &str) -> bool {
    Path::new(path).exists()
}

async fn run(mut settings: Settings, config_path: PathBuf) -> Result<()> {
    let identity = Arc::new(Identity::load_or_create(&settings.data_dir)?);
    let pin = settings.pin_mode();
    if pin != PinMode::Disabled {
        log::warn!("a fixed pairing PIN is configured; the default is no PIN");
    }
    let gate = ParkGate::new(
        settings.battery_status_file.clone(),
        Duration::from_millis(settings.policy_stale_ms),
        settings.effective_video_policy(),
    );
    gate.start();
    let status = Status::new(
        settings.port,
        settings.interface.clone(),
        settings.surface_id,
        mdns::mode_name(settings.mdns),
    );
    status.set_policy_override_allowed(settings.allow_policy_override);

    match http::start(
        &settings.http_bind,
        Arc::clone(&status),
        Arc::clone(&gate),
        config_path.clone(),
    )
    .await
    {
        Ok((address, _task)) => {
            log::info!("status endpoint http://{address}/status");
        }
        Err(error) => {
            log::warn!("status endpoint unavailable: {error:#}");
        }
    }
    let _mirror = status::start_mirror(
        Arc::clone(&status),
        Arc::clone(&gate),
        settings.data_dir.join("status.json"),
    );

    let renderer: Arc<dyn rust_airplay::Renderer> = if settings.null_renderer {
        log::warn!("null renderer enabled: this is a diagnostic host spike");
        Arc::new(rust_airplay::NullRenderer::new())
    } else {
        let media: Arc<dyn rust_airplay::Renderer> = MediaRenderer::new(
            Arc::new(settings.clone()),
            Arc::clone(&gate),
            Arc::clone(&status),
        );
        media
    };
    let (process_tx, process_rx) = watch::channel(false);
    spawn_signals(process_tx.clone());

    loop {
        if *process_rx.borrow() {
            break;
        }
        let Some(bind) = settings.resolve_bind() else {
            status.set_bind(None);
            status.set_mdns("waiting", Some("no IPv4 address on the configured interface".to_owned()));
            log::warn!(
                "no IPv4 address on {}; waiting for the interface",
                settings.interface
            );
            if wait_or_stop(&process_rx, Duration::from_secs(3)).await {
                break;
            }
            continue;
        };
        status.set_bind(Some(bind.to_string()));
        log::info!("using bind address {bind}");

        let (mdns_guard, advertise) = start_mdns(&settings, &identity, &status);
        let mut airplay = AirplayConfig::new(
            settings.name.clone(),
            identity.seed,
            renderer.clone(),
        );
        airplay.port = settings.port;
        airplay.bind = bind;
        airplay.advertise = advertise;
        airplay.device_id = Some(identity.device_id.clone());
        airplay.pin = settings.pin_mode();
        airplay.clients = Arc::clone(&identity.clients);
        let identity_for_client = Arc::clone(&identity);
        airplay.on_client = Some(Arc::new(move |key: &[u8; 32]| {
            identity_for_client.remember_client(*key);
        }));
        airplay.audio_codec = AudioCodec::AacEld;
        airplay.trace_log = settings.trace_log.clone();
        airplay.dump_video = settings.dump_video.clone();
        airplay.dump_audio = settings.dump_audio.clone();
        airplay.audio_latency = Duration::from_millis(settings.audio_latency_ms);
        airplay.nohold = settings.nohold;
        airplay.feedback_timeout = settings
            .feedback_timeout_secs
            .map(Duration::from_secs);
        airplay.hls = settings.hls;
        airplay.h265 = settings.h265;
        airplay.display = settings.display();
        airplay.av_sync = settings.audio;
        airplay.pace_video = !settings.audio;
        airplay.initial_volume = Volume::new(settings.initial_volume);
        airplay.debug_setup_body = false;

        let (network_tx, network_rx) = watch::channel(false);
        spawn_network_monitor(
            settings.clone(),
            bind,
            process_rx.clone(),
            network_tx,
        );
        let serve_stop = {
            let mut process = process_rx.clone();
            let mut network = network_rx.clone();
            async move {
                tokio::select! {
                    _ = process.changed() => {}
                    _ = network.changed() => {}
                }
            }
        };

        log::info!(
            "starting AirPlay receiver '{}' on {bind}:{} (advertise={advertise}, policy={:?})",
            settings.name,
            settings.port,
            gate.policy()
        );
        let result = rust_airplay::serve(airplay, serve_stop).await;
        status.video_closed();
        status.audio_closed();
        drop(mdns_guard);
        match result {
            Ok(()) => log::info!("AirPlay receiver stopped"),
            Err(error) => {
                status.error(format!("receiver stopped: {error}"));
                log::error!("AirPlay receiver stopped: {error}");
                if wait_or_stop(&process_rx, Duration::from_secs(3)).await {
                    break;
                }
            }
        }
        if *process_rx.borrow() {
            break;
        }
        log::info!("restarting the receiver");
        settings = Settings::load_or_create(&config_path).unwrap_or(settings);
    }
    log::info!("shutdown complete");
    Ok(())
}

fn start_mdns(
    settings: &Settings,
    identity: &Identity,
    status: &Arc<Status>,
) -> (Option<mdns::MdnsGuard>, bool) {
    match settings.mdns {
        MdnsMode::Off => {
            status.set_mdns("off", Some("advertisement disabled in config".to_owned()));
            (None, false)
        }
        MdnsMode::Builtin => {
            status.set_mdns("builtin", None);
            (None, true)
        }
        MdnsMode::Vendor => match mdns::MdnsGuard::start(settings, identity, status) {
            Ok(guard) => (Some(guard), false),
            Err(error) => {
                if settings.mdns_fallback {
                    status.set_mdns(
                        "fallback",
                        Some(format!("libdns_sd helper failed: {error:#}")),
                    );
                    log::warn!(
                        "vendor mDNS registration failed ({error:#}); using the built-in responder"
                    );
                    (None, true)
                } else {
                    status.set_mdns("failed", Some(format!("{error:#}")));
                    log::error!("vendor mDNS registration failed and fallback is disabled: {error:#}");
                    (None, false)
                }
            }
        },
    }
}

fn spawn_network_monitor(
    settings: Settings,
    current: IpAddr,
    process: watch::Receiver<bool>,
    changed: watch::Sender<bool>,
) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(3));
        loop {
            ticker.tick().await;
            if *process.borrow() {
                return;
            }
            if settings.resolve_bind() != Some(current) {
                log::info!("network address changed; restarting the receiver");
                let _ = changed.send(true);
                return;
            }
        }
    });
}

async fn wait_or_stop(process: &watch::Receiver<bool>, duration: Duration) -> bool {
    let mut process = process.clone();
    tokio::select! {
        _ = tokio::time::sleep(duration) => *process.borrow(),
        _ = process.changed() => true,
    }
}

fn spawn_signals(process: watch::Sender<bool>) {
    tokio::spawn(async move {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};
            let mut terminate = match signal(SignalKind::terminate()) {
                Ok(signal) => signal,
                Err(error) => {
                    log::error!("cannot listen for SIGTERM: {error}");
                    return;
                }
            };
            tokio::select! {
                _ = tokio::signal::ctrl_c() => log::info!("shutdown signal (interrupt)"),
                _ = terminate.recv() => log::info!("shutdown signal (terminate)"),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
        let _ = process.send(true);
    });
}
