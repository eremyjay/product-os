//! Checker trait, RunContext, and pipeline that runs enabled checkers and merges findings.

use crate::config::Config;
use crate::finding::Finding;
use crate::logging::{observe, Observation, CACHE_WRITE, CHECKER_FINISHED, OPERATION_FAILED};
use crate::runner::CommandRunner;
use std::path::Path;

#[cfg(feature = "audit")]
pub mod audit;
#[cfg(feature = "clippy")]
pub mod clippy;
#[cfg(feature = "custom_tools")]
pub mod custom_tools;
#[cfg(feature = "dependency_checkers")]
pub mod dependency;
#[cfg(feature = "edition")]
pub mod edition;
#[cfg(feature = "llm")]
pub mod llm;
#[cfg(feature = "rustfmt")]
pub mod rustfmt;
#[cfg(feature = "scripts")]
pub mod scripts;
#[cfg(feature = "secrets_scan")]
pub mod secrets;
#[cfg(feature = "tests_checker")]
pub mod tests_checker;

/// Context passed to each checker: crate path, config, and exclude info.
#[derive(Debug)]
pub struct RunContext<'a> {
    pub crate_root: &'a Path,
    pub config: &'a Config,
}

/// A checker that can report findings (and optionally apply fixes).
pub trait Checker: Send + Sync {
    fn name(&self) -> &'static str;

    /// Run the checker; use runner for subprocess commands. Returns findings.
    fn run(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>>;

    /// If true, this checker can apply fixes when in apply mode (e.g. rustfmt, clippy --fix).
    fn can_apply(&self) -> bool {
        false
    }

    /// Apply fixes (only called when can_apply() and mode is apply). Default: no-op.
    fn apply(
        &self,
        _ctx: &RunContext<'_>,
        _runner: &mut dyn CommandRunner,
        _dry_run: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        Ok(())
    }
}

/// Build the list of enabled checkers (stub always; clippy/rustfmt/audit by feature and config).
pub fn enabled_checkers(config: &Config) -> Vec<Box<dyn Checker>> {
    let want = |name: &str| -> bool {
        match &config.checkers_enable {
            Some(list) => list.iter().any(|s| s.eq_ignore_ascii_case(name)),
            None => true,
        }
    };

    let mut out: Vec<Box<dyn Checker>> = Vec::new();
    if want("stub") {
        out.push(Box::new(StubChecker));
    }
    #[cfg(feature = "clippy")]
    if want("clippy") {
        out.push(Box::new(clippy::ClippyChecker));
    }
    #[cfg(feature = "rustfmt")]
    if want("rustfmt") {
        out.push(Box::new(rustfmt::RustfmtChecker));
    }
    #[cfg(feature = "audit")]
    if want("audit") {
        out.push(Box::new(audit::AuditChecker));
    }
    #[cfg(feature = "scripts")]
    if want("scripts") && !config.scripts.is_empty() {
        out.push(Box::new(scripts::ScriptsChecker::new(
            config.scripts.clone(),
        )));
    }
    #[cfg(feature = "custom_tools")]
    if want("custom_tools") && !config.custom_tools.is_empty() {
        out.push(Box::new(custom_tools::CustomToolsChecker::new(
            config.custom_tools.clone(),
        )));
    }
    #[cfg(feature = "tests_checker")]
    if want("tests") {
        out.push(Box::new(tests_checker::TestsChecker));
    }
    #[cfg(feature = "dependency_checkers")]
    if want("dependency_checkers") || want("deps") {
        out.push(Box::new(dependency::DependencyCheckers));
    }
    #[cfg(feature = "secrets_scan")]
    if want("secrets_scan") || want("secrets") {
        out.push(Box::new(secrets::SecretsChecker));
    }
    #[cfg(feature = "edition")]
    if want("edition") {
        out.push(Box::new(edition::EditionChecker));
    }
    #[cfg(feature = "llm")]
    if want("llm") {
        if let Some(ref llm_config) = config.llm {
            out.push(Box::new(llm::LlmChecker::new(llm_config.clone())));
        }
    }
    out
}

/// Stub checker (in-process; no runner). Always enabled.
struct StubChecker;

impl Checker for StubChecker {
    fn name(&self) -> &'static str {
        "stub"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        _runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        crate::stub::scan_stubs(ctx.crate_root, ctx.config)
    }
}

/// Run all enabled checkers and merge findings. When config.parallel is true, run read-only
/// checkers (stub, clippy, rustfmt --check, audit) in parallel where possible.
/// If no_cache is false, checker results are cached by (checker_id, crate_path, input hash).
pub fn run_pipeline(
    ctx: &RunContext<'_>,
    runner: &mut dyn CommandRunner,
    config: &Config,
    no_cache: bool,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    let checkers = enabled_checkers(config);
    let cache_dir = if no_cache {
        None
    } else {
        Some(
            config
                .cache_dir
                .clone()
                .unwrap_or_else(crate::cache::default_cache_dir),
        )
    };
    if config.parallel && checkers.len() > 1 {
        run_pipeline_parallel(ctx, runner, &checkers, cache_dir.as_deref())
    } else {
        run_pipeline_sequential(ctx, runner, &checkers, cache_dir.as_deref())
    }
}

fn run_observed(
    checker: &dyn Checker,
    ctx: &RunContext<'_>,
    runner: &mut dyn CommandRunner,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    let started = std::time::Instant::now();
    let result = checker.run(ctx, runner);
    let duration_ms = Some(started.elapsed().as_millis().min(u64::MAX as u128) as u64);
    let (descriptor, reason, explanation, outcome, findings) = match &result {
        Ok(findings) => (
            &CHECKER_FINISHED,
            "returned",
            "The checker returned findings. The count describes this invocation.",
            "completed",
            Some(findings.len()),
        ),
        Err(_) => (
            &OPERATION_FAILED,
            "checker_failed",
            "The checker returned an error. Inspect the caller's error for details.",
            "failed",
            None,
        ),
    };
    observe(
        descriptor,
        Observation {
            reason,
            explanation,
            stage: "checker",
            outcome,
            cause: None,
            checker: Some(checker.name()),
            findings,
            duration_ms,
        },
    );
    result
}

fn run_pipeline_sequential(
    ctx: &RunContext<'_>,
    runner: &mut dyn CommandRunner,
    checkers: &[Box<dyn Checker>],
    cache_dir: Option<&std::path::Path>,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    let mut all = Vec::new();
    for c in checkers {
        let findings = if let Some(dir) = cache_dir {
            let key = match crate::cache::compute_checker_input_hash(
                c.name(),
                ctx.crate_root,
                ctx.config,
            ) {
                Ok(key) => key,
                Err(error) => {
                    observe(&OPERATION_FAILED, Observation {
                        reason: "cache_input_unavailable",
                        explanation: "The checker input could not be fingerprinted. Caching is bypassed and the checker will run.",
                        stage: "cache_input",
                        outcome: "failed",
                        cause: Some(error.downcast_ref::<std::io::Error>()
                            .map(crate::logging::io_reason).unwrap_or("unknown")),
                        checker: Some(c.name()),
                        findings: None,
                        duration_ms: None,
                    });
                    all.extend(run_observed(c.as_ref(), ctx, runner)?);
                    continue;
                }
            };
            if let Some(cached) = crate::cache::load_cached(dir, key) {
                cached
            } else {
                let f = run_observed(c.as_ref(), ctx, runner)?;
                let result = crate::cache::store_cached(dir, key, &f);
                let (descriptor, reason, explanation, outcome, cause) = match &result {
                    Ok(()) => (
                        &CACHE_WRITE,
                        "stored",
                        "The local cache write returned successfully.",
                        "completed",
                        None,
                    ),
                    Err(error) => (
                        &OPERATION_FAILED,
                        "cache_write_failed",
                        "Findings remain available for this run, but the local cache write failed.",
                        "failed",
                        Some(
                            error
                                .downcast_ref::<std::io::Error>()
                                .map(crate::logging::io_reason)
                                .unwrap_or("serialization_failed"),
                        ),
                    ),
                };
                observe(
                    descriptor,
                    Observation {
                        reason,
                        explanation,
                        stage: "cache_write",
                        outcome,
                        cause,
                        checker: Some(c.name()),
                        findings: Some(f.len()),
                        duration_ms: None,
                    },
                );
                f
            }
        } else {
            run_observed(c.as_ref(), ctx, runner)?
        };
        all.extend(findings);
    }
    Ok(all)
}

fn run_pipeline_parallel(
    ctx: &RunContext<'_>,
    runner: &mut dyn CommandRunner,
    checkers: &[Box<dyn Checker>],
    cache_dir: Option<&std::path::Path>,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    run_pipeline_sequential(ctx, runner, checkers, cache_dir)
}

/// Fix order for apply mode: rustfmt first, then clippy.
pub const FIX_ORDER: &[&str] = &["rustfmt", "clippy"];

/// Run fixers in order (rustfmt then clippy). If dry_run, only print what would run.
pub fn run_apply(
    ctx: &RunContext<'_>,
    runner: &mut dyn CommandRunner,
    dry_run: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let checkers = enabled_checkers(ctx.config);
    for name in FIX_ORDER {
        for c in checkers.iter() {
            if c.name() == *name && c.can_apply() {
                c.apply(ctx, runner, dry_run)?;
                break;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod cache_failure_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingChecker(std::sync::Arc<AtomicUsize>);
    impl Checker for CountingChecker {
        fn name(&self) -> &'static str {
            "fixture"
        }
        fn run(
            &self,
            _: &RunContext<'_>,
            _: &mut dyn CommandRunner,
        ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(Vec::new())
        }
    }

    #[test]
    fn unavailable_cache_input_does_not_skip_the_checker() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing");
        let config = Config::default();
        let context = RunContext {
            crate_root: &missing,
            config: &config,
        };
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let checker = CountingChecker(calls.clone());
        let checkers: Vec<Box<dyn Checker>> = vec![Box::new(checker)];
        let mut runner = crate::runner::FallbackRunner::new();
        assert!(
            run_pipeline_sequential(&context, &mut runner, &checkers, Some(directory.path()))
                .unwrap()
                .is_empty()
        );
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }
}
