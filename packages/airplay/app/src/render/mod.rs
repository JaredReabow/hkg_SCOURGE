// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! The renderer boundary: vendor GStreamer subprocesses for video and audio,
//! plus the tiny helper that brings the ivi surface forward.

mod pipeline;

use std::fmt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use rust_airplay::{
    AudioCodec, AudioConfig, AudioFrame, AudioStream, RenderError, Renderer, VideoCodec,
    VideoConfig, VideoFrame, VideoStream, Volume,
};

use scourge_airplay::config::{Settings, VideoPolicy};
use scourge_airplay::policy::ParkGate;
use scourge_airplay::status::Status;

use crate::loas::AudioMuxer;

use pipeline::Pipeline;

const MAX_VIDEO_FRAME: usize = 8 * 1024 * 1024;
const FDSRC_BLOCKSIZE: usize = 256 * 1024;
const AUDIO_BLOCKSIZE: usize = 4096;

/// The video pipeline always renders into the panel-sized ivi surface. The
/// source may be portrait, landscape or a changing resolution; `videoscale`
/// preserves the display aspect and adds black borders so the result is always
/// 1920x720. There is deliberately no native/stretch mode.
fn video_args_for(settings: &Settings, codec: VideoCodec) -> Vec<String> {
    let parser = match codec {
        VideoCodec::H264 => "h264parse",
        VideoCodec::H265 => "h265parse",
        _ => {
            log::warn!("unknown video codec; asking h264parse");
            "h264parse"
        }
    };
    let mut args = vec![
        "-q".to_owned(),
        "-e".to_owned(),
        "fdsrc".to_owned(),
        format!("blocksize={FDSRC_BLOCKSIZE}"),
        "fd=0".to_owned(),
        "!".to_owned(),
        parser.to_owned(),
        "config-drain=1".to_owned(),
        "!".to_owned(),
        settings.video_decoder.clone(),
    ];
    if settings.video_decoder.starts_with("mfx") {
        args.push("live-mode=true".to_owned());
    }
    args.extend([
        "!".to_owned(),
        "videoconvert".to_owned(),
        "!".to_owned(),
        "videoscale".to_owned(),
        "add-borders=true".to_owned(),
        "!".to_owned(),
        format!(
            "video/x-raw,width={},height={},pixel-aspect-ratio=1/1",
            settings.display_width, settings.display_height
        ),
        "!".to_owned(),
        settings.video_sink.clone(),
    ]);
    if settings.video_sink.starts_with("mfx") {
        args.extend([
            "display=2".to_owned(),
            format!("ivi-surface-id={}", settings.surface_id),
            "window-x-coord=0".to_owned(),
            "window-y-coord=0".to_owned(),
            format!("window-width={}", settings.display_width),
            format!("window-height={}", settings.display_height),
            "force-aspect-ratio=false".to_owned(),
            "fullscreen=true".to_owned(),
            "full-color-range=true".to_owned(),
        ]);
    }
    args.push("sync=false".to_owned());
    args
}

pub struct MediaRenderer {
    settings: Arc<Settings>,
    park: Arc<ParkGate>,
    status: Arc<Status>,
    environment: Vec<(String, String)>,
    logs: PathBuf,
    volume: Mutex<f64>,
}

impl fmt::Debug for MediaRenderer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MediaRenderer")
            .field("surface_id", &self.settings.surface_id)
            .field("video_sink", &self.settings.video_sink)
            .field("audio_sink", &self.settings.audio_sink)
            .finish_non_exhaustive()
    }
}

impl MediaRenderer {
    pub fn new(settings: Arc<Settings>, park: Arc<ParkGate>, status: Arc<Status>) -> Arc<Self> {
        let logs = settings.data_dir.join("logs");
        let _ = std::fs::create_dir_all(&logs);
        let mut environment = vec![
            ("LD_LIBRARY_PATH".to_owned(), settings.lib_path.clone()),
            ("XDG_RUNTIME_DIR".to_owned(), settings.runtime_dir.clone()),
            (
                "PATH".to_owned(),
                "/app/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_owned(),
            ),
            (
                "GST_REGISTRY".to_owned(),
                settings
                    .data_dir
                    .join("gst-registry.bin")
                    .to_string_lossy()
                    .into_owned(),
            ),
            (
                "WAYLAND_DISPLAY".to_owned(),
                settings.wayland_display.clone(),
            ),
            ("LIBVA_DRIVER_NAME".to_owned(), settings.libva_driver.clone()),
            ("LIBVA_DRIVERS_PATH".to_owned(), settings.libva_path.clone()),
        ];
        if !settings.ld_preload.trim().is_empty() {
            environment.push(("LD_PRELOAD".to_owned(), settings.ld_preload.clone()));
        }
        Arc::new(Self {
            volume: Mutex::new(settings.initial_volume),
            settings,
            park,
            status,
            environment,
            logs,
        })
    }

    fn video_args(&self, codec: VideoCodec) -> Vec<String> {
        video_args_for(&self.settings, codec)
    }

    fn audio_args(&self, volume: f64) -> Vec<String> {
        let mut args = vec![
            "-q".to_owned(),
            "-e".to_owned(),
            "fdsrc".to_owned(),
            format!("blocksize={AUDIO_BLOCKSIZE}"),
            "fd=0".to_owned(),
            "!".to_owned(),
            "aacparse".to_owned(),
            "!".to_owned(),
            "avdec_aac".to_owned(),
            "!".to_owned(),
            "audioconvert".to_owned(),
            "!".to_owned(),
            "audioresample".to_owned(),
            "!".to_owned(),
            "audio/x-raw,format=S16LE,rate=48000,channels=2".to_owned(),
            "!".to_owned(),
            "volume".to_owned(),
            format!("volume={volume:.4}"),
            "!".to_owned(),
            "alsasink".to_owned(),
        ];
        if !self.settings.audio_sink.trim().is_empty() {
            args.push(format!("device={}", self.settings.audio_sink));
        }
        args.push("sync=true".to_owned());
        args
    }

    fn start_video(&self, codec: VideoCodec) -> Result<Pipeline, RenderError> {
        let args = self.video_args(codec);
        let path = self.logs.join("video-gst.log");
        Pipeline::start(
            &self.settings.gst_launch,
            &args,
            &self.environment,
            Some(&path),
        )
        .map_err(RenderError::Unavailable)
    }

    fn start_audio(&self) -> Result<Pipeline, RenderError> {
        let volume = *self
            .volume
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let args = self.audio_args(volume);
        let path = self.logs.join("audio-gst.log");
        Pipeline::start(
            &self.settings.gst_launch,
            &args,
            &self.environment,
            Some(&path),
        )
        .map_err(RenderError::Unavailable)
    }

    fn helper_args(
        &self,
        asc: &str,
        rate: u32,
        channels: u8,
        samples_per_frame: u16,
        volume: f64,
    ) -> Vec<String> {
        let mut args = vec![
            "--rate".to_owned(),
            rate.to_string(),
            "--channels".to_owned(),
            channels.to_string(),
            "--spf".to_owned(),
            samples_per_frame.to_string(),
            "--asc".to_owned(),
            asc.to_owned(),
            "--volume".to_owned(),
            format!("{volume:.3}"),
        ];
        if !self.settings.audio_sink.trim().is_empty() {
            args.push("--device".to_owned());
            args.push(self.settings.audio_sink.clone());
        }
        args.push("--sink".to_owned());
        args.push("alsa".to_owned());
        args
    }

    fn start_audio_helper(
        &self,
        asc: &str,
        rate: u32,
        channels: u8,
        samples_per_frame: u16,
        volume: f64,
    ) -> Result<Pipeline, RenderError> {
        let args = self.helper_args(asc, rate, channels, samples_per_frame, volume);
        let path = self.logs.join("audio-gst.log");
        Pipeline::start(
            &self.settings.audio_helper_path,
            &args,
            &self.environment,
            Some(&path),
        )
        .map_err(RenderError::Unavailable)
    }

    fn focus(&self) {
        focus_with_retry(
            self.settings.helper_path.clone(),
            self.settings.surface_id,
            self.environment.clone(),
            Arc::clone(&self.status),
        );
    }
}

/// `mfxsink` creates the ivi surface asynchronously after the pipeline starts,
/// so a single `fg` call can legitimately fail with "window not found". Retry
/// for a bounded period instead of leaving the picture behind Home.
fn focus_with_retry(
    helper: String,
    surface_id: i32,
    environment: Vec<(String, String)>,
    status: Arc<Status>,
) {
    std::thread::spawn(move || {
        let mut last = String::from("the helper produced no output");
        for attempt in 0..20 {
            let output = Command::new(&helper)
                .arg("fg")
                .arg(surface_id.to_string())
                .envs(environment.clone())
                .output();
            match output {
                Ok(output) if output.status.success() => return,
                Ok(output) => {
                    last = format!(
                        "{}: {}",
                        output.status,
                        String::from_utf8_lossy(&output.stderr).trim()
                    );
                }
                Err(error) => {
                    last = format!("cannot run {helper}: {error}");
                }
            }
            if attempt < 19 {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        status.error(format!("ivi foreground request failed ({last})"));
        log::warn!("ivi foreground request failed after retries: {last}");
    });
}

fn gate_error(park: &ParkGate) -> Option<String> {
    if park.policy() == VideoPolicy::Always {
        return None;
    }
    park.video_allowed().err()
}

impl Renderer for MediaRenderer {
    fn open_audio(&self, config: AudioConfig) -> Result<Box<dyn AudioStream>, RenderError> {
        if !self.settings.audio {
            return Err(RenderError::Unavailable(
                "audio is disabled in /rw_data/airplay/config.json".to_owned(),
            ));
        }
        if config.codec == AudioCodec::Alac {
            return Err(RenderError::Unavailable(
                "ALAC/audio-only AirPlay is not supported by this receiver; \
                 mirror audio is AAC-ELD"
                    .to_owned(),
            ));
        }
        log::info!(
            "audio: opening {} at {} Hz, {} channel(s), {} samples/frame",
            config.codec.name(),
            config.sample_rate,
            config.channels,
            config.samples_per_frame
        );
        let volume = *self
            .volume
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if config.codec == AudioCodec::AacEld {
            let asc = crate::loas::eld_asc(&config)
                .map_err(|error| RenderError::Unavailable(error.to_string()))?;
            let mut hex = String::with_capacity(8);
            {
                use std::fmt::Write as _;
                for byte in asc {
                    let _ = write!(hex, "{byte:02x}");
                }
            }
            let pipeline = self.start_audio_helper(
                &hex,
                config.sample_rate,
                config.channels,
                config.samples_per_frame,
                volume,
            )?;
            let dump = self.settings.audio_helper_dump.as_ref().and_then(|path| {
                match std::fs::File::create(path) {
                    Ok(file) => Some(Mutex::new(file)),
                    Err(error) => {
                        log::warn!(
                            "cannot create the audio helper dump {}: {error}",
                            path.display()
                        );
                        None
                    }
                }
            });
            self.status.audio_opened();
            return Ok(Box::new(HelperAudioStream {
                pipeline: Mutex::new(Some(pipeline)),
                helper_path: self.settings.audio_helper_path.clone(),
                args: self.helper_args(
                    &hex,
                    config.sample_rate,
                    config.channels,
                    config.samples_per_frame,
                    volume,
                ),
                environment: self.environment.clone(),
                log: self.logs.join("audio-gst.log"),
                status: Arc::clone(&self.status),
                asc,
                dump,
            }));
        }
        let muxer = AudioMuxer::new(&config).map_err(|error| RenderError::Unavailable(error.to_string()))?;
        let pipeline = self.start_audio()?;
        self.status.audio_opened();
        Ok(Box::new(AudioStreamImpl {
            pipeline: Mutex::new(Some(pipeline)),
            muxer,
            settings: Arc::clone(&self.settings),
            environment: self.environment.clone(),
            logs: self.logs.clone(),
            status: Arc::clone(&self.status),
            volume: *self
                .volume
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        }))
    }

    fn open_video(&self, config: VideoConfig) -> Result<Box<dyn VideoStream>, RenderError> {
        if !self.settings.video {
            return Err(RenderError::Unavailable(
                "video is disabled in /rw_data/airplay/config.json".to_owned(),
            ));
        }
        if let Some(reason) = gate_error(&self.park) {
            self.status.error(format!("video blocked: {reason}"));
            return Err(RenderError::Unavailable(reason));
        }
        log::info!(
            "video: opening {} at {}x{}; output is always {}x{} with letterboxing",
            config.codec.name(),
            config.width.unwrap_or(0),
            config.height.unwrap_or(0),
            self.settings.display_width,
            self.settings.display_height
        );
        let pipeline = self.start_video(config.codec)?;
        self.status.video_opened();
        self.focus();
        Ok(Box::new(VideoStreamImpl {
            pipeline: Mutex::new(Some(pipeline)),
            codec: config.codec,
            settings: Arc::clone(&self.settings),
            park: Arc::clone(&self.park),
            status: Arc::clone(&self.status),
            environment: self.environment.clone(),
            logs: self.logs.clone(),
        }))
    }

    fn set_volume(&self, volume: Volume) -> Result<(), RenderError> {
        let level = volume.fraction();
        let previous = {
            let mut current = self
                .volume
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let previous = *current;
            *current = level;
            previous
        };
        if (previous - level).abs() > 0.001 {
            // The vendored alsasink/volume element cannot be addressed from a
            // subprocess after it starts. The car's own volume path remains the
            // primary control; this value is used when the next stream opens.
            log::info!("AirPlay volume set to {level:.3}; it applies to the next audio stream");
        }
        Ok(())
    }
}

struct VideoStreamImpl {
    pipeline: Mutex<Option<Pipeline>>,
    codec: VideoCodec,
    settings: Arc<Settings>,
    park: Arc<ParkGate>,
    status: Arc<Status>,
    environment: Vec<(String, String)>,
    logs: PathBuf,
}

impl fmt::Debug for VideoStreamImpl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VideoStreamImpl")
            .field("surface_id", &self.settings.surface_id)
            .finish_non_exhaustive()
    }
}

impl VideoStreamImpl {
    fn start(&self) -> Result<Pipeline, RenderError> {
        let renderer = MediaRendererView {
            settings: Arc::clone(&self.settings),
        };
        let args = renderer.video_args(self.codec);
        Pipeline::start(
            &self.settings.gst_launch,
            &args,
            &self.environment,
            Some(&self.logs.join("video-gst.log")),
        )
        .map_err(RenderError::Unavailable)
    }

    fn focus(&self) {
        focus_with_retry(
            self.settings.helper_path.clone(),
            self.settings.surface_id,
            self.environment.clone(),
            Arc::clone(&self.status),
        );
    }

    fn home(&self) {
        let helper = self.settings.helper_path.clone();
        let environment = self.environment.clone();
        std::thread::spawn(move || {
            let _ = Command::new(helper)
                .arg("home")
                .envs(environment)
                .output();
        });
    }

    fn stop(&self, go_home: bool) {
        if let Ok(mut slot) = self.pipeline.lock() {
            if let Some(pipeline) = slot.take() {
                pipeline.close();
            }
        }
        self.status.video_closed();
        if go_home {
            self.home();
        }
    }
}

impl VideoStream for VideoStreamImpl {
    fn push(&self, frame: VideoFrame) -> Result<(), RenderError> {
        if frame.data.is_empty() {
            return Ok(());
        }
        if frame.data.len() > MAX_VIDEO_FRAME {
            return Err(RenderError::Failed(format!(
                "video frame is {} bytes, over the {} byte limit",
                frame.data.len(),
                MAX_VIDEO_FRAME
            )));
        }
        if let Some(reason) = gate_error(&self.park) {
            self.stop(true);
            self.status.video_dropped();
            self.status.error(format!("video stopped: {reason}"));
            return Err(RenderError::Failed(reason));
        }
        let guard = self
            .pipeline
            .lock()
            .map_err(|_| RenderError::Failed("video pipeline lock poisoned".to_owned()))?;
        let Some(pipeline) = guard.as_ref() else {
            return Err(RenderError::Failed("video pipeline is closed".to_owned()));
        };
        pipeline
            .push(frame.data)
            .map_err(RenderError::Failed)?;
        self.status.video_frame();
        Ok(())
    }

    fn flush(&self) -> Result<(), RenderError> {
        if let Some(reason) = gate_error(&self.park) {
            self.status.error(format!("video flush blocked: {reason}"));
            return Err(RenderError::Unavailable(reason));
        }
        self.stop(false);
        let pipeline = self.start()?;
        if let Ok(mut slot) = self.pipeline.lock() {
            *slot = Some(pipeline);
        }
        self.status.video_opened();
        self.focus();
        Ok(())
    }

    fn pause(&self) -> Result<(), RenderError> {
        Ok(())
    }

    fn resume(&self) -> Result<(), RenderError> {
        if let Some(reason) = gate_error(&self.park) {
            self.status.error(format!("video resume blocked: {reason}"));
            return Err(RenderError::Unavailable(reason));
        }
        Ok(())
    }

    fn close(&self) -> Result<(), RenderError> {
        self.stop(true);
        Ok(())
    }
}

impl Drop for VideoStreamImpl {
    fn drop(&mut self) {
        self.stop(false);
    }
}

struct AudioStreamImpl {
    pipeline: Mutex<Option<Pipeline>>,
    muxer: AudioMuxer,
    settings: Arc<Settings>,
    environment: Vec<(String, String)>,
    logs: PathBuf,
    status: Arc<Status>,
    volume: f64,
}

impl fmt::Debug for AudioStreamImpl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AudioStreamImpl")
            .field("codec", &self.muxer)
            .finish_non_exhaustive()
    }
}

impl AudioStreamImpl {
    fn start(&self) -> Result<Pipeline, RenderError> {
        let renderer = MediaRendererView {
            settings: Arc::clone(&self.settings),
        };
        let args = renderer.audio_args(self.volume);
        Pipeline::start(
            &self.settings.gst_launch,
            &args,
            &self.environment,
            Some(&self.logs.join("audio-gst.log")),
        )
        .map_err(RenderError::Unavailable)
    }

    fn stop(&self) {
        if let Ok(mut slot) = self.pipeline.lock() {
            if let Some(pipeline) = slot.take() {
                pipeline.close();
            }
        }
        self.status.audio_closed();
    }
}

impl AudioStream for AudioStreamImpl {
    fn push(&self, frame: AudioFrame) -> Result<(), RenderError> {
        if frame.data.is_empty() {
            return Ok(());
        }
        let bytes = self
            .muxer
            .frame(&frame.data)
            .map_err(|error| RenderError::Failed(error.to_string()))?;
        let guard = self
            .pipeline
            .lock()
            .map_err(|_| RenderError::Failed("audio pipeline lock poisoned".to_owned()))?;
        let Some(pipeline) = guard.as_ref() else {
            return Err(RenderError::Failed("audio pipeline is closed".to_owned()));
        };
        pipeline.push(bytes).map_err(RenderError::Failed)?;
        self.status.audio_frame();
        Ok(())
    }

    fn flush(&self) -> Result<(), RenderError> {
        self.stop();
        let pipeline = self.start()?;
        if let Ok(mut slot) = self.pipeline.lock() {
            *slot = Some(pipeline);
        }
        self.status.audio_opened();
        Ok(())
    }

    fn close(&self) -> Result<(), RenderError> {
        self.stop();
        Ok(())
    }
}

impl Drop for AudioStreamImpl {
    fn drop(&mut self) {
        self.stop();
    }
}

fn is_eld_no_data_marker(data: &[u8]) -> bool {
    data == [0x00, 0x68, 0x34, 0x00]
}

/// AAC-ELD through the vendor appsrc helper. The vendor `avdec_aac` rejects the
/// LOAS caps its own `aacparse` produces, so the helper is fed raw access units
/// with an explicit `codec_data` and length-prefixed framing.
struct HelperAudioStream {
    pipeline: Mutex<Option<Pipeline>>,
    helper_path: String,
    args: Vec<String>,
    environment: Vec<(String, String)>,
    log: PathBuf,
    status: Arc<Status>,
    asc: [u8; 4],
    dump: Option<Mutex<std::fs::File>>,
}

impl fmt::Debug for HelperAudioStream {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HelperAudioStream")
            .field("helper", &self.helper_path)
            .field("asc", &self.asc)
            .finish_non_exhaustive()
    }
}

impl HelperAudioStream {
    fn start(&self) -> Result<Pipeline, RenderError> {
        Pipeline::start(
            &self.helper_path,
            &self.args,
            &self.environment,
            Some(&self.log),
        )
        .map_err(RenderError::Unavailable)
    }

    fn stop(&self) {
        if let Ok(mut slot) = self.pipeline.lock() {
            if let Some(pipeline) = slot.take() {
                pipeline.close();
            }
        }
        self.status.audio_closed();
    }
}

impl AudioStream for HelperAudioStream {
    fn push(&self, frame: AudioFrame) -> Result<(), RenderError> {
        if frame.data.is_empty() {
            return Ok(());
        }
        if let Some(dump) = &self.dump {
            if let Ok(mut file) = dump.lock() {
                use std::io::Write;
                let length = (frame.data.len() as u32).to_le_bytes();
                let _ = file.write_all(&length);
                let _ = file.write_all(&frame.data);
            }
        }
        if is_eld_no_data_marker(&frame.data) {
            // The AAC-ELD start marker is not audio and may appear at any
            // position, not only at the start of the stream. It is delivered
            // undecrypted by rust-airplay; a decoder handed it reports a
            // format error. Drop every exact marker and leave the timeline
            // untouched.
            log::debug!("audio: dropped the AAC-ELD no-data marker");
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(4 + frame.data.len());
        bytes.extend_from_slice(&(frame.data.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&frame.data);
        let outcome = {
            let guard = self
                .pipeline
                .lock()
                .map_err(|_| RenderError::Failed("audio pipeline lock poisoned".to_owned()))?;
            match guard.as_ref() {
                Some(pipeline) => pipeline.push(bytes.clone()),
                None => Err("audio helper is closed".to_owned()),
            }
        };
        match outcome {
            Ok(()) => {
                self.status.audio_frame();
                Ok(())
            }
            Err(error) => {
                log::warn!("audio helper failed: {error}; restarting the audio pipeline");
                self.stop();
                let pipeline = self.start()?;
                if let Ok(mut slot) = self.pipeline.lock() {
                    *slot = Some(pipeline);
                }
                self.status.audio_opened();
                let guard = self
                    .pipeline
                    .lock()
                    .map_err(|_| RenderError::Failed("audio pipeline lock poisoned".to_owned()))?;
                let pipeline = guard
                    .as_ref()
                    .ok_or_else(|| RenderError::Failed("audio helper is closed".to_owned()))?;
                pipeline.push(bytes).map_err(RenderError::Failed)?;
                self.status.audio_frame();
                Ok(())
            }
        }
    }

    fn flush(&self) -> Result<(), RenderError> {
        self.stop();
        let pipeline = self.start()?;
        if let Ok(mut slot) = self.pipeline.lock() {
            *slot = Some(pipeline);
        }
        self.status.audio_opened();
        Ok(())
    }

    fn close(&self) -> Result<(), RenderError> {
        self.stop();
        Ok(())
    }
}

impl Drop for HelperAudioStream {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The small shared slice of MediaRenderer needed by an already-open stream.
struct MediaRendererView {
    settings: Arc<Settings>,
}

impl MediaRendererView {
    fn video_args(&self, codec: VideoCodec) -> Vec<String> {
        video_args_for(&self.settings, codec)
    }

    fn audio_args(&self, volume: f64) -> Vec<String> {
        let mut args = vec![
            "-q".to_owned(),
            "-e".to_owned(),
            "fdsrc".to_owned(),
            format!("blocksize={AUDIO_BLOCKSIZE}"),
            "fd=0".to_owned(),
            "!".to_owned(),
            "aacparse".to_owned(),
            "!".to_owned(),
            "avdec_aac".to_owned(),
            "!".to_owned(),
            "audioconvert".to_owned(),
            "!".to_owned(),
            "audioresample".to_owned(),
            "!".to_owned(),
            "audio/x-raw,format=S16LE,rate=48000,channels=2".to_owned(),
            "!".to_owned(),
            "volume".to_owned(),
            format!("volume={volume:.4}"),
            "!".to_owned(),
            "alsasink".to_owned(),
        ];
        if !self.settings.audio_sink.trim().is_empty() {
            args.push(format!("device={}", self.settings.audio_sink));
        }
        args.push("sync=true".to_owned());
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn the_gate_blocks_a_park_only_stream_without_a_signal() {
        let path = std::env::temp_dir().join(format!(
            "scourge-airplay-render-gate-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let gate = ParkGate::new(path.clone(), Duration::from_secs(5), VideoPolicy::ParkOnly);
        gate.refresh();
        assert!(gate_error(&gate).is_some());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn video_is_always_fitted_to_the_panel() {
        let args = video_args_for(&Settings::default(), VideoCodec::H264);
        assert!(args.iter().any(|arg| arg == "videoscale"));
        assert!(args.iter().any(|arg| arg == "add-borders=true"));
        assert!(args.iter().any(|arg| {
            arg == "video/x-raw,width=1920,height=720,pixel-aspect-ratio=1/1"
        }));
        assert!(args.iter().any(|arg| arg == "force-aspect-ratio=false"));
        assert!(!args.iter().any(|arg| arg == "force-aspect-ratio=true"));
    }

    #[test]
    fn only_the_exact_eld_no_data_marker_is_dropped() {
        assert!(is_eld_no_data_marker(&[0x00, 0x68, 0x34, 0x00]));
        assert!(!is_eld_no_data_marker(&[0x00, 0x68, 0x34, 0x01]));
        assert!(!is_eld_no_data_marker(&[0x00, 0x68, 0x34]));
        assert!(!is_eld_no_data_marker(&[0xf8, 0xe8, 0x50, 0x00]));
    }

    #[test]
    fn the_owner_override_bypasses_the_gate() {
        let path = std::env::temp_dir().join(format!(
            "scourge-airplay-render-override-{}",
            std::process::id()
        ));
        let gate = ParkGate::new(path.clone(), Duration::from_secs(5), VideoPolicy::Always);
        gate.refresh();
        assert!(gate_error(&gate).is_none());
        let _ = std::fs::remove_file(path);
    }
}
