// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Localhost-only status and policy endpoint for the QML overlay and diagnostics.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::config::{Settings, VideoPolicy};
use crate::policy::ParkGate;
use crate::status::Status;

const MAX_REQUEST: usize = 8 * 1024;

pub async fn start(
    bind: &str,
    status: Arc<Status>,
    gate: Arc<ParkGate>,
    config_path: PathBuf,
) -> Result<(SocketAddr, JoinHandle<()>)> {
    let listener = TcpListener::bind(bind)
        .await
        .with_context(|| format!("cannot bind the status endpoint at {bind}"))?;
    let address = listener.local_addr()?;
    let task = tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _peer)) => {
                    let status = Arc::clone(&status);
                    let gate = Arc::clone(&gate);
                    let path = config_path.clone();
                    tokio::spawn(async move {
                        if let Err(error) = handle(stream, status, gate, path).await {
                            log::debug!("status request failed: {error:#}");
                        }
                    });
                }
                Err(error) => {
                    log::warn!("status endpoint accept failed: {error}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    });
    Ok((address, task))
}

async fn handle(
    mut stream: TcpStream,
    status: Arc<Status>,
    gate: Arc<ParkGate>,
    config_path: PathBuf,
) -> Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut chunk))
            .await
            .context("status request timed out")??;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.len() > MAX_REQUEST {
            return respond(&mut stream, 413, "text/plain", "request too large\n").await;
        }
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    let request = String::from_utf8_lossy(&buffer);
    let Some(line) = request.lines().next() else {
        return respond(&mut stream, 400, "text/plain", "bad request\n").await;
    };
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    match (method, target) {
        ("GET", "/health") => {
            respond(&mut stream, 200, "application/json", "{\"ok\":true}\n").await
        }
        ("GET", "/status") => {
            let snapshot = status.snapshot(gate.info());
            let body = serde_json::to_string_pretty(&snapshot)?;
            respond(&mut stream, 200, "application/json", &format!("{body}\n")).await
        }
        ("POST", path) if path.starts_with("/set") => {
            if !host_is_loopback(&request) {
                return respond(
                    &mut stream,
                    403,
                    "application/json",
                    "{\"error\":\"loopback Host required\"}\n",
                )
                .await;
            }
            let policy = path
                .split_once("policy=")
                .and_then(|(_, value)| value.split('&').next())
                .map(|value| value.trim());
            let policy = match policy {
                Some("park_only") => VideoPolicy::ParkOnly,
                Some("always") => VideoPolicy::Always,
                _ => {
                    return respond(
                        &mut stream,
                        400,
                        "application/json",
                        "{\"error\":\"policy must be park_only or always\"}\n",
                    )
                    .await;
                }
            };
            let mut settings = Settings::load_or_create(&config_path)?;
            if policy == VideoPolicy::Always && !settings.allow_policy_override {
                return respond(
                    &mut stream,
                    403,
                    "application/json",
                    "{\"error\":\"this package does not allow the owner video override\"}\n",
                )
                .await;
            }
            settings.video_policy = policy;
            settings.save(&config_path)?;
            gate.set_policy(if settings.allow_policy_override {
                policy
            } else {
                VideoPolicy::ParkOnly
            });
            log::info!("video policy set to {policy:?} through the status endpoint");
            respond(
                &mut stream,
                200,
                "application/json",
                &format!("{{\"policy\":\"{}\"}}\n", policy_name(policy)),
            )
            .await
        }
        _ => respond(&mut stream, 404, "text/plain", "not found\n").await,
    }
}

fn policy_name(policy: VideoPolicy) -> &'static str {
    match policy {
        VideoPolicy::ParkOnly => "park_only",
        VideoPolicy::Always => "always",
    }
}

fn host_is_loopback(request: &str) -> bool {
    let host = request
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("host") {
                Some(value.trim())
            } else {
                None
            }
        })
        .unwrap_or("");
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next() == Some("::1");
    }
    let host = host.split(':').next().unwrap_or(host);
    matches!(host, "127.0.0.1" | "localhost")
}

async fn respond(
    stream: &mut TcpStream,
    code: u16,
    content_type: &str,
    body: &str,
) -> Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        413 => "Payload Too Large",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::Status;

    async fn get(address: SocketAddr, path: &str) -> String {
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream
            .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).await.unwrap();
        out
    }


    #[test]
    fn only_loopback_host_headers_are_accepted() {
        assert!(host_is_loopback("POST /set HTTP/1.1\r\nHost: 127.0.0.1:8096\r\n\r\n"));
        assert!(host_is_loopback("POST /set HTTP/1.1\r\nHost: localhost:8096\r\n\r\n"));
        assert!(host_is_loopback("POST /set HTTP/1.1\r\nHost: [::1]:8096\r\n\r\n"));
        assert!(!host_is_loopback("POST /set HTTP/1.1\r\nHost: 198.51.100.2:8096\r\n\r\n"));
        assert!(!host_is_loopback("POST /set HTTP/1.1\r\nHost: evil.example\r\n\r\n"));
    }

    #[tokio::test]
    async fn status_and_policy_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "scourge-airplay-http-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("config.json");
        let settings = Settings {
            data_dir: dir.clone(),
            ..Settings::default()
        };
        settings.save(&config_path).unwrap();
        let gate = ParkGate::new(
            dir.join("battery.json"),
            Duration::from_secs(5),
            VideoPolicy::ParkOnly,
        );
        let status = Status::new(7100, "wlan0".to_owned(), 4020, "vendor");
        status.set_mdns("vendor", None);
        let (address, task) = start("127.0.0.1:0", status, gate.clone(), config_path)
            .await
            .unwrap();
        let body = get(address, "/status").await;
        assert!(body.contains("\"state\": \"idle\""));
        assert!(body.contains("\"surface_id\": 4020"));
        let mut stream = TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"POST /set?policy=always HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.contains("403 Forbidden"));
        assert_eq!(gate.policy(), VideoPolicy::ParkOnly);

        let mut stream = TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"POST /set?policy=park_only HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.contains("\"policy\":\"park_only\""));
        assert_eq!(gate.policy(), VideoPolicy::ParkOnly);

        let mut stream = TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"POST /set?policy=park_only HTTP/1.1\r\nHost: evil.example\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.contains("403 Forbidden"));
        assert_eq!(gate.policy(), VideoPolicy::ParkOnly);
        task.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
