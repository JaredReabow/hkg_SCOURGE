// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Release guard for the WS5 fault hook.
//!
//! The crash hook is only reachable in a debug build that enabled the
//! `test-hooks` feature. This file is compiled in every profile, so the same
//! assertions run on a normal `cargo test` (feature off) and on
//! `cargo test --release --features test-hooks`, where they prove the hook is
//! inert even when the feature is on: the request must be ignored.
//!
//! Run the release half with:
//! `cargo test -p scourge-core --release --features test-hooks --test release_guard`

use scourge_core::failpoint;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Output, Stdio};

const ENV: &str = "SCOURGE_TEST_CRASH_AT";
const MARKER: &str = "SCOURGE-TEST-CRASH";
const CHILD_ENV: &str = "SCOURGE_RELEASE_GUARD_CHILD";

/// What the hook does when the build can arm it.
fn hook_should_abort() -> bool {
    cfg!(all(feature = "test-hooks", debug_assertions))
}

/// Child half: ask the hook to fire at a declared point.
#[test]
#[ignore = "child-process driver; the parent starts it"]
fn guard_child_driver() {
    if std::env::var_os(CHILD_ENV).is_none() {
        return;
    }
    failpoint::crash_at("pre-receipt");
    eprintln!("guard-child: survived");
}

fn run_child() -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "guard_child_driver",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "1")
        .env(ENV, "pre-receipt")
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

#[test]
fn the_hook_aborts_exactly_when_the_build_arms_it() {
    let output = run_child();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if hook_should_abort() {
        assert_eq!(
            output.status.signal(),
            Some(libc::SIGABRT),
            "an armed build must abort at the requested point\n{stderr}"
        );
        assert!(
            stderr.contains(&format!("{MARKER} fired pre-receipt")),
            "{stderr}"
        );
    } else {
        assert!(
            output.status.success(),
            "a build that cannot arm the hook must survive it\n{stderr}"
        );
        assert!(
            !stderr.contains(MARKER),
            "a build that cannot arm the hook still reported a crash\n{stderr}"
        );
        assert!(stderr.contains("guard-child: survived"), "{stderr}");
    }
}

#[test]
fn armed_agrees_with_the_compile_gate() {
    assert_eq!(failpoint::armed(), hook_should_abort());
}

/// `test-hooks` must never be a default feature: a default would put the hook
/// in every build that does not explicitly opt out.
#[test]
fn test_hooks_is_not_a_default_feature() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")).unwrap();
    let features = manifest
        .split("[features]")
        .nth(1)
        .expect("Cargo.toml has no [features] section");
    let features = features.split("\n[").next().unwrap();
    let mut default_line = None;
    for line in features.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("default") {
            default_line = Some(value.trim().to_string());
        }
    }
    assert_eq!(
        default_line.as_deref(),
        Some("= []"),
        "the default feature set must stay empty"
    );
    assert!(
        features.contains("test-hooks = []"),
        "the hook feature must be an explicit opt-in"
    );
}
