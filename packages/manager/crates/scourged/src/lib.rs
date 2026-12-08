// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! `scourged` / `scourge-pkg` command surface.

use anyhow::{bail, Context, Result};
use scourge_core::builtin;
use scourge_core::gates::Gates;
use scourge_core::http::{self, Request, Response};
use scourge_core::manifest::{sign_bundle, Bundle};
use scourge_core::state::{new_job_id, Config, Installed, Job, Paths, Receipt};
use scourge_core::transaction::{build_plan, sigfree_plan, Engine};
use scourge_core::util;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const USAGE: &str = "\
SCOURGE package manager

usage:
  scourge-pkg plan <bundle-dir> [--json] [--allow-unsigned] [--gates FILE]
  scourge-pkg apply <bundle-dir> --approve [--allow-unsigned] [--gates FILE]
  scourge-pkg apply-detached <bundle-dir> --approve [--allow-unsigned]
  scourge-pkg job <id> | jobs
  scourge-pkg apply-builtin sigfree --approve [--gates FILE]
  scourge-pkg list [--json]
  scourge-pkg status <package> [--json]
  scourge-pkg verify <package> [--json]
  scourge-pkg remove <package> --approve
  scourge-pkg recover [--json]
  scourge-pkg config [--json] [--set-package-mode permissioned|root]
  scourge-pkg probe-smack [--json]
  scourge-pkg sign <bundle-dir> --key-id ID --seed-hex HEX
  scourge-pkg keygen
  scourged [serve] [--bind 127.0.0.1:8094]

environment:
  SCOURGE_ROOT       state root (default /rw_data/scourge)
  SCOURGE_FS_ROOT    host root used for destinations (default /)
  SCOURGE_GATES      gate table path (default embedded config/update_gates.json)
  SCOURGE_NO_SYSTEMD set to skip service activation (tests only)
";

#[derive(Debug, Clone)]
struct Args {
    command: String,
    positional: Vec<String>,
    flags: HashMap<String, String>,
}

impl Args {
    fn flag(&self, name: &str) -> Option<&str> {
        self.flags.get(name).map(|s| s.as_str())
    }
    fn bool(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }
}

fn parse_args(argv: Vec<String>) -> Result<Args> {
    if argv.is_empty() {
        return Ok(Args {
            command: "help".into(),
            positional: Vec::new(),
            flags: HashMap::new(),
        });
    }
    let mut command = argv[0].clone();
    if command.starts_with('-') {
        command = "help".into();
    }
    let mut positional = Vec::new();
    let mut flags = HashMap::new();
    let mut i = if command == "help" { 0 } else { 1 };
    while i < argv.len() {
        let arg = &argv[i];
        if let Some(rest) = arg.strip_prefix("--") {
            if let Some((k, v)) = rest.split_once('=') {
                flags.insert(k.to_string(), v.to_string());
            } else if i + 1 < argv.len() && !argv[i + 1].starts_with('-') {
                flags.insert(rest.to_string(), argv[i + 1].clone());
                i += 1;
            } else {
                flags.insert(rest.to_string(), "true".into());
            }
        } else {
            positional.push(arg.clone());
        }
        i += 1;
    }
    Ok(Args {
        command,
        positional,
        flags,
    })
}

fn paths_from_env() -> Paths {
    let root = std::env::var_os("SCOURGE_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/rw_data/scourge"));
    let fs_root = std::env::var_os("SCOURGE_FS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    Paths { root, fs_root }
}

fn gates_from_args(args: &Args) -> Result<Gates> {
    Gates::load(args.flag("gates").map(Path::new))
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn require_bundle(args: &Args) -> Result<&str> {
    args.positional
        .first()
        .map(|s| s.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing bundle directory"))
}

pub fn run(argv: Vec<String>) -> Result<i32> {
    let args = parse_args(argv)?;
    if matches!(args.command.as_str(), "help" | "-h") {
        print!("{USAGE}");
        return Ok(0);
    }
    let paths = paths_from_env();
    paths.ensure_dirs().ok();
    let engine = Engine::new(&paths);

    match args.command.as_str() {
        "plan" => {
            let bundle = Bundle::open(Path::new(require_bundle(&args)?))?;
            let gates = gates_from_args(&args)?;
            bundle.verify_signature(
                args.flag("trust").map(Path::new).unwrap_or(&paths.trust()),
                args.bool("allow-unsigned"),
            )?;
            let installed = Installed::load(&paths, &bundle.manifest.id)?;
            let plan = build_plan(&bundle, &gates, &paths, installed.as_ref())?;
            if args.bool("json") {
                print_json(&plan.view())?;
            } else {
                print!("{}", plan.summary());
            }
            Ok(0)
        }
        "apply" => {
            let bundle = Bundle::open(Path::new(require_bundle(&args)?))?;
            let gates = gates_from_args(&args)?;
            bundle.verify_signature(
                args.flag("trust").map(Path::new).unwrap_or(&paths.trust()),
                args.bool("allow-unsigned"),
            )?;
            let installed = Installed::load(&paths, &bundle.manifest.id)?;
            let plan = build_plan(&bundle, &gates, &paths, installed.as_ref())?;
            if !args.bool("approve") {
                print!("{}", plan.summary());
                bail!("refusing to apply without --approve");
            }
            let receipt = engine.apply(&plan)?;
            if args.bool("json") {
                print_json(&receipt)?;
            } else {
                println!(
                    "status={} package={} version={} transaction={}",
                    receipt.status, receipt.package, receipt.version, receipt.transaction
                );
                if receipt.requires_reboot {
                    println!("reboot_required=1");
                }
            }
            Ok(0)
        }
        "apply-builtin" => {
            let id = require_bundle(&args)?;
            if id != "sigfree" {
                bail!("the only built-in package is sigfree");
            }
            let gates = gates_from_args(&args)?;
            let plan = sigfree_plan(&gates, &paths)?;
            if !args.bool("approve") {
                print!("{}", plan.summary());
                bail!("refusing to apply without --approve");
            }
            let receipt = engine.apply(&plan)?;
            print_json(&receipt)?;
            Ok(0)
        }
        "apply-detached" => {
            let bundle = Bundle::open(Path::new(require_bundle(&args)?))?;
            let gates = gates_from_args(&args)?;
            bundle.verify_signature(
                args.flag("trust").map(Path::new).unwrap_or(&paths.trust()),
                args.bool("allow-unsigned"),
            )?;
            if !args.bool("approve") {
                bail!("refusing to queue without --approve");
            }
            // Validate the plan before accepting the job; a queued job must
            // not be a surprise failure caused by an obviously bad bundle.
            let installed = Installed::load(&paths, &bundle.manifest.id)?;
            let plan = build_plan(&bundle, &gates, &paths, installed.as_ref())?;
            if plan.mutations.is_empty() && !plan.protected {
                bail!("nothing to do for {}", plan.id);
            }
            let id = new_job_id();
            let now = util::now_epoch();
            // Copy the complete bundle into local state before accepting the
            // job. The USB stick or SSH upload can disappear afterwards.
            let need = dir_size(&bundle.root)? + 8 * 1024 * 1024;
            let (free, _) = util::free_space(&paths.jobs())?;
            if free < need {
                bail!(
                    "not enough local space to stage {}: need {} bytes, {} free",
                    bundle.manifest.id,
                    need,
                    free
                );
            }
            let staged = paths.jobs().join(&id).join("bundle");
            stage_bundle(&bundle.root, &staged)?;
            let job = Job {
                id: id.clone(),
                bundle: staged.to_string_lossy().to_string(),
                approve: true,
                allow_unsigned: args.bool("allow-unsigned"),
                status: "pending".into(),
                created: now,
                updated: now,
                receipt: None,
                error: None,
            };
            job.save(&paths)?;
            println!("{id}");
            Ok(0)
        }
        "job" => {
            let id = require_bundle(&args)?;
            let job = Job::load(&paths, id)?
                .ok_or_else(|| anyhow::anyhow!("no such job: {id}"))?;
            print_json(&job)?;
            Ok(0)
        }
        "jobs" => {
            let jobs = Job::list(&paths)?;
            if args.bool("json") {
                print_json(&jobs)?;
            } else {
                for job in jobs {
                    println!(
                        "{:<24} {:<10} {}",
                        job.id, job.status, job.bundle
                    );
                }
            }
            Ok(0)
        }
        "remove" => {
            let id = require_bundle(&args)?;
            if !args.bool("approve") {
                bail!("refusing to remove {id} without --approve");
            }
            let receipt = engine.remove(id)?;
            print_json(&receipt)?;
            Ok(0)
        }
        "list" => {
            let list = engine.list()?;
            if args.bool("json") {
                print_json(&list)?;
            } else {
                for e in list {
                    println!(
                        "{:<20} {:<10} {:<14} {:<12} {}{}",
                        e.id,
                        e.version,
                        e.status,
                        e.provenance,
                        if e.protected { "protected " } else { "" },
                        e.display_name
                    );
                }
            }
            Ok(0)
        }
        "status" => {
            let id = require_bundle(&args)?;
            let gates = gates_from_args(&args)?;
            let installed = Installed::load(&paths, id)?;
            let verify = engine.verify(id, &gates)?;
            let value = json!({
                "id": id,
                "installed": installed,
                "verify": verify,
                "config": Config::load(&paths)?,
            });
            if args.bool("json") {
                print_json(&value)?;
            } else {
                println!("{id}");
                for item in &verify {
                    println!("  {:<40} {:<10} {}", item.name, item.status, item.detail);
                }
            }
            Ok(0)
        }
        "verify" => {
            let id = require_bundle(&args)?;
            let gates = gates_from_args(&args)?;
            let items = engine.verify(id, &gates)?;
            if args.bool("json") {
                print_json(&items)?;
            } else {
                for item in &items {
                    println!("{:<40} {:<10} {}", item.name, item.status, item.detail);
                }
            }
            if items.iter().any(|i| {
                !matches!(i.status.as_str(), "ok" | "ok-anchors" | "image-baked" | "unprovisioned")
            }) {
                return Ok(3);
            }
            Ok(0)
        }
        "recover" => {
            let recovered = engine.recover()?;
            if args.bool("json") {
                print_json(&recovered)?;
            } else if recovered.is_empty() {
                println!("nothing to recover");
            } else {
                for line in recovered {
                    println!("{line}");
                }
            }
            Ok(0)
        }
        "config" => {
            let mut cfg = Config::load(&paths)?;
            let mut changed = false;
            if let Some(mode) = args.flag("set-package-mode") {
                if !matches!(mode, "permissioned" | "root") {
                    bail!("package mode must be permissioned or root");
                }
                cfg.package_mode = mode.to_string();
                changed = true;
            }
            if let Some(shell) = args.flag("root-shell") {
                cfg.root_shell = matches!(shell, "1" | "on" | "true" | "yes");
                changed = true;
            }
            if changed {
                cfg.save(&paths)?;
                notify_config_changed();
            }
            if args.bool("json") {
                print_json(&cfg)?;
            } else {
                println!("package_mode={}", cfg.package_mode);
                println!("root_shell={}", cfg.root_shell);
                println!("log_max_bytes={}", cfg.log_max_bytes);
            }
            Ok(0)
        }
        "probe-smack" => {
            let probe = builtin::smack_probe()?;
            if args.bool("json") {
                let value: serde_json::Map<String, serde_json::Value> = probe
                    .iter()
                    .map(|(k, v)| (k.clone(), json!(v)))
                    .collect();
                print_json(&value)?;
            } else {
                for (k, v) in probe {
                    println!("{k}={v}");
                }
            }
            Ok(0)
        }
        "sign" => {
            let dir = require_bundle(&args)?;
            let key_id = args
                .flag("key-id")
                .ok_or_else(|| anyhow::anyhow!("--key-id is required"))?;
            let seed = args
                .flag("seed-hex")
                .ok_or_else(|| anyhow::anyhow!("--seed-hex is required"))?;
            let public = sign_bundle(Path::new(dir), key_id, seed)?;
            println!("public_key={public}");
            Ok(0)
        }
        "keygen" => {
            let (seed, public) = scourge_core::manifest::generate_signing_key();
            println!("private_seed_hex={seed}");
            println!("public_key_hex={public}");
            println!("Keep the seed offline; never commit it.");
            Ok(0)
        }
        "serve" => serve(&args, paths),
        other => {
            bail!("unknown command {other}; try --help");
        }
    }
}

fn serve(_args: &Args, paths: Paths) -> Result<i32> {
    let bind = _args
        .flag("bind")
        .unwrap_or("127.0.0.1:8094")
        .to_string();
    let paths = Arc::new(paths);
    let gates = Arc::new(Gates::load(None)?);
    let worker_paths = Arc::clone(&paths);
    let worker_gates = Arc::clone(&gates);
    std::thread::spawn(move || job_worker(worker_paths, worker_gates));
    eprintln!(
        "scourged {} serving on http://{} (state {})",
        scourge_core::PLATFORM_VERSION,
        bind,
        paths.root.display()
    );
    http::serve(&bind, move |req| handle_http(&req, &paths, &gates))
        .map(|_| 0)
        .map_err(|e| e.into())
}

fn job_worker(paths: Arc<Paths>, gates: Arc<Gates>) {
    let engine = Engine::new(&paths);
    let _ = engine.recover();
    // A job marked running before a reboot is retried; the transaction engine
    // is idempotent when the target bytes are already present.
    if let Ok(jobs) = Job::list(&paths) {
        for mut job in jobs {
            if job.status == "running" {
                job.status = "pending".into();
                job.updated = util::now_epoch();
                let _ = job.save(&paths);
            }
        }
    }
    loop {
        if let Ok(jobs) = Job::list(&paths) {
            for mut job in jobs.into_iter().filter(|j| j.status == "pending") {
                job.status = "running".into();
                job.updated = util::now_epoch();
                let _ = job.save(&paths);
                let result = (|| -> anyhow::Result<Receipt> {
                    if !job.approve {
                        anyhow::bail!("job was not approved");
                    }
                    let bundle = Bundle::open(Path::new(&job.bundle))?;
                    bundle.verify_signature(&paths.trust(), job.allow_unsigned)?;
                    let installed = Installed::load(&paths, &bundle.manifest.id)?;
                    let plan = build_plan(&bundle, &gates, &paths, installed.as_ref())?;
                    Engine::new(&paths).apply(&plan)
                })();
                job.updated = util::now_epoch();
                match result {
                    Ok(receipt) => {
                        job.status = "ok".into();
                        job.receipt = Some(receipt);
                        job.error = None;
                    }
                    Err(e) => {
                        job.status = "failed".into();
                        job.error = Some(format!("{e:#}"));
                    }
                }
                let _ = job.save(&paths);
                let _ = fs::remove_dir_all(paths.jobs().join(&job.id).join("bundle"));
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

fn notify_config_changed() {
    if std::env::var_os("SCOURGE_NO_SYSTEMD").is_some() {
        return;
    }
    let _ = std::process::Command::new("systemctl")
        .args(["try-restart", "scourge-micomd.service"])
        .status();
}

fn dir_size(path: &Path) -> Result<u64> {
    let mut total = 0u64;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.is_dir() {
            total = total.saturating_add(dir_size(&entry.path())?);
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}

fn stage_bundle(source: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)
        .with_context(|| format!("cannot create {}", destination.display()))?;
    for entry in fs::read_dir(source)
        .with_context(|| format!("cannot read bundle {}", source.display()))?
    {
        let entry = entry?;
        let src = entry.path();
        let dst = destination.join(entry.file_name());
        let meta = fs::symlink_metadata(&src)?;
        if meta.file_type().is_symlink() {
            bail!("bundle contains a symlink: {}", src.display());
        } else if meta.is_dir() {
            stage_bundle(&src, &dst)?;
        } else if meta.is_file() {
            fs::copy(&src, &dst)
                .with_context(|| format!("cannot stage {}", src.display()))?;
            let f = fs::File::open(&dst)?;
            f.sync_all()?;
        } else {
            bail!("bundle contains a special file: {}", src.display());
        }
    }
    scourge_core::util::fsync_dir(destination)?;
    Ok(())
}

fn handle_http(req: &Request, paths: &Paths, gates: &Gates) -> Response {
    match handle_http_inner(req, paths, gates) {
        Ok(resp) => resp,
        Err(e) => Response::error(400, &format!("{e:#}")),
    }
}

fn handle_http_inner(req: &Request, paths: &Paths, gates: &Gates) -> Result<Response> {
    let engine = Engine::new(paths);
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/health") => Ok(Response::json(
            200,
            &json!({
                "ok": true,
                "version": scourge_core::PLATFORM_VERSION,
                "package_mode": Config::load(paths)?.package_mode,
            }),
        )),
        ("GET", "/packages") => Ok(Response::json(200, &engine.list()?)),
        ("GET", "/config") => Ok(Response::json(200, &Config::load(paths)?)),
        ("POST", "/config") => {
            #[derive(serde::Deserialize)]
            struct Body {
                package_mode: Option<String>,
                root_shell: Option<bool>,
            }
            let body: Body = req.json()?;
            let mut cfg = Config::load(paths)?;
            if let Some(mode) = body.package_mode {
                if !matches!(mode.as_str(), "permissioned" | "root") {
                    return Ok(Response::error(400, "package_mode must be permissioned or root"));
                }
                cfg.package_mode = mode;
            }
            if let Some(shell) = body.root_shell {
                cfg.root_shell = shell;
            }
            cfg.save(paths)?;
            notify_config_changed();
            Ok(Response::json(200, &cfg))
        }
        ("GET", "/plan") => {
            let bundle_path = req.param("bundle").unwrap_or("");
            let bundle = open_web_bundle(bundle_path)?;
            bundle.verify_signature(
                &paths.trust(),
                req.param("allow_unsigned") == Some("1"),
            )?;
            let installed = Installed::load(paths, &bundle.manifest.id)?;
            let plan = build_plan(&bundle, gates, paths, installed.as_ref())?;
            Ok(Response::json(200, &plan.view()))
        }
        ("POST", "/apply") => {
            #[derive(serde::Deserialize)]
            struct Body {
                bundle: String,
                #[serde(default)]
                approve: bool,
                #[serde(default)]
                allow_unsigned: bool,
            }
            let body: Body = req.json()?;
            if !body.approve {
                return Ok(Response::error(403, "explicit approval is required"));
            }
            let bundle = open_web_bundle(&body.bundle)?;
            bundle.verify_signature(&paths.trust(), body.allow_unsigned)?;
            let installed = Installed::load(paths, &bundle.manifest.id)?;
            let plan = build_plan(&bundle, gates, paths, installed.as_ref())?;
            let receipt = engine.apply(&plan)?;
            Ok(Response::json(200, &receipt))
        }
        ("POST", "/remove") => {
            #[derive(serde::Deserialize)]
            struct Body {
                id: String,
                #[serde(default)]
                approve: bool,
            }
            let body: Body = req.json()?;
            if !body.approve {
                return Ok(Response::error(403, "explicit approval is required"));
            }
            let receipt = engine.remove(&body.id)?;
            Ok(Response::json(200, &receipt))
        }
        ("GET", "/status") => {
            let id = req.param("id").unwrap_or("");
            let installed = Installed::load(paths, id)?;
            let verify = engine.verify(id, gates)?;
            Ok(Response::json(
                200,
                &json!({"id": id, "installed": installed, "verify": verify}),
            ))
        }
        ("GET", "/probe-smack") => Ok(Response::json(200, &builtin::smack_probe()?)),
        ("GET", "/logs") => {
            let source = req.param("source").unwrap_or("");
            if source.is_empty()
                || !source
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                return Ok(Response::error(400, "invalid log source"));
            }
            let lines: usize = req
                .param("lines")
                .and_then(|s| s.parse().ok())
                .unwrap_or(200)
                .min(2000);
            let path = paths.logs().join(format!("{source}.log"));
            if !path.exists() {
                return Ok(Response::json(200, &json!({"source": source, "lines": []})));
            }
            let text = fs::read_to_string(&path)?;
            let tail: Vec<&str> = text.lines().rev().take(lines).collect::<Vec<_>>();
            let mut tail: Vec<&str> = tail.into_iter().rev().collect();
            tail.dedup_by(|a, b| a.is_empty() && b.is_empty());
            Ok(Response::json(200, &json!({"source": source, "lines": tail})))
        }
        ("GET", "/") => Ok(Response::text(
            200,
            "SCOURGE package manager. Try /health, /packages, /config.\n",
        )),
        _ => Ok(Response::error(404, "no such endpoint")),
    }
}

fn open_web_bundle(path: &str) -> Result<Bundle> {
    if path.is_empty() {
        bail!("bundle path is required");
    }
    let canonical = Path::new(path)
        .canonicalize()
        .with_context(|| format!("bundle path does not exist: {path}"))?;
    let allowed = ["/media/", "/run/media/", "/mnt/", "/rw_data/", "/tmp/"];
    let text = canonical.to_string_lossy();
    if !allowed.iter().any(|p| text.starts_with(p)) {
        bail!("bundle path is outside the local import roots");
    }
    Bundle::open(&canonical)
}

pub fn exit_code(result: Result<i32>) -> i32 {
    match result {
        Ok(code) => code,
        Err(e) => {
            eprintln!("ERROR: {e:#}");
            1
        }
    }
}

pub fn receipt_path(paths: &Paths, id: &str) -> PathBuf {
    paths.receipts().join(id)
}

pub fn last_receipt(paths: &Paths) -> Result<Option<Receipt>> {
    let path = paths.receipts().join("last.json");
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&fs::read(path)?)?))
}

pub fn ensure_owner_only(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(())
}

pub fn version_line() -> String {
    format!("scourge-pkg {}", scourge_core::PLATFORM_VERSION)
}

pub fn util_version() -> String {
    util::now_epoch().to_string()
}
