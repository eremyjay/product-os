//! Generate systemd unit file contents (Linux).

use std::fmt::Write as FmtWrite;

use super::spec::{ServiceInstallSpec, ServiceScope};

/// Escape a single argument for systemd `ExecStart=` (conservative quoting).
pub fn systemd_escape_arg(arg: &str) -> String {
    let safe = arg
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+:@%".contains(c));
    if safe && !arg.is_empty() {
        return arg.to_string();
    }
    let mut out = String::from('"');
    for c in arg.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '$' => out.push_str("\\$"),
            '`' => out.push_str("\\`"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Build the `ExecStart=` line (program plus arguments).
pub fn systemd_exec_start_line(spec: &ServiceInstallSpec) -> String {
    let mut parts = vec![systemd_escape_arg(spec.program.to_string_lossy().as_ref())];
    for a in &spec.run_arguments {
        parts.push(systemd_escape_arg(a));
    }
    parts.join(" ")
}

/// Full `.service` unit contents for the given spec.
pub fn systemd_unit_content(spec: &ServiceInstallSpec) -> String {
    let mut s = String::new();
    let _ = writeln!(&mut s, "[Unit]");
    let _ = writeln!(
        &mut s,
        "Description={}",
        escape_unit_value(&spec.display_name)
    );
    if let Some(doc) = &spec.description {
        let _ = writeln!(&mut s, "Documentation={}", escape_unit_value(doc));
    }
    let _ = writeln!(&mut s, "After=network.target");
    let _ = writeln!(&mut s);
    let _ = writeln!(&mut s, "[Service]");
    let _ = writeln!(&mut s, "Type=simple");
    let _ = writeln!(&mut s, "ExecStart={}", systemd_exec_start_line(spec));
    if let Some(wd) = &spec.working_directory {
        let _ = writeln!(
            &mut s,
            "WorkingDirectory={}",
            wd.to_string_lossy().replace('\\', "\\\\")
        );
    }
    for (k, v) in &spec.environment {
        let _ = writeln!(
            &mut s,
            "Environment={}={}",
            escape_unit_value(k),
            escape_unit_value(v)
        );
    }
    let _ = writeln!(&mut s, "Restart=on-failure");
    let _ = writeln!(&mut s);
    let _ = writeln!(&mut s, "[Install]");
    let wanted_by = match spec.scope {
        ServiceScope::User => "default.target",
        ServiceScope::System => "multi-user.target",
    };
    let _ = writeln!(&mut s, "WantedBy={}", wanted_by);
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::spec::{ServiceInstallSpec, ServiceScope};

    #[test]
    fn golden_systemd_user_unit() {
        let spec = ServiceInstallSpec {
            service_id: "mydaemon".into(),
            display_name: "My Daemon".into(),
            description: Some("https://example.com/doc".into()),
            program: "/opt/bin/mydaemon".into(),
            run_arguments: vec!["run".into(), "--verbose".into()],
            working_directory: Some("/var/lib/mydaemon".into()),
            environment: vec![("RUST_LOG".into(), "info".into())],
            scope: ServiceScope::User,
        };
        let unit = systemd_unit_content(&spec);
        assert!(unit.contains("Description=My Daemon"));
        assert!(unit.contains("Documentation=https://example.com/doc"));
        assert!(unit.contains("ExecStart=/opt/bin/mydaemon run --verbose"));
        assert!(unit.contains("WorkingDirectory=/var/lib/mydaemon"));
        assert!(unit.contains("Environment=RUST_LOG=info"));
        assert!(unit.contains("WantedBy=default.target"));
        assert!(unit.contains("Restart=on-failure"));
    }

    #[test]
    fn golden_systemd_system_unit() {
        let spec = ServiceInstallSpec {
            service_id: "mydaemon".into(),
            display_name: "My Daemon".into(),
            description: None,
            program: "/opt/bin/mydaemon".into(),
            run_arguments: vec![],
            working_directory: None,
            environment: vec![],
            scope: ServiceScope::System,
        };
        let unit = systemd_unit_content(&spec);
        assert!(unit.contains("WantedBy=multi-user.target"));
        assert!(unit.contains("ExecStart=/opt/bin/mydaemon"));
    }

    #[test]
    fn systemd_escapes_spaces_in_args() {
        let spec = ServiceInstallSpec {
            service_id: "x".into(),
            display_name: "X".into(),
            description: None,
            program: "/opt/with space/bin".into(),
            run_arguments: vec!["a b".into()],
            working_directory: None,
            environment: vec![],
            scope: ServiceScope::User,
        };
        let line = systemd_exec_start_line(&spec);
        assert!(line.contains("\\\"") || line.contains('"'));
    }
}

fn escape_unit_value(v: &str) -> String {
    v.chars()
        .map(|c| match c {
            '\\' => "\\\\".to_string(),
            '"' => "\\\"".to_string(),
            '\n' => "\\n".to_string(),
            c => c.to_string(),
        })
        .collect()
}
