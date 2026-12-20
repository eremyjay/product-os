# Product OS : Model Sandbox

[![Crates.io](https://img.shields.io/crates/v/product-os-model-sandbox)](https://crates.io/crates/product-os-model-sandbox)
[![Documentation](https://docs.rs/product-os-model-sandbox/badge.svg)](https://docs.rs/product-os-model-sandbox)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-model-sandbox)

Sandboxed CLI and optional gateway for isolated model and tool execution (`product-os-model-sandbox` binary).

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `gateway` | yes | Optional HTTP gateway via `product-os-server` |

**`default` features:** `gateway`


## Installation

```toml
[dependencies]
product-os-model-sandbox = "0.3.0"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Binaries

- `product-os-model-sandbox` — run with `cargo run --release --bin product-os-model-sandbox` from `product-os-model-sandbox`

## Documentation

Full API documentation is available at [docs.rs/product-os-model-sandbox](https://docs.rs/product-os-model-sandbox).


## Overview

Product OS : Model Sandbox provides configurable command-line sandboxing with process-level allowlists and OS-level enforcement. It supports macOS, Linux, and Windows, offering layered security through policy-driven command filtering, interactive prompting, software-level ACL checks, and platform-native sandbox mechanisms.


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
- **Model gateway** (Cargo feature `gateway`): OpenAI-style HTTP reverse proxy with configurable request/response filtering. **Inbound HTTP is served by [product-os-server](https://github.com/eremyjay/product-os/tree/main/product-os-server) (`ProductOSServer` + `create_http_server`);** upstream calls use `reqwest`.

## Installation

Install the CLI binary:

```toml
cargo install product-os-model-sandbox
```

Legacy `product-os-cli-sandbox` config names and environment variables are still accepted as compatibility aliases, but `product-os-model-sandbox` is the canonical current name.

## Quick Start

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

## Platform Support

| Platform | Process-Level Policy | OS Sandbox | Mechanism |
|---|---|---|---|
| Linux | Yes | Yes | seccomp-bpf, Landlock (kernel 5.13+) |
| macOS | Yes | Yes | Seatbelt / sandbox-exec |
| Windows | Yes | Yes | Job Objects, Restricted Tokens |
| Other | Yes | No | Process-level filtering only |

Per-host, per-IP, and per-port network ACLs are enforced in software on every platform. OS-level sandboxes may still log capability warnings when they cannot enforce the same rule natively.

## Architecture

The crate is structured as a library with a CLI binary. The layered sandboxing approach uses process-level command filtering and software-level ACL enforcement as the primary cross-platform mechanisms, with OS-level sandboxing as an additional enforcement layer where available.

- **Config Engine**: TOML parsing, builder API, environment variables, merge logic
- **Policy Engine**: Rule compilation, pattern matching, verdict evaluation
- **Command Executor**: Process spawning, I/O streaming, timeout enforcement
- **OS Sandbox Layer**: Platform-specific enforcement (seccomp-bpf, Seatbelt, Job Objects)
- **Prompt System**: Interactive approval with configurable caching

## Testing

```bash
# Run all tests
cargo test --release

# Run with verbose output
cargo test --release -- --nocapture

# Generate documentation
cargo doc --open
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```

### Structured diagnostic detail

Sandbox event contracts require a reason, reviewed explanation, stage and outcome.
Configuration conflict messages preserve the particular static rule conflict;
command-rule rejection and interactive-prompt rejection have separate reasons.
Audit failures preserve the I/O kind when available, with hints about missing
parents, permissions, disk capacity, read-only filesystems and stalled writes.
Execution continues after audit failure, and memory retention remains subject to
its entry limit; a failed disk write may have left partial bytes.

Successful child and shell exits use the existing Info completion events.
Unsuccessful exits use `execution.unsuccessful` and `shell.unsuccessful` at Warn.
Consumers of the previous completion codes must include these new codes to retain
all terminal exit observations. Exit zero does not establish durable effects or
success of each operation performed by the child. Existing execution duration is
retained; command text, output, paths, credentials and raw error strings are not
included in these events.

The legacy `gateway.started` code now explicitly means startup requested, before
client/listener construction. It does not prove binding or readiness. Gateway
proxy failures retain the failed response-processing stage, and its Request
client receives the gateway hook for typed transport detail. Discovery precedes
configuration reading/validation; capability probing precedes enforcement; an
unavailable OS restriction does not imply equivalent software isolation.

Coverage remains incomplete for pre-spawn/setup failures, timeouts, cancellation,
termination signals, alias/ACL denial paths, cleanup, resource enforcement,
streaming/SSE task completion, gateway policy rejection, and production delivery.
Per-operation correlation, optional source/stack diagnostics and platform runtime
validation require further work. These observations do not change isolation,
permission, process-execution or HTTP response behavior.

Process helper errors in buffered, stdin, streaming, explicit wall-timeout and
PTY execution now emit `execution.failed` (Error), or `execution.cancelled`
(Info). Events retain API mode, last observed helper stage, elapsed time, typed
I/O kind and reported wall/idle deadline where available. Public error variants
remain unchanged. `SpawnFailed` is also used by existing
output/wait code, so its explanation does not assume the child never started;
use `stage` to distinguish launch from collection. Cancellation/deadline events
report the helper's outcome, not independently verified descendant cleanup or
rollback. Panic observation, shell failure paths and deeper helper substages
remain separate work.

Post-spawn sandbox setup and stdin-write failures now attempt to terminate and
reap the child before returning the original error. The failure explanation
records the observed cleanup result. Group termination failure falls back to
the direct child when possible, leaving descendant cleanup unconfirmed.
Windows PTY execution uses a target-specific `portable-pty` dependency.

Policy decision diagnostics distinguish rule/alias denial, command prompt outcomes,
ACL denial, ACL prompt overrides and resolver errors. They include the access
category and a reviewed rule-family label, never requested paths, hostnames,
arguments or raw rule contents. Ordinary allows are Debug; denials and unparsed
network targets allowed with incomplete component checks are Warn; prompt errors
are Error. Approval may come from a cache and does not prove a new user interaction,
actual access or OS enforcement. Network checks do not resolve DNS names to enforce
IP rules. Logging these distinctions does not change existing decision behavior.

For buffered and stdin executions with an idle timeout, failure and cancellation
events include the raw stdout and stderr byte counts observed by the reader
threads when the event is emitted. These counts exclude output the readers have
not yet consumed. Output contents are never included in these events.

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

Timeout and cancellation handling retains the direct child while monitoring
output readers. If group termination fails, the helper attempts direct-child
termination and reports the observed cleanup result. Inherited pipes can keep
readers alive after the direct child exits. Their completion is unconfirmed
when an interrupted call returns. Streaming reader failures retain their I/O
kind and observed byte counts.

PTY deadlines emit `execution.pty_timeout` with the deadline, observed output
bytes and cleanup evidence. The PTY API continues to return its existing
timeout result with exit code -1 and the timeout marker. Raw output is excluded
from the event. Windows compilation is checked separately from native runtime
behavior.

The host cancellation flag also applies to streaming and PTY executions.
Cancellation returns `SandboxError::Cancelled` after attempting termination.
PTY output is counted as combined terminal output.
