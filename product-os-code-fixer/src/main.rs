//! product-os-code-fixer — CLI to scan Rust crates for stubs and code-quality findings.

mod baseline;
mod cache;
mod checkers;
mod config;
mod finding;
mod logging;
mod output;
mod runner;
mod stub;
#[cfg(feature = "watch")]
mod watch;

use checkers::{run_apply, run_pipeline, RunContext};
use clap::Parser;
use config::Config;
use finding::Severity;
use output::{write_report, OutputFormat};
use std::path::PathBuf;
use std::process::ExitCode;

/// Exit codes:
/// - 0: No findings at or above --fail-on severity (and no tool error).
/// - 1: At least one finding at or above --fail-on, or a checker/tool error.
/// - 2: Invalid CLI args or config (e.g. path not a crate).
const EXIT_SUCCESS: i32 = 0;
const EXIT_FINDINGS: i32 = 1;
const EXIT_CONFIG: i32 = 2;

#[derive(Parser, Debug)]
#[command(
    name = "code-fixer",
    version,
    about = "Scan Rust crates for stubs and code-quality findings; report in human or JSON format."
)]
struct Cli {
    /// Path to the crate or workspace root (directory containing Cargo.toml)
    #[arg(long, short, default_value = ".")]
    path: PathBuf,

    /// Path to config file (overrides default code-fixer.toml / .code-fixer.toml lookup)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Mode: report (list only), suggest (with suggestions), apply (future: apply fixes)
    #[arg(long, default_value = "report", value_enum)]
    mode: RunMode,

    /// Output format: human-readable or JSON
    #[arg(long, default_value = "human", value_enum)]
    format: OutputFormat,

    /// Exit with code 1 if any finding has this severity or higher (error > warning > info)
    #[arg(long, default_value = "error", value_enum)]
    fail_on: FailOnSeverity,

    /// Write report to this file instead of stdout (parent dirs created if needed)
    #[arg(long)]
    output_file: Option<PathBuf>,

    /// Disable sandbox and run subprocess commands with std::process (e.g. for CI or debugging)
    #[arg(long)]
    no_sandbox: bool,

    /// In apply mode: show what would run but do not run fixers
    #[arg(long)]
    dry_run: bool,

    /// In apply mode: apply fixes without prompting (use with caution)
    #[arg(long)]
    apply: bool,

    /// Update baseline file with current findings (then exit; no fail-on from this run)
    #[arg(long)]
    update_baseline: bool,

    /// Report only findings in files changed since ref (e.g. HEAD, main)
    #[arg(long)]
    changed_since: Option<String>,

    /// In suggest mode: emit a single unified diff (patch) for suggested edits
    #[arg(long)]
    unified_diff: bool,

    /// Disable cache (re-run all checkers)
    #[arg(long)]
    no_cache: bool,

    /// Watch crate path for changes and re-run (requires feature "watch")
    #[arg(long)]
    watch: bool,
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
enum RunMode {
    Report,
    Suggest,
    Apply,
}

#[derive(clap::ValueEnum, Debug, Clone, Copy, PartialEq, Eq)]
enum FailOnSeverity {
    None,
    Info,
    Warning,
    Error,
}

impl FailOnSeverity {
    fn to_severity(self) -> Option<Severity> {
        match self {
            FailOnSeverity::None => None,
            FailOnSeverity::Info => Some(Severity::Info),
            FailOnSeverity::Warning => Some(Severity::Warning),
            FailOnSeverity::Error => Some(Severity::Error),
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    logging::init_stderr();
    let _dispatch_monitor = logging::start_dispatch_monitor();

    match run(&cli) {
        Ok(exit_code) => ExitCode::from(exit_code as u8),
        Err(e) => {
            eprintln!("error: {}", e);
            ExitCode::from(EXIT_CONFIG as u8)
        }
    }
}

fn run(cli: &Cli) -> Result<i32, Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(feature = "watch")]
    if cli.watch {
        return run_watch(cli).map(|()| EXIT_SUCCESS);
    }
    #[cfg(not(feature = "watch"))]
    if cli.watch {
        eprintln!("warning: --watch requires the 'watch' feature; ignoring. Build with --features watch to enable.");
    }

    let config_input = config::CliConfigInput {
        path: cli.path.clone(),
        config: cli.config.clone(),
        no_sandbox: cli.no_sandbox,
        update_baseline: cli.update_baseline,
        changed_since: cli.changed_since.clone(),
    };
    let config = Config::load(&config_input).inspect_err(|_| {
        observe_failure(
            "configuration",
            "configuration_failed",
            "Configuration loading failed. Inspect the CLI error for the configuration issue.",
        );
    })?;
    let crate_root = config.resolve_crate_root().inspect_err(|_| {
        observe_failure(
            "crate_root",
            "crate_root_failed",
            "The requested crate root could not be resolved.",
        );
    })?;

    let mut runner = create_runner(&config).inspect_err(|_| {
        observe_failure(
            "runner_initialization",
            "runner_initialization_failed",
            "The configured command runner could not be initialized.",
        );
    })?;
    let ctx = RunContext {
        crate_root: &crate_root,
        config: &config,
    };

    let no_cache = cli.no_cache;
    let mut findings = run_pipeline(&ctx, &mut *runner, &config, no_cache)?;

    if let Some(ref ref_name) = cli.changed_since {
        let changed = changed_files(&crate_root, ref_name).unwrap_or_else(|_| {
            observe_failure(
                "changed_files",
                "changed_files_failed",
                "The changed-file query failed. Findings remain unfiltered.",
            );
            Vec::new()
        });
        if !changed.is_empty() {
            findings.retain(|f| {
                changed
                    .iter()
                    .any(|p| f.path.contains(p) || p.contains(&f.path))
            });
        }
    }

    let baseline_path = config
        .baseline_path
        .clone()
        .unwrap_or_else(|| crate_root.join("code-fixer.baseline.json"));
    let baseline_set = baseline::load_baseline(&baseline_path).unwrap_or_default();

    if cli.update_baseline {
        baseline::save_baseline(&baseline_path, &findings)?;
        let format = match cli.format {
            OutputFormat::Human => output::ReportFormat::Human,
            OutputFormat::Json => output::ReportFormat::Json,
            OutputFormat::Sarif => output::ReportFormat::Sarif,
            OutputFormat::SuggestionsJson => output::ReportFormat::SuggestionsJson,
        };
        write_report(&findings, format, cli.output_file.as_deref())?;
        return Ok(EXIT_SUCCESS);
    }

    let findings_for_fail = baseline::filter_to_new(&findings, &baseline_set);

    if cli.mode == RunMode::Suggest {
        for f in &findings {
            if let Some(ref s) = f.suggestion {
                eprintln!("  suggestion: {}", s);
            }
        }
    }

    if cli.mode == RunMode::Apply {
        let fixable = findings
            .iter()
            .any(|f| f.category == "rustfmt" || f.category == "clippy");
        if fixable {
            let do_apply = cli.apply || {
                eprint!("Apply fixes (rustfmt then clippy)? [y/N] ");
                use std::io::{self, Write};
                let _ = io::stderr().flush();
                let mut line = String::new();
                io::stdin().read_line(&mut line).ok();
                line.trim().eq_ignore_ascii_case("y") || line.trim().eq_ignore_ascii_case("yes")
            };
            if do_apply {
                run_apply(&ctx, &mut *runner, cli.dry_run)?;
                if !cli.dry_run {
                    findings = run_pipeline(&ctx, &mut *runner, &config, no_cache)?;
                }
            }
        }
    }

    let format = match cli.format {
        OutputFormat::Human => output::ReportFormat::Human,
        OutputFormat::Json => output::ReportFormat::Json,
        OutputFormat::Sarif => output::ReportFormat::Sarif,
        OutputFormat::SuggestionsJson => output::ReportFormat::SuggestionsJson,
    };

    if cli.mode == RunMode::Suggest && cli.unified_diff {
        let patch = output::format_unified_diff(&findings);
        output::write_content(&patch, cli.output_file.as_deref(), findings.len())?;
    } else {
        write_report(&findings, format, cli.output_file.as_deref())?;
    }

    let fail_on = cli.fail_on.to_severity();
    let exit = if let Some(severity) = fail_on {
        if findings_for_fail.iter().any(|f| f.severity >= severity) {
            EXIT_FINDINGS
        } else {
            EXIT_SUCCESS
        }
    } else {
        EXIT_SUCCESS
    };

    Ok(exit)
}

#[cfg(feature = "watch")]
fn run_watch(cli: &Cli) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let config_input = config::CliConfigInput {
        path: cli.path.clone(),
        config: cli.config.clone(),
        no_sandbox: cli.no_sandbox,
        update_baseline: cli.update_baseline,
        changed_since: cli.changed_since.clone(),
    };
    let config = Config::load(&config_input).inspect_err(|_| {
        observe_failure("watch_configuration", "configuration_failed",
            "Watch configuration could not be loaded.");
    })?;
    let crate_root = config.resolve_crate_root().inspect_err(|_| {
        observe_failure("watch_root", "crate_root_failed",
            "The requested watch root could not be resolved.");
    })?;
    eprintln!(
        "Watching {:?}. Re-run on change (Ctrl+C to stop).",
        crate_root
    );
    watch::watch_loop(&crate_root, || {
        let mut runner = match create_runner(&config) {
            Ok(r) => r,
            Err(e) => {
                observe_failure("watch_runner", "runner_initialization_failed",
                    "The watch runner could not be initialized. The watcher remains active.");
                eprintln!("error: {}", e);
                return true;
            }
        };
        let ctx = RunContext {
            crate_root: &crate_root,
            config: &config,
        };
        let findings = match run_pipeline(&ctx, &mut *runner, &config, true) {
            Ok(f) => f,
            Err(e) => {
                observe_failure("watch_pipeline", "pipeline_failed",
                    "The watch scan failed. The watcher remains active for later changes.");
                eprintln!("error: {}", e);
                return true;
            }
        };
        let format = match cli.format {
            OutputFormat::Human => output::ReportFormat::Human,
            OutputFormat::Json => output::ReportFormat::Json,
            OutputFormat::Sarif => output::ReportFormat::Sarif,
            OutputFormat::SuggestionsJson => output::ReportFormat::SuggestionsJson,
        };
        if let Err(e) = write_report(&findings, format, cli.output_file.as_deref()) {
            eprintln!("error: {}", e);
        }
        true
    })
}

/// Return list of file paths (relative to crate_root) changed since ref.
fn changed_files(
    crate_root: &std::path::Path,
    ref_name: &str,
) -> Result<Vec<String>, Box<dyn std::error::Error + Send + Sync>> {
    let out = std::process::Command::new("git")
        .args(["diff", "--name-only", ref_name])
        .current_dir(crate_root)
        .output()?;
    if !out.status.success() {
        observe_failure(
            "changed_files",
            "git_diff_failed",
            "The changed-file query exited unsuccessfully. Findings remain unfiltered.",
        );
        return Ok(Vec::new());
    }
    let list: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| s.replace('\\', "/"))
        .collect();
    Ok(list)
}

#[track_caller]
fn observe_failure(stage: &'static str, reason: &'static str, explanation: &'static str) {
    logging::observe(
        &logging::OPERATION_FAILED,
        logging::Observation {
            reason,
            explanation,
            stage,
            outcome: "failed",
            cause: None,
            checker: None,
            findings: None,
            duration_ms: None,
        },
    );
}

/// Build the command runner (sandbox or fallback) from config. Phase 3 checkers will receive this.
#[cfg_attr(not(feature = "sandbox"), allow(unused_variables))]
fn create_runner(
    config: &Config,
) -> Result<Box<dyn runner::CommandRunner>, Box<dyn std::error::Error + Send + Sync>> {
    #[cfg(feature = "sandbox")]
    {
        if config.sandbox_enabled {
            let sandbox_config = if let Some(ref path) = config.sandbox_config_file {
                runner::load_sandbox_config_from_file(path)?
            } else {
                runner::default_sandbox_config()?
            };
            return Ok(Box::new(runner::SandboxRunner::new_with_log_trace(
                sandbox_config,
                logging::log_trace().clone(),
            )?));
        }
    }
    Ok(Box::new(runner::FallbackRunner::new()))
}
