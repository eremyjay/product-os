//! CSP relaxation so MITM-injected automation scripts are not blocked on strict sites.

use product_os_request::HeaderMap;
use regex::Regex;

const CONNECT_DIRECTIVES: &[&str] = &["connect-src"];

const SCRIPT_DIRECTIVES: &[&str] = &["script-src", "script-src-elem", "script-src-attr"];

const WORKER_DIRECTIVES: &[&str] = &["worker-src", "child-src"];

/// SharedWorker automation transport mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutomationWorkerMode {
    Off,
    Fallback,
    Always,
}

/// Parse `automation_worker_mode` config (`off`, `fallback`, `always`).
pub fn parse_automation_worker_mode(value: Option<&str>) -> AutomationWorkerMode {
    match value.map(|s| s.trim().to_ascii_lowercase()) {
        Some(s) if s == "fallback" => AutomationWorkerMode::Fallback,
        Some(s) if s == "always" => AutomationWorkerMode::Always,
        _ => AutomationWorkerMode::Off,
    }
}

/// Whether automation script injection should relax CSP on this response.
pub fn should_relax_csp_for_automation(
    stealth_csp_relaxation: bool,
    automation_csp_relaxation: bool,
    scripts_enabled: bool,
) -> bool {
    stealth_csp_relaxation || automation_csp_relaxation || scripts_enabled
}

/// Whether to inline automation scripts instead of external `<script src>` tags.
pub fn should_inline_automation_scripts(
    automation_inline_scripts: Option<bool>,
    scripts_enabled: bool,
) -> bool {
    if !scripts_enabled {
        return false;
    }
    automation_inline_scripts.unwrap_or(true)
}

/// Strip report-only CSP and relax enforce policy so injected scripts can run.
#[allow(dead_code)]
pub fn apply_automation_csp_relaxation(headers: &mut HeaderMap, nonce: &str) {
    apply_automation_csp_relaxation_with_workers(headers, nonce, false);
}

/// Relax CSP for automation scripts and optionally SharedWorker bootstrap.
pub fn apply_automation_csp_relaxation_with_workers(
    headers: &mut HeaderMap,
    nonce: &str,
    relax_workers: bool,
) {
    apply_automation_csp_relaxation_with_sources(headers, nonce, relax_workers, &[]);
}

/// Relax CSP for automation and explicitly configured page script origins.
pub fn apply_automation_csp_relaxation_with_sources(
    headers: &mut HeaderMap,
    nonce: &str,
    relax_workers: bool,
    script_sources: &[String],
) {
    headers.remove("content-security-policy-report-only");

    let Some(csp) = headers
        .get("content-security-policy")
        .and_then(|v| v.to_str().ok())
    else {
        return;
    };

    let relaxed =
        relax_content_security_policy_with_sources(csp, nonce, relax_workers, script_sources);
    if let Ok(value) = product_os_request::HeaderValue::from_str(&relaxed) {
        headers.insert("content-security-policy", value);
    }
}

/// Relax a CSP header value for automation script injection.
#[allow(dead_code)]
pub fn relax_content_security_policy(csp: &str, nonce: &str) -> String {
    relax_content_security_policy_with_workers(csp, nonce, false)
}

/// Relax a CSP header value for automation script and optional worker injection.
pub fn relax_content_security_policy_with_workers(
    csp: &str,
    nonce: &str,
    relax_workers: bool,
) -> String {
    relax_content_security_policy_with_sources(csp, nonce, relax_workers, &[])
}

/// Relax script directives with caller-provided CSP source expressions.
pub fn relax_content_security_policy_with_sources(
    csp: &str,
    nonce: &str,
    relax_workers: bool,
    script_sources: &[String],
) -> String {
    let report_uri_re = Regex::new(r"(?i)report-uri\s+[^;]+;?").unwrap();
    let report_to_re = Regex::new(r"(?i)report-to\s+[^;]+;?").unwrap();

    let mut stripped = report_uri_re.replace_all(csp, "").to_string();
    stripped = report_to_re.replace_all(&stripped, "").to_string();

    stripped
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        // Trusted Types (`require-trusted-types-for 'script'` / `trusted-types ...`) block the
        // MITM from injecting/modifying <script> elements and break hardened pages such as
        // accounts.google.com sign-in. Drop these directives so automation injection can run.
        .filter(|part| !is_trusted_types_directive(part))
        .map(|part| relax_csp_directive(part, nonce, relax_workers, script_sources))
        .collect::<Vec<_>>()
        .join("; ")
}

/// True for Trusted Types CSP directives that block MITM script injection.
fn is_trusted_types_directive(directive: &str) -> bool {
    let name = directive
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    name == "require-trusted-types-for" || name == "trusted-types"
}

fn relax_csp_directive(
    directive: &str,
    nonce: &str,
    relax_workers: bool,
    script_sources: &[String],
) -> String {
    let mut parts = directive.splitn(2, ' ');
    let Some(name) = parts.next() else {
        return directive.to_string();
    };

    let name_lower = name.to_ascii_lowercase();
    let is_script = SCRIPT_DIRECTIVES.contains(&name_lower.as_str());
    let is_worker = relax_workers && WORKER_DIRECTIVES.contains(&name_lower.as_str());
    let is_connect = CONNECT_DIRECTIVES.contains(&name_lower.as_str());
    if !is_script && !is_worker && !is_connect {
        return directive.to_string();
    }

    let value = parts.next().unwrap_or("").trim();
    let mut tokens: Vec<String> = value
        .split_whitespace()
        .filter(|token| {
            let lower = token.to_ascii_lowercase();
            !lower.contains("strict-dynamic")
        })
        .map(str::to_string)
        .collect();

    ensure_token(&mut tokens, "'self'");
    ensure_token(&mut tokens, "'unsafe-inline'");
    if is_worker {
        ensure_token(&mut tokens, "blob:");
    }
    if is_script {
        ensure_token(&mut tokens, "'unsafe-eval'");
    }
    if is_connect {
        ensure_token(&mut tokens, "wss:");
    }
    if !nonce.is_empty() {
        ensure_token(&mut tokens, &format!("'nonce-{nonce}'"));
    }
    if is_script {
        for source in script_sources.iter().map(String::as_str).filter(|source| {
            !source.is_empty() && !source.chars().any(char::is_whitespace) && !source.contains(';')
        }) {
            ensure_token(&mut tokens, source);
        }
    }

    if tokens.is_empty() {
        format!("{name} 'self' 'unsafe-inline'")
    } else {
        format!("{name} {}", tokens.join(" "))
    }
}

fn ensure_token(tokens: &mut Vec<String>, token: &str) {
    if !tokens.iter().any(|existing| existing == token) {
        tokens.push(token.to_string());
    }
}

/// Map injected helper element id to on-disk script import name.
pub fn helper_id_to_script_name(id: &str) -> Option<&'static str> {
    match id {
        "___product_os_automation_helper" => Some("automation_helpers"),
        "___product_os_proxy_helper" => Some("automation_proxy_handler"),
        "___product_os_iframe_helper" => Some("automation_iframe_handler"),
        "___product_os_event_helper" => Some("event_helper"),
        "___product_os_element_helper" => Some("element_helper"),
        "___product_os_navigator_helper" => Some("navigator_helper"),
        "___product_os_window_helper" => Some("window_helper"),
        "___product_os_shared_worker_helper" => Some("shared_worker_helper"),
        "___product_os_automation_worker_bridge" => Some("automation_worker_bridge"),
        "___product_os_webgl_helper" => Some("webgl_helper"),
        "___product_os_canvas_audio_helper" => Some("canvas_audio_helper"),
        "___product_os_page_snapshot_helper" => Some("page_snapshot"),
        "___product_os_screenshot_helper" => Some("screenshot_helper"),
        _ => None,
    }
}

/// Escape script body for safe inline injection.
pub fn escape_inline_script_body(script: &str) -> String {
    script
        .replace("</script>", "<\\/script>")
        .replace("</SCRIPT>", "<\\/SCRIPT>")
}

/// Google utility endpoints that do not need automation scripts (avoids dependency errors in tiny iframes).
pub fn should_skip_automation_html_injection(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.contains("checkconnection")
        || lower.contains("generate204")
        || lower.contains("/log?")
        || lower.ends_with("/log")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relaxes_strict_dynamic_and_adds_self_and_inline() {
        let input = "script-src 'strict-dynamic' 'nonce-abc123' https://www.gstatic.com";
        let out = relax_content_security_policy(input, "abc123");
        assert!(!out.contains("strict-dynamic"));
        assert!(out.contains("'self'"));
        assert!(out.contains("'unsafe-inline'"));
        assert!(out.contains("'nonce-abc123'"));
    }

    #[test]
    fn relaxes_script_src_elem() {
        let input = "script-src-elem 'nonce-xyz' 'strict-dynamic'";
        let out = relax_content_security_policy(input, "xyz");
        assert!(out.contains("script-src-elem"));
        assert!(!out.contains("strict-dynamic"));
        assert!(out.contains("'nonce-xyz'"));
    }

    #[test]
    fn adds_only_configured_sources_to_script_directives() {
        let sources = vec![
            "https://sentinel.openai.com".to_string(),
            "https://chatgpt.com".to_string(),
            "https://bad.example; connect-src *".to_string(),
        ];
        let out = relax_content_security_policy_with_sources(
            "script-src 'self'; connect-src https://api.example",
            "nonce123",
            false,
            &sources,
        );

        assert!(out.contains("script-src 'self' 'unsafe-inline' 'unsafe-eval' 'nonce-nonce123' https://sentinel.openai.com https://chatgpt.com"));
        assert!(!out.contains("bad.example"));
        assert!(out.contains(
            "connect-src https://api.example 'self' 'unsafe-inline' wss: 'nonce-nonce123'"
        ));
    }

    #[test]
    fn strips_trusted_types_directives() {
        let input = "script-src 'self'; require-trusted-types-for 'script'; trusted-types goog#html default";
        let out = relax_content_security_policy(input, "");
        assert!(!out
            .to_ascii_lowercase()
            .contains("require-trusted-types-for"));
        assert!(!out.to_ascii_lowercase().contains("trusted-types"));
        assert!(out.contains("script-src"));
    }

    #[test]
    fn strips_report_only_directives_from_policy() {
        let input = "script-src 'self'; report-uri https://example.com/csp";
        let out = relax_content_security_policy(input, "");
        assert!(!out.contains("report-uri"));
        assert!(out.contains("script-src"));
    }

    #[test]
    fn relaxes_worker_src_for_shared_worker_bootstrap() {
        let input = "worker-src 'self'; script-src 'self'";
        let out = relax_content_security_policy_with_workers(input, "abc123", true);
        assert!(out.contains("worker-src"));
        assert!(out.contains("blob:"));
        assert!(out.contains("'unsafe-inline'"));
    }

    #[test]
    fn parses_automation_worker_mode() {
        assert_eq!(
            parse_automation_worker_mode(Some("fallback")),
            AutomationWorkerMode::Fallback
        );
        assert_eq!(
            parse_automation_worker_mode(Some("always")),
            AutomationWorkerMode::Always
        );
        assert_eq!(
            parse_automation_worker_mode(None),
            AutomationWorkerMode::Off
        );
    }

    #[test]
    fn helper_id_mapping_covers_minimal_automation_set() {
        assert_eq!(
            helper_id_to_script_name("___product_os_page_snapshot_helper"),
            Some("page_snapshot")
        );
        assert_eq!(
            helper_id_to_script_name("___product_os_iframe_helper"),
            Some("automation_iframe_handler")
        );
    }

    #[test]
    fn skips_google_checkconnection_utility_path() {
        assert!(should_skip_automation_html_injection("/CheckConnection"));
        assert!(should_skip_automation_html_injection("/generate204"));
        assert!(!should_skip_automation_html_injection(
            "/v3/signin/identifier"
        ));
    }
}
