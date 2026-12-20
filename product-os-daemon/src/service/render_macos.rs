//! Generate launchd plist XML (macOS).

use std::fmt::Write as FmtWrite;

use super::spec::ServiceInstallSpec;

fn escape_xml_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

/// LaunchAgent plist XML for the given spec.
pub fn launchd_plist_xml(spec: &ServiceInstallSpec, keep_alive: bool) -> String {
    let label = escape_xml_text(&spec.service_id);
    let mut s = String::new();
    let _ = writeln!(&mut s, r#"<?xml version="1.0" encoding="UTF-8"?>"#);
    let _ = writeln!(
        &mut s,
        r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#
    );
    let _ = writeln!(&mut s, r#"<plist version="1.0">"#);
    let _ = writeln!(&mut s, "<dict>");
    let _ = writeln!(&mut s, "    <key>Label</key>");
    let _ = writeln!(&mut s, "    <string>{}</string>", label);
    let _ = writeln!(&mut s, "    <key>ProgramArguments</key>");
    let _ = writeln!(&mut s, "    <array>");
    let _ = writeln!(
        &mut s,
        "        <string>{}</string>",
        escape_xml_text(spec.program.to_string_lossy().as_ref())
    );
    for a in &spec.run_arguments {
        let _ = writeln!(&mut s, "        <string>{}</string>", escape_xml_text(a));
    }
    let _ = writeln!(&mut s, "    </array>");
    if let Some(wd) = &spec.working_directory {
        let _ = writeln!(&mut s, "    <key>WorkingDirectory</key>");
        let _ = writeln!(
            &mut s,
            "    <string>{}</string>",
            escape_xml_text(wd.to_string_lossy().as_ref())
        );
    }
    if !spec.environment.is_empty() {
        let _ = writeln!(&mut s, "    <key>EnvironmentVariables</key>");
        let _ = writeln!(&mut s, "    <dict>");
        for (k, v) in &spec.environment {
            let _ = writeln!(&mut s, "        <key>{}</key>", escape_xml_text(k));
            let _ = writeln!(&mut s, "        <string>{}</string>", escape_xml_text(v));
        }
        let _ = writeln!(&mut s, "    </dict>");
    }
    let _ = writeln!(&mut s, "    <key>RunAtLoad</key>");
    let _ = writeln!(&mut s, "    <true/>");
    if keep_alive {
        let _ = writeln!(&mut s, "    <key>KeepAlive</key>");
        let _ = writeln!(&mut s, "    <true/>");
    }
    let _ = writeln!(&mut s, "</dict>");
    let _ = writeln!(&mut s, "</plist>");
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::spec::{ServiceInstallSpec, ServiceScope};

    #[test]
    fn golden_launchd_plist_minimal() {
        let spec = ServiceInstallSpec {
            service_id: "com.example.mydaemon".into(),
            display_name: "My Daemon".into(),
            description: None,
            program: "/usr/local/bin/mydaemon".into(),
            run_arguments: vec!["run".into()],
            working_directory: None,
            environment: vec![],
            scope: ServiceScope::User,
        };
        let xml = launchd_plist_xml(&spec, false);
        assert!(xml.contains("<key>Label</key>"));
        assert!(xml.contains("<string>com.example.mydaemon</string>"));
        assert!(xml.contains("/usr/local/bin/mydaemon"));
        assert!(xml.contains("<string>run</string>"));
        assert!(xml.contains("<key>RunAtLoad</key>"));
        assert!(!xml.contains("KeepAlive"));
    }

    #[test]
    fn golden_launchd_plist_keep_alive_and_env() {
        let spec = ServiceInstallSpec {
            service_id: "com.example.mydaemon".into(),
            display_name: "My Daemon".into(),
            description: None,
            program: "/bin/mydaemon".into(),
            run_arguments: vec![],
            working_directory: Some("/tmp/wd".into()),
            environment: vec![("FOO".into(), "bar&baz".into())],
            scope: ServiceScope::User,
        };
        let xml = launchd_plist_xml(&spec, true);
        assert!(xml.contains("<key>KeepAlive</key>"));
        assert!(xml.contains("<key>WorkingDirectory</key>"));
        assert!(xml.contains("/tmp/wd"));
        assert!(xml.contains("bar&amp;baz"));
    }
}
