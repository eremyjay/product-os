pub mod acl;
pub mod config;
pub mod defaults;
pub mod error;
pub mod executor;
pub mod policy;
pub mod prompt;
pub mod state;
pub mod workspace;

pub use config::{
    ConfigFormat, DenyAction, GatewayConfig, GatewayOutputViolation, PermissionsConfig,
    ResolvedPermissions, SandboxConfig, builder::SandboxConfigBuilder,
};

#[cfg(feature = "gateway")]
pub mod gateway;
pub use error::SandboxError;
pub use executor::restrictions::ResolvedRestrictions;
pub use executor::{DryRunResult, ExecutionResult, Sandbox, SandboxShell};
pub use policy::{PolicyEngine, Rule, Verdict};
pub use prompt::{CacheMode, PromptBackend, PromptContext, PromptResponse, Prompter};
pub use state::{AuditCategory, AuditConfig, AuditEntry, SandboxState};
pub use workspace::Workspace;
pub use workspace::session::{SessionDir, SessionDirConfig};
pub mod events;
pub mod logging;

mod process_diagnostics;

mod decision_diagnostics;
