use std::path::PathBuf;

use clap::{Parser, Subcommand};

use product_os_model_sandbox::config::acl_paths::AclPathsConfig;
use product_os_model_sandbox::config::file::{discover_config, from_file};
use product_os_model_sandbox::config::{
    ConfigFormat, DenyAction, PermissionsConfig, PolicyConfig, ResourceConfig, RuleConfig,
    SandboxConfig, SandboxSettings,
};
use product_os_model_sandbox::defaults::{
    compose_profiles, discover_profiles_dir, load_default_profile, load_profiles,
};
use product_os_model_sandbox::error::SandboxError;
use product_os_model_sandbox::executor::{DryRunResult, Sandbox};
use product_os_model_sandbox::policy::{PolicyEngine, Verdict};
use product_os_model_sandbox::workspace::session::SessionDirConfig;
use product_os_model_sandbox::{events, logging};

fn observed_cli_trace() -> &'static (
    product_os_log_trace::LogTrace,
    std::sync::Arc<product_os_log_trace::DispatchCounters>,
) {
    static TRACE: std::sync::OnceLock<(
        product_os_log_trace::LogTrace,
        std::sync::Arc<product_os_log_trace::DispatchCounters>,
    )> = std::sync::OnceLock::new();
    TRACE.get_or_init(|| logging::model_sandbox_log_trace().with_statistics())
}

fn start_cli_dispatch_monitor() -> product_os_log_trace::tracing::DispatchMonitor {
    product_os_log_trace::tracing::DispatchMonitor::start(
        "product_os_model_sandbox_cli",
        std::sync::Arc::clone(&observed_cli_trace().1),
        std::time::Duration::from_secs(60),
    )
}

// ---------------------------------------------------------------------------
// CLI definitions
// ---------------------------------------------------------------------------

#[derive(Parser)]
#[command(
    name = "product-os-model-sandbox",
    version,
    about = "Command-line sandbox for controlled command execution"
)]
struct Cli {
    /// Path to config file
    #[arg(short, long, global = true)]
    config: Option<PathBuf>,

    /// Enable verbose logging
    #[arg(short, long, global = true)]
    verbose: bool,

    /// Suppress all output except errors
    #[arg(short, long, global = true)]
    quiet: bool,

    /// Action when a command is denied (deny or prompt)
    #[arg(long, global = true, value_parser = ["deny", "prompt"])]
    on_deny: Option<String>,

    /// Enable recursive subprocess enforcement
    #[arg(long, global = true)]
    recursive: bool,

    /// Additional ACL directories to scan (repeatable)
    #[arg(long = "acl-dir", global = true)]
    acl_dir: Vec<PathBuf>,

    /// Preferred config format for writes (toml, yaml, json)
    #[arg(long = "config-format", global = true, value_parser = ["toml", "yaml", "json"])]
    config_format: Option<String>,

    /// Explicit session directory root path
    #[arg(long = "session-dir", global = true)]
    session_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Execute a single command in the sandbox
    Exec(ExecArgs),
    /// Start an interactive sandboxed shell
    Shell(ShellArgs),
    /// Evaluate ACLs without executing the command
    DryRun(DryRunArgs),
    /// Validate a configuration file
    Check(CheckArgs),
    /// Hidden: used by the shell wrapper to check commands
    #[command(name = "__internal-check", hide = true)]
    InternalCheck(InternalCheckArgs),
}

#[derive(clap::Args)]
struct ExecArgs {
    /// Comma-separated allow patterns (e.g., "ls,cat,grep")
    #[arg(long)]
    allow: Option<String>,

    /// Comma-separated deny patterns (e.g., "rm,dd")
    #[arg(long)]
    deny: Option<String>,

    /// Comma-separated prompt patterns (e.g., "git:push *")
    #[arg(long)]
    prompt: Option<String>,

    /// Default policy when no rule matches
    #[arg(long, value_parser = ["allow", "deny", "prompt"])]
    default_policy: Option<String>,

    /// Disable OS-level sandboxing
    #[arg(long)]
    no_os_sandbox: bool,

    /// Command timeout in seconds
    #[arg(long)]
    timeout: Option<u64>,

    /// Maximum memory in MB
    #[arg(long)]
    max_memory: Option<u64>,

    /// Maximum CPU time in seconds
    #[arg(long)]
    max_cpu: Option<u64>,

    /// Maximum individual file write size in MB
    #[arg(long)]
    max_file_size: Option<u64>,

    /// Maximum open file descriptors
    #[arg(long)]
    max_open_files: Option<u64>,

    /// Maximum stack size in MB
    #[arg(long)]
    max_stack_size: Option<u64>,

    /// Disable core dumps (default when OS sandbox is active)
    #[arg(long)]
    no_core_dump: bool,

    /// Kill if no output for N seconds
    #[arg(long)]
    idle_timeout: Option<u64>,

    /// Deny all TCP/UDP network access
    #[arg(long)]
    no_network: bool,

    /// Deny DNS resolution
    #[arg(long)]
    no_dns: bool,

    /// Deny all file read operations
    #[arg(long)]
    no_file_read: bool,

    /// Deny all file write operations
    #[arg(long)]
    no_file_write: bool,

    /// Deny spawning child processes
    #[arg(long)]
    no_process_spawn: bool,

    /// Deny Unix domain socket access
    #[arg(long)]
    no_unix_sockets: bool,

    /// Deny IPC (pipes, shared memory, semaphores)
    #[arg(long)]
    no_ipc: bool,

    /// Deny access to device files
    #[arg(long)]
    no_device_access: bool,

    /// Deny reading environment variables
    #[arg(long)]
    no_env_access: bool,

    /// The command and arguments to execute
    #[arg(last = true, required = true)]
    command: Vec<String>,
}

#[derive(clap::Args)]
struct ShellArgs {
    /// Shell binary to use (default: $SHELL or /bin/sh)
    #[arg(long)]
    shell: Option<String>,

    /// Comma-separated allow patterns
    #[arg(long)]
    allow: Option<String>,

    /// Comma-separated deny patterns
    #[arg(long)]
    deny: Option<String>,

    /// Comma-separated prompt patterns
    #[arg(long)]
    prompt: Option<String>,

    /// Default policy when no rule matches
    #[arg(long, value_parser = ["allow", "deny", "prompt"])]
    default_policy: Option<String>,

    /// Disable OS-level sandboxing
    #[arg(long)]
    no_os_sandbox: bool,

    /// Command timeout in seconds
    #[arg(long)]
    timeout: Option<u64>,

    /// Maximum memory in MB
    #[arg(long)]
    max_memory: Option<u64>,

    /// Maximum CPU time in seconds
    #[arg(long)]
    max_cpu: Option<u64>,

    /// Maximum individual file write size in MB
    #[arg(long)]
    max_file_size: Option<u64>,

    /// Maximum open file descriptors
    #[arg(long)]
    max_open_files: Option<u64>,

    /// Maximum stack size in MB
    #[arg(long)]
    max_stack_size: Option<u64>,

    /// Disable core dumps (default when OS sandbox is active)
    #[arg(long)]
    no_core_dump: bool,

    /// Kill if no output for N seconds
    #[arg(long)]
    idle_timeout: Option<u64>,

    /// Deny all TCP/UDP network access
    #[arg(long)]
    no_network: bool,

    /// Deny DNS resolution
    #[arg(long)]
    no_dns: bool,

    /// Deny all file read operations
    #[arg(long)]
    no_file_read: bool,

    /// Deny all file write operations
    #[arg(long)]
    no_file_write: bool,

    /// Deny spawning child processes
    #[arg(long)]
    no_process_spawn: bool,

    /// Deny Unix domain socket access
    #[arg(long)]
    no_unix_sockets: bool,

    /// Deny IPC (pipes, shared memory, semaphores)
    #[arg(long)]
    no_ipc: bool,

    /// Deny access to device files
    #[arg(long)]
    no_device_access: bool,

    /// Deny reading environment variables
    #[arg(long)]
    no_env_access: bool,
}

#[derive(clap::Args)]
struct CheckArgs {
    /// Config file to validate (required)
    #[arg(short, long, required = true)]
    config: PathBuf,
}

#[derive(clap::Args)]
struct InternalCheckArgs {
    /// The full command string to evaluate
    command_string: String,
}

#[derive(clap::Args)]
struct DryRunArgs {
    /// Command and arguments to evaluate (use -- to separate from sandbox flags)
    #[arg(last = true, required = true)]
    command: Vec<String>,
}

// ---------------------------------------------------------------------------
// CLI rule parsing helpers
// ---------------------------------------------------------------------------

fn parse_cli_rules(input: &str) -> Vec<RuleConfig> {
    input
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|tok| {
            if let Some((cmd, arg_part)) = tok.split_once(':') {
                let args: Vec<String> = arg_part.split_whitespace().map(String::from).collect();
                RuleConfig {
                    command: cmd.to_string(),
                    args: if args.is_empty() { None } else { Some(args) },
                    message: None,
                }
            } else {
                RuleConfig {
                    command: tok.to_string(),
                    args: None,
                    message: None,
                }
            }
        })
        .collect()
}

/// Permission deny flags from CLI `--no-*` flags.
struct CliPermDenials {
    network: bool,
    dns: bool,
    file_read: bool,
    file_write: bool,
    process_spawn: bool,
    unix_sockets: bool,
    ipc: bool,
    device_access: bool,
    env_access: bool,
}

impl CliPermDenials {
    fn has_any(&self) -> bool {
        self.network
            || self.dns
            || self.file_read
            || self.file_write
            || self.process_spawn
            || self.unix_sockets
            || self.ipc
            || self.device_access
            || self.env_access
    }

    fn to_permissions_config(&self) -> PermissionsConfig {
        PermissionsConfig {
            network: if self.network { Some(false) } else { None },
            dns: if self.dns { Some(false) } else { None },
            file_read: if self.file_read { Some(false) } else { None },
            file_write: if self.file_write { Some(false) } else { None },
            process_spawn: if self.process_spawn {
                Some(false)
            } else {
                None
            },
            unix_sockets: if self.unix_sockets { Some(false) } else { None },
            ipc: if self.ipc { Some(false) } else { None },
            device_access: if self.device_access {
                Some(false)
            } else {
                None
            },
            env_access: if self.env_access { Some(false) } else { None },
        }
    }
}

/// Resource limit overrides from CLI flags.
struct CliResourceOverrides {
    timeout: Option<u64>,
    max_memory: Option<u64>,
    max_cpu: Option<u64>,
    max_file_size: Option<u64>,
    max_open_files: Option<u64>,
    max_stack_size: Option<u64>,
    no_core_dump: bool,
    idle_timeout: Option<u64>,
}

impl CliResourceOverrides {
    fn has_any(&self) -> bool {
        self.timeout.is_some()
            || self.max_memory.is_some()
            || self.max_cpu.is_some()
            || self.max_file_size.is_some()
            || self.max_open_files.is_some()
            || self.max_stack_size.is_some()
            || self.no_core_dump
            || self.idle_timeout.is_some()
    }

    fn to_resource_config(&self) -> ResourceConfig {
        ResourceConfig {
            timeout_seconds: self.timeout,
            max_memory_mb: self.max_memory,
            max_cpu_seconds: self.max_cpu,
            max_file_size_mb: self.max_file_size,
            max_open_files: self.max_open_files,
            max_stack_size_mb: self.max_stack_size,
            core_dump: if self.no_core_dump { Some(false) } else { None },
            idle_timeout_seconds: self.idle_timeout,
            ..Default::default()
        }
    }
}

/// Global CLI overrides (from top-level flags).
struct GlobalCliOverrides {
    on_deny: Option<String>,
    recursive: bool,
    acl_dir: Vec<PathBuf>,
    config_format: Option<String>,
    session_dir: Option<PathBuf>,
}

fn build_global_override(global: &GlobalCliOverrides) -> SandboxConfig {
    let mut cfg = SandboxConfig::default();
    let mut has_sandbox = false;
    let mut sandbox = SandboxSettings::default();

    if let Some(ref action) = global.on_deny {
        let deny_action = match action.as_str() {
            "deny" => DenyAction::Deny,
            "prompt" => DenyAction::Prompt,
            _ => return cfg,
        };
        sandbox.on_deny = Some(deny_action);
        has_sandbox = true;
    }

    if global.recursive {
        sandbox.recursive = Some(true);
        has_sandbox = true;
    }

    if let Some(ref fmt) = global.config_format {
        let config_format = match fmt.as_str() {
            "toml" => ConfigFormat::Toml,
            "yaml" => ConfigFormat::Yaml,
            "json" => ConfigFormat::Json,
            _ => return cfg,
        };
        sandbox.config_format = Some(config_format);
        has_sandbox = true;
    }

    if let Some(ref path) = global.session_dir {
        sandbox.session_dir = Some(SessionDirConfig {
            root_path: Some(path.to_string_lossy().to_string()),
            ..Default::default()
        });
        has_sandbox = true;
    }

    // Note: acl_dir is applied in load_merged_config as an append to existing dirs

    if has_sandbox {
        cfg.sandbox = Some(sandbox);
    }

    cfg
}

fn build_cli_override(
    allow: &Option<String>,
    deny: &Option<String>,
    prompt: &Option<String>,
    default_policy: &Option<String>,
    no_os_sandbox: bool,
    perm_denials: &CliPermDenials,
    resource_overrides: &CliResourceOverrides,
) -> SandboxConfig {
    let mut cfg = SandboxConfig::default();

    let mut has_policy = false;
    let mut policy = PolicyConfig::default();

    if let Some(ref a) = *allow {
        policy.allow = Some(parse_cli_rules(a));
        has_policy = true;
    }
    if let Some(ref d) = *deny {
        policy.deny = Some(parse_cli_rules(d));
        has_policy = true;
    }
    if let Some(ref p) = *prompt {
        policy.prompt = Some(parse_cli_rules(p));
        has_policy = true;
    }
    if let Some(ref dp) = *default_policy {
        policy.default = Some(dp.clone());
        has_policy = true;
    }
    if has_policy {
        cfg.policy = Some(policy);
    }

    if no_os_sandbox {
        cfg.sandbox = Some(SandboxSettings {
            os_sandbox: Some(false),
            ..Default::default()
        });
    }

    if resource_overrides.has_any() {
        cfg.resources = Some(resource_overrides.to_resource_config());
    }

    if perm_denials.has_any() {
        cfg.permissions = Some(perm_denials.to_permissions_config());
    }

    cfg
}

// ---------------------------------------------------------------------------
// Config loading: file -> env -> CLI overrides
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn load_merged_config(
    global_config: &Option<PathBuf>,
    global_overrides: &GlobalCliOverrides,
    allow: &Option<String>,
    deny: &Option<String>,
    prompt: &Option<String>,
    default_policy: &Option<String>,
    no_os_sandbox: bool,
    perm_denials: &CliPermDenials,
    resource_overrides: &CliResourceOverrides,
) -> Result<SandboxConfig, SandboxError> {
    let file_config = if let Some(ref path) = *global_config {
        from_file(path)?
    } else if let Some(path) = discover_config() {
        logging::emit(&observed_cli_trace().0, &events::CONFIG_DISCOVERED);
        from_file(&path)?
    } else {
        SandboxConfig::default()
    };

    let file_config = if let Some(profiles_dir) = discover_profiles_dir() {
        let mut base = load_default_profile(&profiles_dir)?
            .unwrap_or_default()
            .merge(file_config);
        let inherited_profiles = base
            .sandbox
            .as_ref()
            .and_then(|s| s.inherit.clone())
            .unwrap_or_default();
        if inherited_profiles.is_empty() {
            base
        } else {
            let profiles = load_profiles(&profiles_dir)?;
            base = compose_profiles(base, &inherited_profiles, &profiles)?;
            base
        }
    } else {
        file_config
    };

    let env_config = SandboxConfig::from_env()?;
    let cli_config = build_cli_override(
        allow,
        deny,
        prompt,
        default_policy,
        no_os_sandbox,
        perm_denials,
        resource_overrides,
    );
    let global_config_overrides = build_global_override(global_overrides);

    let mut config = file_config
        .merge(env_config)
        .merge(cli_config)
        .merge(global_config_overrides);

    // Append --acl-dir to existing acl_paths.directories (additional dirs)
    if !global_overrides.acl_dir.is_empty() {
        let extra_dirs: Vec<String> = global_overrides
            .acl_dir
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let sandbox = config.sandbox.get_or_insert_with(SandboxSettings::default);
        let acl_paths = sandbox
            .acl_paths
            .get_or_insert_with(AclPathsConfig::default);
        let mut dirs = acl_paths.directories.clone().unwrap_or_default();
        dirs.extend(extra_dirs);
        acl_paths.directories = Some(dirs);
    }

    Ok(config)
}

// ---------------------------------------------------------------------------
// exec subcommand
// ---------------------------------------------------------------------------

fn run_exec(
    args: ExecArgs,
    global_config: Option<PathBuf>,
    global_overrides: &GlobalCliOverrides,
) -> Result<i32, SandboxError> {
    let perm_denials = CliPermDenials {
        network: args.no_network,
        dns: args.no_dns,
        file_read: args.no_file_read,
        file_write: args.no_file_write,
        process_spawn: args.no_process_spawn,
        unix_sockets: args.no_unix_sockets,
        ipc: args.no_ipc,
        device_access: args.no_device_access,
        env_access: args.no_env_access,
    };
    let resource_overrides = CliResourceOverrides {
        timeout: args.timeout,
        max_memory: args.max_memory,
        max_cpu: args.max_cpu,
        max_file_size: args.max_file_size,
        max_open_files: args.max_open_files,
        max_stack_size: args.max_stack_size,
        no_core_dump: args.no_core_dump,
        idle_timeout: args.idle_timeout,
    };
    let config = load_merged_config(
        &global_config,
        global_overrides,
        &args.allow,
        &args.deny,
        &args.prompt,
        &args.default_policy,
        args.no_os_sandbox,
        &perm_denials,
        &resource_overrides,
    )?;

    let mut sandbox = Sandbox::new_with_log_trace(config, observed_cli_trace().0.clone())?;

    let cmd = &args.command[0];
    let cmd_args: Vec<&str> = args.command[1..].iter().map(String::as_str).collect();

    match sandbox.execute(cmd, &cmd_args) {
        Ok(result) => {
            if !result.stdout.is_empty() {
                print!("{}", result.stdout);
            }
            if !result.stderr.is_empty() {
                eprint!("{}", result.stderr);
            }
            Ok(result.exit_code)
        }
        Err(SandboxError::CommandDenied { command, args }) => {
            eprintln!("[sandbox] Command denied: {} {}", command, args.join(" "));
            Ok(126)
        }
        Err(SandboxError::Timeout(d)) => {
            eprintln!("[sandbox] Command timed out after {d:?}");
            Ok(124)
        }
        Err(SandboxError::IdleTimeout(d)) => {
            eprintln!("[sandbox] Command idle timed out after {d:?} with no output");
            Ok(124)
        }
        Err(e) => Err(e),
    }
}

// ---------------------------------------------------------------------------
// shell subcommand
// ---------------------------------------------------------------------------

fn run_shell(
    args: ShellArgs,
    global_config: Option<PathBuf>,
    global_overrides: &GlobalCliOverrides,
) -> Result<i32, SandboxError> {
    let perm_denials = CliPermDenials {
        network: args.no_network,
        dns: args.no_dns,
        file_read: args.no_file_read,
        file_write: args.no_file_write,
        process_spawn: args.no_process_spawn,
        unix_sockets: args.no_unix_sockets,
        ipc: args.no_ipc,
        device_access: args.no_device_access,
        env_access: args.no_env_access,
    };
    let resource_overrides = CliResourceOverrides {
        timeout: args.timeout,
        max_memory: args.max_memory,
        max_cpu: args.max_cpu,
        max_file_size: args.max_file_size,
        max_open_files: args.max_open_files,
        max_stack_size: args.max_stack_size,
        no_core_dump: args.no_core_dump,
        idle_timeout: args.idle_timeout,
    };
    let config = load_merged_config(
        &global_config,
        global_overrides,
        &args.allow,
        &args.deny,
        &args.prompt,
        &args.default_policy,
        args.no_os_sandbox,
        &perm_denials,
        &resource_overrides,
    )?;

    let shell_path = args
        .shell
        .or_else(|| std::env::var("SHELL").ok())
        .unwrap_or_else(|| "/bin/sh".to_string());

    let mut shell = product_os_model_sandbox::executor::SandboxShell::new_with_log_trace(
        config,
        &shell_path,
        observed_cli_trace().0.clone(),
    )?;
    shell.run()
}

// ---------------------------------------------------------------------------
// __internal-check subcommand
// ---------------------------------------------------------------------------

fn run_internal_check(
    args: InternalCheckArgs,
    global_config: Option<PathBuf>,
    global_overrides: &GlobalCliOverrides,
) -> Result<i32, SandboxError> {
    let no_denials = CliPermDenials {
        network: false,
        dns: false,
        file_read: false,
        file_write: false,
        process_spawn: false,
        unix_sockets: false,
        ipc: false,
        device_access: false,
        env_access: false,
    };
    let no_resource_overrides = CliResourceOverrides {
        timeout: None,
        max_memory: None,
        max_cpu: None,
        max_file_size: None,
        max_open_files: None,
        max_stack_size: None,
        no_core_dump: false,
        idle_timeout: None,
    };
    let config = load_merged_config(
        &global_config,
        global_overrides,
        &None,
        &None,
        &None,
        &None,
        false,
        &no_denials,
        &no_resource_overrides,
    )?;

    let policy_config = config.policy.unwrap_or_default();
    let engine = PolicyEngine::from_config(&policy_config)?;

    let parts: Vec<&str> = args.command_string.split_whitespace().collect();
    if parts.is_empty() {
        return Ok(0);
    }

    let command = parts[0];
    let cmd_args = &parts[1..];

    match engine.evaluate(command, cmd_args) {
        Verdict::Allow => Ok(0),
        Verdict::Deny => {
            eprintln!("[sandbox] Command denied: {}", args.command_string);
            Ok(1)
        }
        Verdict::Prompt(msg) => {
            use product_os_model_sandbox::prompt::{CacheMode, Prompter};
            let mut prompter = Prompter::new(CacheMode::NoCache);
            let allowed = prompter.prompt(command, cmd_args, &msg)?;
            if allowed { Ok(0) } else { Ok(1) }
        }
    }
}

// ---------------------------------------------------------------------------
// dry-run subcommand
// ---------------------------------------------------------------------------

fn run_dry_run(
    args: DryRunArgs,
    global_config: Option<PathBuf>,
    global_overrides: &GlobalCliOverrides,
) -> Result<i32, SandboxError> {
    let no_denials = CliPermDenials {
        network: false,
        dns: false,
        file_read: false,
        file_write: false,
        process_spawn: false,
        unix_sockets: false,
        ipc: false,
        device_access: false,
        env_access: false,
    };
    let no_resource_overrides = CliResourceOverrides {
        timeout: None,
        max_memory: None,
        max_cpu: None,
        max_file_size: None,
        max_open_files: None,
        max_stack_size: None,
        no_core_dump: false,
        idle_timeout: None,
    };
    let config = load_merged_config(
        &global_config,
        global_overrides,
        &None,
        &None,
        &None,
        &None,
        false,
        &no_denials,
        &no_resource_overrides,
    )?;

    let sandbox = Sandbox::new_with_log_trace(config, observed_cli_trace().0.clone())?;

    let cmd = &args.command[0];
    let cmd_args: Vec<&str> = args.command[1..].iter().map(String::as_str).collect();

    let result = sandbox.dry_run(cmd, &cmd_args);
    print_dry_run_result(&result);

    Ok(0)
}

fn print_dry_run_result(result: &DryRunResult) {
    println!("command_verdict: {:?}", result.command_verdict);
    for w in &result.warnings {
        println!("warning: {w}");
    }
}

// ---------------------------------------------------------------------------
// check subcommand
// ---------------------------------------------------------------------------

fn run_check(args: CheckArgs) -> Result<i32, SandboxError> {
    let config = match from_file(&args.config) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return Ok(1);
        }
    };

    let mut errors: Vec<String> = Vec::new();

    if let Some(ref policy) = config.policy {
        validate_rule_list(&policy.allow, "allow", &mut errors);
        validate_rule_list(&policy.deny, "deny", &mut errors);
        validate_rule_list(&policy.prompt, "prompt", &mut errors);
        check_conflicts(policy, &mut errors);
    }

    if let Some(ref gateway) = config.gateway
        && let Err(err) = gateway.validate()
    {
        errors.push(err.to_string());
    }

    if !errors.is_empty() {
        eprintln!("Config: {} (invalid)\n", args.config.display());
        for err in &errors {
            eprintln!("  error: {err}");
        }
        return Ok(1);
    }

    println!("Config: {} (valid)\n", args.config.display());
    pretty_print_config(&config);
    Ok(0)
}

fn validate_rule_list(rules: &Option<Vec<RuleConfig>>, category: &str, errors: &mut Vec<String>) {
    let rules = match rules {
        Some(r) => r,
        None => return,
    };
    for rule in rules {
        if rule.command.len() >= 2 && rule.command.starts_with('/') && rule.command.ends_with('/') {
            let pattern = &rule.command[1..rule.command.len() - 1];
            if regex::Regex::new(pattern).is_err() {
                errors.push(format!(
                    "{category} rule: invalid regex pattern '{}'",
                    rule.command
                ));
            }
        }

        if let Some(ref args) = rule.args {
            for arg in args {
                if arg.len() >= 2 && arg.starts_with('/') && arg.ends_with('/') {
                    let pattern = &arg[1..arg.len() - 1];
                    if regex::Regex::new(pattern).is_err() {
                        errors.push(format!(
                            "{category} rule '{}': invalid regex arg pattern '{arg}'",
                            rule.command
                        ));
                    }
                }
            }
        }
    }
}

fn check_conflicts(policy: &PolicyConfig, errors: &mut Vec<String>) {
    let allowed: Vec<&str> = policy
        .allow
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|r| r.args.is_none())
        .map(|r| r.command.as_str())
        .collect();

    let denied: Vec<&str> = policy
        .deny
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|r| r.args.is_none())
        .map(|r| r.command.as_str())
        .collect();

    for cmd in &allowed {
        if denied.contains(cmd) {
            errors.push(format!(
                "warning: command '{cmd}' appears in both allow and deny lists (deny takes priority)"
            ));
        }
    }
}

fn pretty_print_config(config: &SandboxConfig) {
    // [sandbox]
    println!("[sandbox]");
    if let Some(ref s) = config.sandbox {
        if let Some(ref name) = s.name {
            println!("  name: {name}");
        }
        println!(
            "  os_sandbox: {}",
            if s.os_sandbox.unwrap_or(false) {
                "enabled"
            } else {
                "disabled"
            }
        );
    } else {
        println!("  os_sandbox: disabled");
    }
    println!();

    // [policy]
    println!("[policy]");
    if let Some(ref p) = config.policy {
        println!("  default: {}", p.default.as_deref().unwrap_or("deny"));
        print_rules("  allow", &p.allow);
        print_rules("  deny", &p.deny);
        print_rules("  prompt", &p.prompt);
    } else {
        println!("  default: deny");
        println!("  (no rules)");
    }
    println!();

    // [filesystem]
    if let Some(ref fs) = config.filesystem {
        println!("[filesystem]");
        if let Some(ref r) = fs.read {
            println!("  read: {}", r.join(", "));
        }
        if let Some(ref w) = fs.write {
            println!("  write: {}", w.join(", "));
        }
        if let Some(ref d) = fs.deny {
            println!("  deny: {}", d.join(", "));
        }
        println!();
    }

    // [network]
    if let Some(ref net) = config.network {
        println!("[network]");
        println!("  allow: {}", net.allow.unwrap_or(false));
        if let Some(ref hosts) = net.allow_hosts {
            println!("  allowed hosts: {}", hosts.join(", "));
        }
        println!();
    }

    // [resources]
    if let Some(ref res) = config.resources {
        println!("[resources]");
        if let Some(n) = res.max_processes {
            println!("  max_processes: {n}");
        }
        if let Some(mb) = res.max_memory_mb {
            println!("  max_memory: {mb} MB");
        }
        if let Some(t) = res.timeout_seconds {
            println!("  timeout: {t}s");
        }
        if let Some(cpu) = res.max_cpu_seconds {
            println!("  max_cpu: {cpu}s");
        }
        if let Some(fs) = res.max_file_size_mb {
            println!("  max_file_size: {fs} MB");
        }
        if let Some(n) = res.max_open_files {
            println!("  max_open_files: {n}");
        }
        if let Some(mb) = res.max_stack_size_mb {
            println!("  max_stack_size: {mb} MB");
        }
        if let Some(n) = res.max_file_locks {
            println!("  max_file_locks: {n}");
        }
        println!(
            "  core_dump: {}",
            if res.core_dump.unwrap_or(false) {
                "allowed"
            } else {
                "disabled"
            }
        );
        if let Some(t) = res.idle_timeout_seconds {
            println!("  idle_timeout: {t}s");
        }
        println!();
    }

    // [permissions] (resolved)
    let perms = config.resolved_permissions();
    println!("[permissions] (resolved)");
    let flags = [
        ("network", perms.network),
        ("dns", perms.dns),
        ("file_read", perms.file_read),
        ("file_write", perms.file_write),
        ("process_spawn", perms.process_spawn),
        ("unix_sockets", perms.unix_sockets),
        ("ipc", perms.ipc),
        ("device_access", perms.device_access),
        ("env_access", perms.env_access),
    ];
    for (name, allowed) in &flags {
        println!("  {name}: {}", if *allowed { "allowed" } else { "DENIED" });
    }
    println!();
}

fn print_rules(prefix: &str, rules: &Option<Vec<RuleConfig>>) {
    let rules = match rules {
        Some(r) => r,
        None => {
            println!("{prefix}: 0 rules");
            return;
        }
    };
    println!(
        "{prefix}: {} rule{}",
        rules.len(),
        if rules.len() == 1 { "" } else { "s" }
    );
    for rule in rules {
        let args_desc = match &rule.args {
            Some(args) => format!("({})", args.join(", ")),
            None => "(any args)".to_string(),
        };
        let msg_desc = match &rule.message {
            Some(msg) => format!("  \"{msg}\""),
            None => String::new(),
        };
        println!("    - {} {}{}", rule.command, args_desc, msg_desc);
    }
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

fn main() {
    let cli = Cli::parse();

    let log_level = if cli.verbose {
        "debug"
    } else if cli.quiet {
        "error"
    } else {
        "info"
    };

    tracing_subscriber::fmt()
        .with_env_filter(log_level)
        .with_writer(std::io::stderr)
        .init();

    let dispatch_monitor = start_cli_dispatch_monitor();

    let global_overrides = GlobalCliOverrides {
        on_deny: cli.on_deny,
        recursive: cli.recursive,
        acl_dir: cli.acl_dir,
        config_format: cli.config_format,
        session_dir: cli.session_dir,
    };

    let result = match cli.command {
        Commands::Exec(args) => run_exec(args, cli.config, &global_overrides),
        Commands::Shell(args) => run_shell(args, cli.config, &global_overrides),
        Commands::DryRun(args) => run_dry_run(args, cli.config, &global_overrides),
        Commands::Check(args) => run_check(args),
        Commands::InternalCheck(args) => run_internal_check(args, cli.config, &global_overrides),
    };

    // process::exit skips destructors, so flush dispatch health first.
    drop(dispatch_monitor);
    match result {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("product-os-model-sandbox: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_dispatch_monitor_flushes_before_exit() {
        use std::io::{self, Write};
        use std::sync::{Arc, Mutex};

        struct Writer(Arc<Mutex<Vec<u8>>>);
        impl Write for Writer {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&output);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::ERROR)
            .with_ansi(false)
            .without_time()
            .with_writer(move || Writer(Arc::clone(&writer)))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let monitor = start_cli_dispatch_monitor();
            assert!(
                observed_cli_trace()
                    .0
                    .emit(&product_os_log_trace::Event::new(
                        &events::CONFIG_DISCOVERED,
                        &[]
                    ))
                    .is_err()
            );
            drop(monitor);
        });
        let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert!(text.contains("product_os.log_trace.dispatch.failed"));
        assert!(text.contains("product_os_model_sandbox_cli"));
    }

    static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

    unsafe fn set_env(key: &str, val: &str) {
        unsafe { std::env::set_var(key, val) };
    }

    unsafe fn remove_env(key: &str) {
        unsafe { std::env::remove_var(key) };
    }

    fn empty_perm_denials() -> CliPermDenials {
        CliPermDenials {
            network: false,
            dns: false,
            file_read: false,
            file_write: false,
            process_spawn: false,
            unix_sockets: false,
            ipc: false,
            device_access: false,
            env_access: false,
        }
    }

    fn empty_resource_overrides() -> CliResourceOverrides {
        CliResourceOverrides {
            timeout: None,
            max_memory: None,
            max_cpu: None,
            max_file_size: None,
            max_open_files: None,
            max_stack_size: None,
            no_core_dump: false,
            idle_timeout: None,
        }
    }

    fn empty_global_overrides() -> GlobalCliOverrides {
        GlobalCliOverrides {
            on_deny: None,
            recursive: false,
            acl_dir: Vec::new(),
            config_format: None,
            session_dir: None,
        }
    }

    #[test]
    fn load_merged_config_applies_default_and_inherited_profiles() {
        let _lock = ENV_MUTEX.lock().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let xdg_root = temp.path().join("xdg");
        let profiles_dir = xdg_root.join("product-os-model-sandbox").join("profiles");
        std::fs::create_dir_all(&profiles_dir).unwrap();

        std::fs::write(
            profiles_dir.join("default.toml"),
            r#"
[policy]
default = "deny"
"#,
        )
        .unwrap();
        std::fs::write(
            profiles_dir.join("python-dev.toml"),
            r#"
[permissions]
network = false

[resources]
timeout_seconds = 42
"#,
        )
        .unwrap();

        let config_path = temp.path().join("sandbox.toml");
        std::fs::write(
            &config_path,
            r#"
[sandbox]
inherit = ["python-dev"]
"#,
        )
        .unwrap();

        unsafe { set_env("XDG_CONFIG_HOME", &xdg_root.to_string_lossy()) };

        let config = load_merged_config(
            &Some(config_path),
            &empty_global_overrides(),
            &None,
            &None,
            &None,
            &None,
            false,
            &empty_perm_denials(),
            &empty_resource_overrides(),
        )
        .unwrap();

        assert_eq!(
            config.policy.as_ref().and_then(|p| p.default.as_deref()),
            Some("deny")
        );
        assert_eq!(
            config.permissions.as_ref().and_then(|p| p.network),
            Some(false)
        );
        assert_eq!(
            config.resources.as_ref().and_then(|r| r.timeout_seconds),
            Some(42)
        );

        unsafe { remove_env("XDG_CONFIG_HOME") };
    }

    #[test]
    fn load_merged_config_respects_legacy_env_aliases() {
        let _lock = ENV_MUTEX.lock().unwrap();
        unsafe { set_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT", "33") };

        let config = load_merged_config(
            &None,
            &empty_global_overrides(),
            &None,
            &None,
            &None,
            &None,
            false,
            &empty_perm_denials(),
            &empty_resource_overrides(),
        )
        .unwrap();

        assert_eq!(
            config.resources.as_ref().and_then(|r| r.timeout_seconds),
            Some(33)
        );

        unsafe { remove_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT") };
    }

    #[test]
    fn load_merged_config_prefers_canonical_env_over_legacy_alias() {
        let _lock = ENV_MUTEX.lock().unwrap();
        unsafe {
            set_env("PRODUCT_OS_MODEL_SANDBOX_TIMEOUT", "44");
            set_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT", "33");
        }

        let config = load_merged_config(
            &None,
            &empty_global_overrides(),
            &None,
            &None,
            &None,
            &None,
            false,
            &empty_perm_denials(),
            &empty_resource_overrides(),
        )
        .unwrap();

        assert_eq!(
            config.resources.as_ref().and_then(|r| r.timeout_seconds),
            Some(44)
        );

        unsafe {
            remove_env("PRODUCT_OS_MODEL_SANDBOX_TIMEOUT");
            remove_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT");
        }
    }
}
