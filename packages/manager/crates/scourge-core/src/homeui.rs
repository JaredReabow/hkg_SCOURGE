// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Manager-owned Home UI refresh (docs/25 §3, `home-ui-refresh@1`).
//!
//! After a QML or layout change the running `AppHomeScreen` still holds the old
//! QML in memory and Qt may serve a stale disk cache. The refresh the legacy
//! installers perform is two steps: remove the Qt QML caches, then ask the
//! running `AppLauncher` to terminate and relaunch app 11. Both steps are
//! best-effort disclosures, never transaction failures: the caller records a
//! Soft warning and the layout still survives a reboot.
//!
//! The process/environment discovery is the pattern the installers use
//! (`packages/airplay/scripts/run_stuff.sh`): find `AppLauncher` by
//! `/proc/<pid>/comm`, copy the session environment it was started with, and
//! fall back to `/tmp/session_appmgr.env` for the session-bus address
//! (docs/06). No binary is required to exist: a missing `dbus-send` is one
//! more Soft warning, not a hard dependency.

use crate::state::Paths;
use anyhow::{Context, Result};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Qt caches the legacy installers clear, in a fixed order. They hold
/// compiled QML and shader data keyed by file path, so a changed tile/page
/// must not be served from an old copy after an upgrade.
pub const QML_CACHE_DIRS: [&str; 5] = [
    "/root/.cache/qtshadercache",
    "/root/.cache/AppHomeScreen",
    "/root/.cache/qmlcache",
    "/tmp/qmlcache",
    "/tmp/qt-qml-cache",
];

/// The launcher's app id for AppHomeScreen (docs/06, house rule 6).
pub const APP_ID: u32 = 11;
pub const APP_NAME: &str = "AppHomeScreen";
pub const APP_PATH: &str = "/app/bin/AppHomeScreen";
pub const LAUNCHER_PROCESS: &str = "AppLauncher";
pub const LAUNCHER_DEST: &str = "com.lge.avn.applauncher";
pub const LAUNCHER_PATH: &str = "/Request";
pub const TERMINATE_METHOD: &str = "com.lge.avn.applauncher.request.terminate";
pub const LAUNCH_METHOD: &str = "com.lge.avn.applauncher.request.launch";
/// The session variables copied from the launcher, exactly the set the legacy
/// installers export. Nothing else from the launcher's environment is kept.
pub const LAUNCHER_ENV: [&str; 4] = [
    "DBUS_SESSION_BUS_ADDRESS",
    "XDG_RUNTIME_DIR",
    "WAYLAND_DISPLAY",
    "QT_QPA_PLATFORM",
];
/// Fallback session-bus address file (docs/06).
pub const SESSION_BUS_FILE: &str = "/tmp/session_appmgr.env";
/// Test/deployment seam for the `dbus-send` binary, mirroring
/// `SCOURGE_SYSTEMCTL`. Production leaves it unset and uses PATH.
pub const HELPER_ENV: &str = "SCOURGE_DBUS_SEND";
/// Test seam for the `/proc` root used by process discovery.
pub const PROC_ROOT_ENV: &str = "SCOURGE_HOMEUI_PROC";

/// One command to run, with the environment it must carry. It is a value so
/// the lifecycle can be asserted without a launcher or a session bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Timeouts and seams for one refresh. Production uses [`RefreshContext::from_env`];
/// a test constructs the fields directly so no real launcher is involved.
#[derive(Debug, Clone)]
pub struct RefreshContext {
    pub proc_root: PathBuf,
    pub helper: PathBuf,
    pub terminate_wait_ms: u64,
    pub launch_attempts: u32,
    pub launch_wait_ms: u64,
    /// False skips the process restart (the cache clear still runs). The
    /// production context derives it from `SCOURGE_NO_SYSTEMD`, the seam tests
    /// use; an explicit context sets it directly.
    pub restart: bool,
}

impl Default for RefreshContext {
    fn default() -> RefreshContext {
        RefreshContext {
            proc_root: PathBuf::from("/proc"),
            helper: PathBuf::from("dbus-send"),
            terminate_wait_ms: 2000,
            launch_attempts: 3,
            launch_wait_ms: 2000,
            restart: true,
        }
    }
}

impl RefreshContext {
    pub fn from_env() -> RefreshContext {
        let mut context = RefreshContext::default();
        if let Some(value) = std::env::var_os(HELPER_ENV) {
            context.helper = PathBuf::from(value);
        }
        if let Some(value) = std::env::var_os(PROC_ROOT_ENV) {
            context.proc_root = PathBuf::from(value);
        }
        // `SCOURGE_NO_SYSTEMD` is the test seam every service action honours;
        // an explicit helper overrides it so the lifecycle can still be tested.
        context.restart = std::env::var_os("SCOURGE_NO_SYSTEMD").is_none()
            || std::env::var_os(HELPER_ENV).is_some();
        context
    }
}

/// What one refresh actually did. `relaunched` is true only when the launch
/// call completed; every other path leaves a Soft warning instead of a
/// success claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// Cache directories that were removed, in [`QML_CACHE_DIRS`] order.
    pub cleared: Vec<String>,
    pub relaunched: bool,
    /// Why the refresh is incomplete, if it is. `None` means the caches were
    /// clean (missing is clean) and the launcher relaunched the app.
    pub soft: Option<String>,
}

impl Outcome {
    /// The receipt/job Soft-warning line for an incomplete refresh. A
    /// completed refresh has no line: silence is the success record.
    pub fn soft_warning(&self) -> Option<String> {
        self.soft
            .as_ref()
            .map(|reason| format!("home-ui-refresh: {reason}"))
    }
}

/// Refresh the Home UI with production discovery and timings.
pub fn refresh(paths: &Paths) -> Outcome {
    refresh_with(paths, &RefreshContext::from_env())
}

/// Refresh the Home UI with explicit discovery settings. Every failure is
/// collected into [`Outcome::soft`]; this function never returns `Err`, so a
/// refresh can never roll back a committed file change.
pub fn refresh_with(paths: &Paths, context: &RefreshContext) -> Outcome {
    let mut notes = Vec::new();
    let mut cleared = Vec::new();
    for destination in QML_CACHE_DIRS {
        match clear_cache(paths, destination) {
            Ok(true) => cleared.push(destination.to_string()),
            Ok(false) => {}
            Err(error) => notes.push(format!("qml cache {destination} was not cleared: {error:#}")),
        }
    }

    let soft = |notes: Vec<String>| {
        if notes.is_empty() {
            None
        } else {
            Some(notes.join("; "))
        }
    };
    if !context.restart {
        notes.push("AppHomeScreen was not restarted (SCOURGE_NO_SYSTEMD)".into());
        return Outcome {
            cleared,
            relaunched: false,
            soft: soft(notes),
        };
    }
    let Some(launcher) = discover_launcher(paths, context) else {
        notes.push("AppLauncher is not running, so AppHomeScreen was not restarted".into());
        return Outcome {
            cleared,
            relaunched: false,
            soft: soft(notes),
        };
    };
    let specs = commands(&context.helper, &launcher.env);
    // Terminate is best-effort: the app may already be gone, and the launch is
    // what the owner sees. A missing helper, by contrast, is fatal to the
    // restart and is reported once.
    if let Err(error) = run(&specs[0]) {
        if error.kind() == io::ErrorKind::NotFound {
            notes.push(format!(
                "restart helper {} is unavailable, so AppHomeScreen was not restarted",
                context.helper.display()
            ));
            return Outcome {
                cleared,
                relaunched: false,
                soft: soft(notes),
            };
        }
    }
    wait_ms(context.terminate_wait_ms);
    let mut launched = false;
    let mut last = String::new();
    for attempt in 1..=context.launch_attempts.max(1) {
        match run(&specs[1]) {
            Ok(()) => {
                launched = true;
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                notes.push(format!(
                    "restart helper {} is unavailable, so AppHomeScreen was not restarted",
                    context.helper.display()
                ));
                return Outcome {
                    cleared,
                    relaunched: false,
                    soft: soft(notes),
                };
            }
            Err(error) => {
                last = format!("{error}");
                if attempt < context.launch_attempts {
                    wait_ms(context.launch_wait_ms);
                }
            }
        }
    }
    if !launched {
        notes.push(format!(
            "AppHomeScreen did not relaunch through AppLauncher ({last})"
        ));
    }
    Outcome {
        cleared,
        relaunched: launched,
        soft: soft(notes),
    }
}

/// The terminate + launch pair for one discovered launcher environment. The
/// manager never kills the UI directly: the launcher owns the app lifecycle.
pub fn commands(helper: &Path, env: &[(String, String)]) -> Vec<CommandSpec> {
    let program = helper.to_string_lossy().to_string();
    let base = |method: &str| -> Vec<String> {
        vec![
            "--session".into(),
            "--type=method_call".into(),
            format!("--dest={LAUNCHER_DEST}"),
            LAUNCHER_PATH.into(),
            method.into(),
            format!("int32:{APP_ID}"),
        ]
    };
    let mut launch = base(LAUNCH_METHOD);
    launch.push(format!("string:{APP_NAME}"));
    launch.push(format!("string:{APP_PATH}"));
    vec![
        CommandSpec {
            program: program.clone(),
            args: base(TERMINATE_METHOD),
            env: env.to_vec(),
        },
        CommandSpec {
            program,
            args: launch,
            env: env.to_vec(),
        },
    ]
}

struct Launcher {
    env: Vec<(String, String)>,
}

fn discover_launcher(paths: &Paths, context: &RefreshContext) -> Option<Launcher> {
    let pid = find_launcher(&context.proc_root)?;
    let mut env = read_environ(&context.proc_root.join(pid.to_string()).join("environ"));
    if !env
        .iter()
        .any(|(name, _)| name == "DBUS_SESSION_BUS_ADDRESS")
    {
        if let Some(address) = session_bus_from_file(paths) {
            env.push(("DBUS_SESSION_BUS_ADDRESS".into(), address));
        }
    }
    Some(Launcher { env })
}

/// Find the launcher by `/proc/<pid>/comm`, the same probe `adopt` uses for a
/// declared process. The kernel truncates `comm` to 15 bytes.
fn find_launcher(proc_root: &Path) -> Option<u32> {
    let entries = fs::read_dir(proc_root).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.chars().all(|character| character.is_ascii_digit()) {
            continue;
        }
        let pid: u32 = match name.parse() {
            Ok(pid) => pid,
            Err(_) => continue,
        };
        if pid == std::process::id() {
            continue;
        }
        let comm = match fs::read(entry.path().join("comm")) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let comm = &comm[..comm.iter().position(|byte| *byte == b'\n').unwrap_or(comm.len())];
        if comm == LAUNCHER_PROCESS.as_bytes() {
            return Some(pid);
        }
    }
    None
}

fn read_environ(path: &Path) -> Vec<(String, String)> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(_) => return Vec::new(),
    };
    bytes
        .split(|byte| *byte == 0)
        .filter_map(|entry| {
            let entry = String::from_utf8_lossy(entry);
            let (name, value) = entry.split_once('=')?;
            LAUNCHER_ENV
                .contains(&name)
                .then(|| (name.to_string(), value.to_string()))
        })
        .collect()
}

/// `DBUS_SESSION_BUS_ADDRESS=` from `/tmp/session_appmgr.env` (docs/06). The
/// file is read through `Paths::host`, so a fixture root stays self-contained.
fn session_bus_from_file(paths: &Paths) -> Option<String> {
    let path = manager_host(paths, SESSION_BUS_FILE);
    let text = fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        line.trim()
            .strip_prefix("DBUS_SESSION_BUS_ADDRESS=")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    })
}

/// Resolve one of this module's compile-time paths under the host root.
///
/// [`Paths::host`] applies the package-destination allowlist, which exists so a
/// manifest cannot name an arbitrary path; these constants are manager-owned
/// (`/root/.cache`, `/tmp`) and no package supplies them, so the allowlist is
/// not the right gate here. The destination must still be one of the
/// compile-time constants.
fn manager_host(paths: &Paths, destination: &str) -> PathBuf {
    debug_assert!(
        QML_CACHE_DIRS.contains(&destination) || destination == SESSION_BUS_FILE,
        "manager_host accepts only the fixed home-ui-refresh paths: {destination}"
    );
    paths
        .fs_root
        .join(destination.trim_start_matches('/'))
}

/// Remove one cache directory. A missing directory is already clean; a
/// symlink is refused rather than followed, so a planted link cannot widen the
/// delete outside the cache path.
fn clear_cache(paths: &Paths, destination: &str) -> Result<bool> {
    let host = manager_host(paths, destination);
    let meta = match fs::symlink_metadata(&host) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(error).with_context(|| format!("cannot inspect {}", host.display()))
        }
    };
    if meta.file_type().is_symlink() {
        anyhow::bail!(
            "refusing to follow the symlink at {} (a cache directory must not be a link)",
            host.display()
        );
    }
    if !meta.is_dir() {
        anyhow::bail!("{} is not a directory", host.display());
    }
    fs::remove_dir_all(&host).with_context(|| format!("cannot remove {}", host.display()))?;
    Ok(true)
}

fn run(spec: &CommandSpec) -> io::Result<()> {
    let status = Command::new(&spec.program)
        .args(&spec.args)
        .envs(spec.env.iter().map(|(name, value)| (name, value)))
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "{} exited with {status}",
            spec.program
        )))
    }
}

fn wait_ms(milliseconds: u64) {
    if milliseconds > 0 {
        std::thread::sleep(std::time::Duration::from_millis(milliseconds));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn scratch(prefix: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "scourge-homeui-{prefix}-{}-{}",
            std::process::id(),
            crate::util::now_epoch()
        ));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn test_context(root: &Path) -> RefreshContext {
        RefreshContext {
            proc_root: root.join("proc"),
            helper: root.join("dbus-send-fake"),
            terminate_wait_ms: 0,
            launch_attempts: 2,
            launch_wait_ms: 0,
            restart: true,
        }
    }

    fn fake_launcher(root: &Path, env: &[(&str, &str)]) -> u32 {
        let proc_root = root.join("proc");
        let pid = 4242u32;
        let dir = proc_root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("comm"), b"AppLauncher\n").unwrap();
        let mut environ = Vec::new();
        for (name, value) in env {
            environ.extend_from_slice(name.as_bytes());
            environ.push(b'=');
            environ.extend_from_slice(value.as_bytes());
            environ.push(0);
        }
        fs::write(dir.join("environ"), environ).unwrap();
        pid
    }

    fn fake_helper(root: &Path) -> (PathBuf, PathBuf) {
        let script = root.join("dbus-send-fake");
        let log = root.join("dbus-send.log");
        fs::write(
            &script,
            format!("#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n", log.display()),
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (script, log)
    }

    #[test]
    fn commands_are_the_documented_applauncher_lifecycle() {
        let env = vec![
            ("DBUS_SESSION_BUS_ADDRESS".to_string(), "unix:path=/tmp/bus".to_string()),
            ("XDG_RUNTIME_DIR".to_string(), "/run/user/root".to_string()),
        ];
        let specs = commands(Path::new("dbus-send"), &env);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].program, "dbus-send");
        assert_eq!(
            specs[0].args,
            vec![
                "--session",
                "--type=method_call",
                "--dest=com.lge.avn.applauncher",
                "/Request",
                "com.lge.avn.applauncher.request.terminate",
                "int32:11",
            ]
        );
        assert_eq!(
            specs[1].args,
            vec![
                "--session",
                "--type=method_call",
                "--dest=com.lge.avn.applauncher",
                "/Request",
                "com.lge.avn.applauncher.request.launch",
                "int32:11",
                "string:AppHomeScreen",
                "string:/app/bin/AppHomeScreen",
            ]
        );
        assert_eq!(specs[0].env, env);
        assert_eq!(specs[1].env, env);
        assert_eq!(specs[1].program, "dbus-send");
    }

    #[test]
    fn clearing_caches_and_finding_no_launcher_is_a_soft_warning() {
        let root = scratch("no-launcher");
        let paths = Paths::for_test(&root);
        for destination in QML_CACHE_DIRS {
            let host = manager_host(&paths, destination);
            fs::create_dir_all(host.join("nested")).unwrap();
            fs::write(host.join("nested/old.qmlc"), b"stale").unwrap();
        }
        let outcome = refresh_with(&paths, &test_context(&root));
        assert_eq!(outcome.cleared.len(), QML_CACHE_DIRS.len());
        for destination in QML_CACHE_DIRS {
            assert!(!manager_host(&paths, destination).exists());
        }
        assert!(!outcome.relaunched);
        let soft = outcome.soft_warning().expect("soft warning");
        assert!(soft.starts_with("home-ui-refresh: "), "{soft}");
        assert!(soft.contains("AppLauncher is not running"), "{soft}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_missing_helper_is_a_soft_warning_not_a_hard_dependency() {
        let root = scratch("no-helper");
        let paths = Paths::for_test(&root);
        fake_launcher(&root, &[("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/bus")]);
        let outcome = refresh_with(&paths, &test_context(&root));
        assert!(outcome.cleared.is_empty());
        assert!(!outcome.relaunched);
        let soft = outcome.soft_warning().expect("soft warning");
        assert!(soft.contains("is unavailable"), "{soft}");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_systemd_seam_skips_only_the_restart_and_says_so() {
        let root = scratch("skip");
        let paths = Paths::for_test(&root);
        fake_launcher(&root, &[("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/bus")]);
        let (helper, log) = fake_helper(&root);
        let mut context = test_context(&root);
        context.helper = helper;
        context.restart = false;
        let cache = manager_host(&paths, QML_CACHE_DIRS[2]);
        fs::create_dir_all(&cache).unwrap();
        let outcome = refresh_with(&paths, &context);
        assert!(!outcome.relaunched);
        assert_eq!(outcome.cleared, vec![QML_CACHE_DIRS[2].to_string()]);
        let soft = outcome.soft_warning().expect("soft warning");
        assert!(soft.contains("SCOURGE_NO_SYSTEMD"), "{soft}");
        assert!(!log.exists(), "the seam must not run the helper");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_lifecycle_runs_through_the_discovered_launcher_and_its_environment() {
        let root = scratch("lifecycle");
        let paths = Paths::for_test(&root);
        let pid = fake_launcher(
            &root,
            &[
                ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/tmp/bus"),
                ("XDG_RUNTIME_DIR", "/run/user/root"),
                ("UNRELATED", "not-copied"),
            ],
        );
        let (helper, log) = fake_helper(&root);
        let mut context = test_context(&root);
        context.helper = helper;
        let outcome = refresh_with(&paths, &context);
        assert!(outcome.relaunched, "{:?}", outcome.soft);
        assert_eq!(outcome.soft, None);
        let calls = fs::read_to_string(&log).unwrap();
        let calls: Vec<&str> = calls.lines().collect();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(calls[0].contains("com.lge.avn.applauncher.request.terminate"));
        assert!(calls[0].contains("int32:11"));
        assert!(calls[1].contains("com.lge.avn.applauncher.request.launch"));
        assert!(calls[1].contains("string:AppHomeScreen"));
        assert!(calls[1].contains("string:/app/bin/AppHomeScreen"));
        assert_eq!(pid, 4242, "fixture pid changed");
        fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_session_bus_file_is_the_fallback_and_a_symlinked_cache_is_refused() {
        let root = scratch("fallback");
        let paths = Paths::for_test(&root);
        fake_launcher(&root, &[("XDG_RUNTIME_DIR", "/run/user/root")]);
        let bus_file = manager_host(&paths, SESSION_BUS_FILE);
        fs::create_dir_all(bus_file.parent().unwrap()).unwrap();
        fs::write(
            &bus_file,
            "DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/from-file\n",
        )
        .unwrap();
        let (helper, log) = fake_helper(&root);
        let mut context = test_context(&root);
        context.helper = helper;
        let cache = manager_host(&paths, QML_CACHE_DIRS[0]);
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(paths.fs_root.join("tmp"), &cache).unwrap();
        let outcome = refresh_with(&paths, &context);
        assert!(outcome.relaunched);
        assert!(outcome.cleared.is_empty());
        let soft = outcome.soft_warning().expect("soft warning");
        assert!(soft.contains("refusing to follow the symlink"), "{soft}");
        assert!(cache.exists(), "the symlink was followed or removed");
        assert!(fs::read_to_string(&log)
            .unwrap()
            .lines()
            .all(|line| line.contains("--dest=com.lge.avn.applauncher")));
        fs::remove_dir_all(&root).ok();
    }
}
