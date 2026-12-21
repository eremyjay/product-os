# Product OS Model Sandbox

[![Crates.io](https://img.shields.io/crates/v/product-os-model-sandbox)](https://crates.io/crates/product-os-model-sandbox)
[![Documentation](https://docs.rs/product-os-model-sandbox/badge.svg)](https://docs.rs/product-os-model-sandbox)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-model-sandbox)

Sandboxed CLI and optional gateway for isolated model and tool execution (`product-os-model-sandbox` binary).

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `gateway` | yes | Optional HTTP gateway via `product-os-server` |

**`default` features:** `gateway`

## Installation

```toml
[dependencies]
product-os-model-sandbox = "0.3.2"
```

## Binaries

- `product-os-model-sandbox`. Install with `cargo install product-os-model-sandbox`.

## Documentation

Full API documentation is available at [docs.rs/product-os-model-sandbox](https://docs.rs/product-os-model-sandbox).

## Overview

Model Sandbox runs commands under configurable policies on macOS, Linux, and Windows. It supports command filtering, interactive approval, network access controls, and platform sandboxing.

## Features

- **Policy Engine**: Rule-based command filtering with allow, deny, and prompt verdicts
- **Pattern Matching**: Exact, glob, and regex matching for commands and arguments
- **Interactive Prompting**: User approval for sensitive commands with session caching
- **OS-Level Sandboxing**: Seatbelt on macOS, seccomp-bpf + Landlock on Linux, Job Objects on Windows
- **Configuration Layering**: TOML config files, environment variables, and CLI flags with merge priority
- **Filesystem Restrictions**: Read/write/deny path controls enforced at the OS level
- **Network Controls**: Block or restrict outbound network access per sandbox
- **Software-Enforced ACLs**: Host, IP, and port network ACLs are enforced in the cross-platform sandbox layer even when the OS sandbox cannot express them directly
- **Resource Limits**: Process count, memory, and timeout enforcement
- **Interactive Shell**: Sandboxed shell sessions with command interception via DEBUG traps
- **Config Validation**: Built-in config checker with conflict detection and pretty-printing
- **Model gateway** (Cargo feature `gateway`): An OpenAI-style HTTP reverse proxy with configurable request and response filtering. [Product OS Server](https://github.com/eremyjay/product-os/tree/main/product-os-server) handles inbound HTTP through `ProductOSServer` and `create_http_server`. Upstream calls use `reqwest`.

## Installation examples

Install the CLI binary:

```toml
cargo install product-os-model-sandbox
```

Legacy `product-os-cli-sandbox` config names and environment variables are still accepted as compatibility aliases, but `product-os-model-sandbox` is the canonical current name.

## Quick start

### CLI Usage

```bash
# Run a single command in a sandbox
product-os-model-sandbox exec --allow "ls,cat,grep" --deny "rm,dd" -- ls -la

# Start an interactive sandboxed shell
product-os-model-sandbox shell --config sandbox.toml

# Validate a config file
product-os-model-sandbox check --config sandbox.toml

# Run with inline policy
product-os-model-sandbox exec --default-policy deny --allow "git:*" --prompt "git:push *" -- git push origin main
```

### Library Usage

```rust,no_run
use product_os_model_sandbox::{Sandbox, SandboxConfigBuilder};

fn main() -> Result<(), product_os_model_sandbox::SandboxError> {
    let config = SandboxConfigBuilder::new()
        .default_policy("deny")
        .allow("ls", &[])
        .allow("cat", &["-n"])
        .deny("rm", &["-rf"])
        .prompt("curl", &[])
        .filesystem_read(&["/usr"])
        .filesystem_write(&["/tmp"])
        .enable_os_sandbox(true)
        .timeout(30)
        .max_processes(10)
        .build()?;

    let mut sandbox = Sandbox::new(config)?;
    let result = sandbox.execute("ls", &["-la"])?;

    println!("exit code: {}", result.exit_code);
    println!("{}", result.stdout);

    Ok(())
}
```

## Configuration

```toml
[sandbox]
name = "my-sandbox"
os_sandbox = true

[policy]
default = "deny"

[[policy.allow]]
command = "ls"

[[policy.allow]]
command = "cat"

[[policy.deny]]
command = "rm"
args = ["-rf", "/"]

[[policy.prompt]]
command = "curl"
message = "curl wants to access the network"

[filesystem]
read = ["/usr", "/etc", "."]
write = ["/tmp", "./output"]
deny = ["/etc/shadow", "/etc/passwd"]

[network]
allow = false
# allow_hosts = ["api.example.com", "registry.npmjs.org"]
# hosts.allow = ["*.trusted.internal"]
# ip_addresses.deny = ["10.0.0.0/8"]
# tcp_ports.deny = [{ single = 22 }]
# udp_ports.deny = [{ single = 53 }]

[resources]
max_processes = 10
max_memory_mb = 512
timeout_seconds = 30
```

### Config File Discovery

Configuration is loaded from the first file found:

1. Path passed via `--config` flag
2. `./product-os-model-sandbox.toml` in the current directory
3. `$XDG_CONFIG_HOME/product-os-model-sandbox/config.toml` (or `~/.config/product-os-model-sandbox/config.toml`)
4. Legacy compatibility aliases under `product-os-cli-sandbox`

### Environment Variables

Override config values with `PRODUCT_OS_MODEL_SANDBOX_*` environment variables. Legacy `PRODUCT_OS_CLI_SANDBOX_*` aliases are also accepted:

| Variable | Description |
|---|---|
| `PRODUCT_OS_MODEL_SANDBOX_DEFAULT_POLICY` | Default policy: `allow`, `deny`, or `prompt` |
| `PRODUCT_OS_MODEL_SANDBOX_ALLOW` | Comma-separated allow commands |
| `PRODUCT_OS_MODEL_SANDBOX_DENY` | Comma-separated deny commands |
| `PRODUCT_OS_MODEL_SANDBOX_TIMEOUT` | Timeout in seconds |
| `PRODUCT_OS_MODEL_SANDBOX_OS_SANDBOX` | Enable/disable OS sandbox: `true` or `false` |

When both canonical and legacy variables are set, the canonical `PRODUCT_OS_MODEL_SANDBOX_*` value wins.

### Config Priority

Settings are merged in this order (highest priority wins):

1. **CLI flags** (highest)
2. **Environment variables**
3. **Config file** (lowest)

## Platform support

| Platform | Process-Level Policy | OS Sandbox | Mechanism |
|---|---|---|---|
| Linux | Yes | Yes | seccomp-bpf, Landlock (kernel 5.13+) |
| macOS | Yes | Yes | Seatbelt / sandbox-exec |
| Windows | Yes | Yes | Job Objects, Restricted Tokens |
| Other | Yes | No | Process-level filtering only |

Per-host, per-IP, and per-port network ACLs are enforced in software on every platform. OS-level sandboxes may still log capability warnings when they cannot enforce the same rule natively.

## Architecture

The library and CLI share command filtering and software access controls. Platform sandboxing adds enforcement where available.

- **Config Engine**: TOML parsing, builder API, environment variables, merge logic
- **Policy Engine**: Rule compilation, pattern matching, verdict evaluation
- **Command Executor**: Process spawning, I/O streaming, timeout enforcement
- **OS Sandbox Layer**: Platform-specific enforcement (seccomp-bpf, Seatbelt, Job Objects)
- **Prompt System**: Interactive approval with configurable caching

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Structured diagnostics

Process events identify the execution mode, last observed stage, elapsed time
and typed I/O cause when available. Cancellation and timeout events describe
the helper's outcome. They do not confirm that all descendants stopped.

After a setup or stdin-write failure, the helper attempts to terminate and reap
the child. If group termination fails, it attempts to terminate the direct child.
Output readers can remain active while inherited pipes are open.

Policy events distinguish rule, alias and ACL decisions, including prompts.
They exclude paths, hostnames, arguments and raw rules. Cached approval does
not establish that a new prompt occurred or that the OS enforced a restriction.
Network checks do not resolve DNS names to enforce IP rules.

Timeout events can include the number of stdout and stderr bytes observed by
the readers. Output contents are excluded.

## Log Trace policy when embedding the sandbox

The standalone sandbox installs its own policy through
`logging::model_sandbox_log_trace()`. An embedding host can supply a
`LogTrace` to the sandbox constructors. Route sandbox event codes through
`product_os_model_sandbox::logging::policy_for` in that host's policy
resolver. This includes gateway stream completion, failure and interruption
fields, which the shared server resolver does not currently map.

```rust,ignore
use product_os_log_trace::tracing::{EventPolicy, TracingEventHook};
use product_os_log_trace::LogTrace;

fn host_policy(code: &str) -> Option<EventPolicy> {
    if code.starts_with("product_os.model_sandbox.") {
        return product_os_model_sandbox::logging::policy_for(code);
    }
    product_os_log_trace::tracing::product_os_server_default_policy(code)
}

let trace = LogTrace::new(TracingEventHook::new("my_host", host_policy));
```

Hosts can apply their own reviewed severity and field selection for other
domains. Pass the resulting hook through the sandbox's
`new_with_log_trace` or `new_with_prompter_and_log_trace` constructor.
