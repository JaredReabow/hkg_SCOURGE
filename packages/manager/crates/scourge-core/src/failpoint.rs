// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
//! Test-only crash hook for transaction fault injection (WS5).
//!
//! `SCOURGE_TEST_CRASH_AT=<point>[:n][,<point>[:n]...]` aborts the process at
//! the selected point, optionally on that point's `n`th occurrence (1-based,
//! default 1). An unknown or malformed point aborts immediately with
//! `unknown-failpoint` instead of being skipped, so a typo can never make a
//! fault-injection run pass without the crash it claims to inject.
//!
//! The hook only exists when **both** `feature = "test-hooks"` and
//! `debug_assertions` are on. In every other build [`armed`] is a constant
//! `false` and [`crash_at`] has no body, so the compiler drops the call sites:
//! a release build cannot read the variable and cannot abort.

/// Every point the fault harness may request.
///
/// `apply`, `remove` and `replace` reach the file and receipt points; only a
/// removal reaches `pre-sweep`, `post-link` (after each removed link) and
/// `post-sweep`, only a plan carrying `relations.replaces` reaches
/// `pre-replace`/`post-replace`, and only `adopt` reaches the `adopt-*` points.
pub const POINTS: &[&str] = &[
    "pre-sweep",
    "post-link",
    "post-sweep",
    "pre-backup",
    "post-backup",
    "pre-intent",
    "post-intent",
    "pre-write",
    "post-write",
    "pre-replace",
    "post-replace",
    "pre-registry",
    "post-registry",
    "pre-receipt",
    "post-receipt",
    "adopt-stop",
    "adopt-save",
    "adopt-saved",
];

/// Name of the variable the harness sets.
pub const ENV: &str = "SCOURGE_TEST_CRASH_AT";

/// Points that *return an error* instead of aborting, so the caller's failure
/// path can be exercised without a child process. Kept out of [`POINTS`] so a
/// crash harness never counts them.
pub const FAIL_POINTS: &[&str] = &["audit-intent", "audit-outcome"];

/// Name of the variable that requests a returned error.
pub const FAIL_ENV: &str = "SCOURGE_TEST_FAIL_AT";

/// True when `point` should fail in this process. A no-op constant in every
/// build without the test hooks, like [`crash_at`].
#[must_use]
pub fn fail_at(point: &str) -> bool {
    #[cfg(all(feature = "test-hooks", debug_assertions))]
    {
        return armed_hook::fail_at(point);
    }
    #[cfg(not(all(feature = "test-hooks", debug_assertions)))]
    {
        let _ = point;
        false
    }
}

/// True only in a debug build that enabled `test-hooks`. A constant, so an
/// unarmed build has no reachable abort.
#[must_use]
pub const fn armed() -> bool {
    cfg!(all(feature = "test-hooks", debug_assertions))
}

/// Abort at `point` when [`ENV`] selects it. A no-op unless [`armed`]; the
/// unarmed body does not exist, so nothing reads the environment.
#[inline]
pub fn crash_at(point: &str) {
    #[cfg(all(feature = "test-hooks", debug_assertions))]
    {
        armed_hook::crash_at(point);
    }
    #[cfg(not(all(feature = "test-hooks", debug_assertions)))]
    {
        let _ = point;
    }
}

#[cfg(all(feature = "test-hooks", debug_assertions))]
mod armed_hook {
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::Mutex;

    /// Prefix of the line written to stderr before the abort, so a parent can
    /// tell a requested crash from any other failure.
    pub const MARKER: &str = "SCOURGE-TEST-CRASH";

    pub(super) struct Request {
        pub(super) point: String,
        pub(super) occurrence: u32,
    }

    #[derive(Default)]
    pub(super) struct Selection {
        pub(super) requests: Vec<Request>,
        counts: HashMap<String, u32>,
        /// The offending spec when the variable cannot be honoured.
        pub(super) invalid: Option<String>,
    }

    impl Selection {
        pub(super) fn parse(raw: &str) -> Selection {
            let mut selection = Selection::default();
            for spec in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let (point, occurrence) = match spec.rsplit_once(':') {
                    Some((point, n)) => match n.parse::<u32>() {
                        Ok(n) if n > 0 => (point, n),
                        _ => {
                            selection.invalid = Some(spec.to_string());
                            return selection;
                        }
                    },
                    None => (spec, 1),
                };
                if !super::POINTS.contains(&point)
                    || selection.requests.iter().any(|r| r.point == point)
                {
                    selection.invalid = Some(spec.to_string());
                    return selection;
                }
                selection.requests.push(Request {
                    point: point.to_string(),
                    occurrence,
                });
            }
            selection
        }
    }

    // `Mutex::new` is const but `HashMap::new` is not, so the parsed selection
    // lives behind an `Option` filled on first use.
    static SELECTION: Mutex<Option<Selection>> = Mutex::new(None);

    /// A failing call is reported once; a second call at the same point in the
    /// same process fails again only when the request says so.
    pub fn fail_at(point: &str) -> bool {
        let Ok(raw) = std::env::var(super::FAIL_ENV) else {
            return false;
        };
        let mut guard = FAIL_COUNTS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let counts = guard.get_or_insert_with(std::collections::HashMap::new);
        for spec in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (name, occurrence) = match spec.rsplit_once(':') {
                Some((name, n)) => (name, n.parse::<u32>().unwrap_or(1)),
                None => (spec, 1),
            };
            if name != point {
                continue;
            }
            let count = counts.entry(point.to_string()).or_insert(0);
            *count += 1;
            return *count == occurrence.max(1);
        }
        false
    }

    static FAIL_COUNTS: Mutex<Option<std::collections::HashMap<String, u32>>> =
        Mutex::new(None);

    pub fn crash_at(point: &str) {
        let Ok(raw) = std::env::var(super::ENV) else {
            return;
        };
        let mut guard = SELECTION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let selection = guard.get_or_insert_with(|| Selection::parse(&raw));
        if let Some(invalid) = &selection.invalid {
            fail(&format!(
                "{MARKER} unknown-failpoint {invalid} (declared: {})",
                super::POINTS.join(",")
            ));
        }
        let count = {
            let count = selection.counts.entry(point.to_string()).or_insert(0);
            *count += 1;
            *count
        };
        let hit = selection
            .requests
            .iter()
            .any(|request| request.point == point && request.occurrence == count);
        drop(guard);
        if hit {
            fail(&format!("{MARKER} fired {point}:{count}"));
        }
    }

    /// Report and abort. Draining the core limit first keeps a test crash from
    /// dumping the harness binary into the tree.
    fn fail(message: &str) -> ! {
        // SAFETY: setrlimit only lowers this process's own core limit.
        unsafe {
            libc::setrlimit(
                libc::RLIMIT_CORE,
                &libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                },
            );
        }
        let mut stderr = std::io::stderr();
        let _ = writeln!(stderr, "{message}");
        let _ = stderr.flush();
        std::process::abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_declared_point_is_unique_and_named() {
        let mut seen = std::collections::HashSet::new();
        for point in POINTS {
            assert!(seen.insert(*point), "duplicate failpoint {point}");
            assert!(
                point
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '-' || c == ':'),
                "failpoint {point} must stay a lowercase dash name"
            );
        }
    }

    #[cfg(all(feature = "test-hooks", debug_assertions))]
    #[test]
    fn selection_parses_point_occurrence_and_rejects_unknown_names() {
        use super::armed_hook::Selection;

        let selection = Selection::parse("pre-backup, post-receipt:2");
        assert!(selection.invalid.is_none());
        assert_eq!(selection.requests.len(), 2);
        assert_eq!(selection.requests[0].point, "pre-backup");
        assert_eq!(selection.requests[0].occurrence, 1);
        assert_eq!(selection.requests[1].occurrence, 2);

        // The reported spec is the one that could not be honoured: a duplicate
        // request is rejected on its second occurrence.
        for (bad, offending) in [
            ("nope", "nope"),
            ("pre-backup:0", "pre-backup:0"),
            ("pre-backup:x", "pre-backup:x"),
            ("pre-backup,pre-backup", "pre-backup"),
        ] {
            let selection = Selection::parse(bad);
            assert_eq!(selection.invalid.as_deref(), Some(offending), "{bad}");
        }
    }

    #[test]
    fn armed_agrees_with_the_compile_gate() {
        assert_eq!(
            armed(),
            cfg!(all(feature = "test-hooks", debug_assertions)),
            "the hook must be armed exactly when the feature and debug assertions are both on"
        );
    }
}
