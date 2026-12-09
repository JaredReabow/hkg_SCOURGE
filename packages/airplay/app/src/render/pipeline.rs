// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! A bounded writer into a child GStreamer pipeline.

use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const QUEUE: usize = 4;

enum Job {
    Data(Vec<u8>, Sender<Result<(), String>>),
    Close(Sender<()>),
}

pub struct Pipeline {
    child: Mutex<Option<Child>>,
    jobs: Arc<SyncSender<Job>>,
    closed: AtomicBool,
}

impl Pipeline {
    pub fn start(
        program: &str,
        args: &[String],
        environment: &[(String, String)],
        stderr_path: Option<&std::path::Path>,
    ) -> Result<Self, String> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(match stderr_path {
                Some(path) => {
                    let file = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(path)
                        .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
                    Stdio::from(file)
                }
                None => Stdio::null(),
            });
        for (key, value) in environment {
            command.env(key, value);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("cannot start {program}: {error}"))?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            return Err(format!("{program} has no standard input"));
        };
        let (jobs, receiving) = std::sync::mpsc::sync_channel::<Job>(QUEUE);
        if let Err(error) = std::thread::Builder::new()
            .name("airplay-pipeline-writer".to_owned())
            .spawn(move || write_loop(stdin, receiving))
        {
            let _ = child.kill();
            return Err(format!("cannot start the pipeline writer: {error}"));
        }
        Ok(Self {
            child: Mutex::new(Some(child)),
            jobs: Arc::new(jobs),
            closed: AtomicBool::new(false),
        })
    }

    pub fn push(&self, data: Vec<u8>) -> Result<(), String> {
        if self.closed.load(Ordering::SeqCst) {
            return Err("the pipeline is closed".to_owned());
        }
        if data.is_empty() {
            return Ok(());
        }
        let deadline = Instant::now() + WRITE_TIMEOUT;
        let (acknowledge, answer) = std::sync::mpsc::channel();
        let mut job = Job::Data(data, acknowledge);
        loop {
            match self.jobs.try_send(job) {
                Ok(()) => break,
                Err(TrySendError::Full(returned)) => {
                    job = returned;
                    if Instant::now() >= deadline {
                        return Err("the pipeline is not taking frames".to_owned());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
                Err(TrySendError::Disconnected(_)) => {
                    return Err("the pipeline is no longer reading".to_owned());
                }
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        answer
            .recv_timeout(left)
            .map_err(|_| "the pipeline did not acknowledge a frame".to_owned())?
    }

    pub fn close(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let (closed, waited) = std::sync::mpsc::channel();
        let stop_at = Instant::now() + CLOSE_TIMEOUT;
        if self.jobs.try_send(Job::Close(closed)).is_ok() {
            let _ = waited.recv_timeout(CLOSE_TIMEOUT);
        }
        // The writer drops stdin on Close, which gives fdsrc EOS. Wait briefly for
        // the sink to drain, then stop the process so a stuck decoder cannot hold
        // the receiver open.
        loop {
            let done = self
                .child
                .lock()
                .ok()
                .and_then(|mut child| child.as_mut().and_then(|child| child.try_wait().ok()))
                .flatten()
                .is_some();
            if done || Instant::now() >= stop_at {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.abort();
    }

    pub fn abort(&self) {
        if let Ok(mut slot) = self.child.lock() {
            if let Some(mut child) = slot.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.close();
    }
}

fn write_loop(mut stdin: ChildStdin, jobs: Receiver<Job>) {
    while let Ok(job) = jobs.recv() {
        match job {
            Job::Data(frames, acknowledge) => {
                let outcome = stdin
                    .write_all(&frames)
                    .map_err(|error| format!("pipeline write failed: {error}"));
                let failed = outcome.is_err();
                let _ = acknowledge.send(outcome);
                if failed {
                    return;
                }
            }
            Job::Close(closed) => {
                drop(stdin);
                let _ = closed.send(());
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cat_child_takes_frames_and_closes() {
        let pipeline = Pipeline::start("/bin/cat", &[], &[], None).unwrap();
        pipeline.push(b"hello".to_vec()).unwrap();
        pipeline.push(b"world".to_vec()).unwrap();
        pipeline.close();
        assert!(pipeline.push(b"after".to_vec()).is_err());
    }
}
