use std::process::Command;

use crate::error::SandboxError;

use super::OsSandbox;

pub struct NoopSandbox;

impl OsSandbox for NoopSandbox {
    fn apply(&self, _command: &mut Command) -> Result<(), SandboxError> {
        Ok(())
    }

    fn name(&self) -> &str {
        "noop"
    }
}
