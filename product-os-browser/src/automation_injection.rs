//! HTML injection placement for MITM automation scripts.

use regex::{Captures, Regex};

/// Where a script tag was (or would be) placed in an HTML document.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomationInjectionPlacement {
    /// Immediately after `<head>` (bootstrap shell and preferred document path).
    Head,
    /// Before the last `</body>`.
    BeforeBodyEnd,
    /// After the opening `<html>` tag when `<head>` is missing.
    AfterHtmlOpen,
    /// Prepended when the document has no recognizable structure.
    DocumentStart,
}

/// True when the response body looks like an HTML document worth injecting into.
pub fn looks_like_html_document(html: &str) -> bool {
    // Only inspect the beginning of the response. JavaScript bundles commonly embed HTML in
    // string literals (for example, an iframe's `srcDoc`). Looking for tags anywhere in the
    // body causes the injected script to be inserted into that string literal and corrupts the
    // bundle.
    let trimmed = html.trim_start_matches('\u{feff}').trim_start();
    let lower = trimmed.to_ascii_lowercase();

    lower.starts_with("<!doctype")
        || starts_with_html_tag(lower.as_str(), "html")
        || starts_with_html_tag(lower.as_str(), "head")
        || starts_with_html_tag(lower.as_str(), "body")
}

fn starts_with_html_tag(contents: &str, tag: &str) -> bool {
    let prefix = format!("<{tag}");
    let Some(next) = contents
        .strip_prefix(prefix.as_str())
        .and_then(|rest| rest.chars().next())
    else {
        return false;
    };

    next == '>' || next == '/' || next.is_ascii_whitespace()
}

/// Inject a script tag using a head-first cascade for early execution on SPAs (OAuth, client-rendered apps).
pub fn inject_automation_script_tag(
    html: &str,
    script_tag: &str,
    bootstrap_page: bool,
) -> (String, AutomationInjectionPlacement) {
    if bootstrap_page {
        return (
            inject_script_into_head(html, script_tag),
            AutomationInjectionPlacement::Head,
        );
    }

    let lower = html.to_ascii_lowercase();
    if lower.contains("<head") {
        return (
            inject_script_into_head(html, script_tag),
            AutomationInjectionPlacement::Head,
        );
    }
    // A document without a head still needs the transport before it can finish loading or
    // trigger a navigation. Inject directly after `<html>` instead of waiting until the final
    // `</body>`; the latter can strand the automation socket on minimal/redirecting documents.
    if lower.contains("<html") {
        return (
            inject_after_html_open(html, script_tag),
            AutomationInjectionPlacement::AfterHtmlOpen,
        );
    }
    if let Some(pos) = lower.rfind("</body>") {
        let mut out = String::with_capacity(html.len() + script_tag.len() + 16);
        out.push_str(&html[..pos]);
        out.push_str(script_tag);
        out.push_str(&html[pos..]);
        return (out, AutomationInjectionPlacement::BeforeBodyEnd);
    }
    (
        format!("{script_tag}{html}"),
        AutomationInjectionPlacement::DocumentStart,
    )
}

pub fn inject_script_into_head(html: &str, script_tag: &str) -> String {
    static HEAD_TAG: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let head_tag =
        HEAD_TAG.get_or_init(|| Regex::new(r"(?i)<head>").expect("valid head tag regex"));
    head_tag
        .replace(html, format!("<head>{script_tag}"))
        .into_owned()
}

fn inject_after_html_open(html: &str, script_tag: &str) -> String {
    static HTML_TAG: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let html_tag =
        HTML_TAG.get_or_init(|| Regex::new(r"(?i)<html[^>]*>").expect("valid html tag regex"));
    html_tag
        .replace_all(html, |caps: &Captures| {
            format!("{}{}", &caps[0], script_tag)
        })
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_injects_into_head() {
        let html = "<html><head></head><body></body></html>";
        let tag = "<script>bootstrap</script>";
        let (out, placement) = inject_automation_script_tag(html, tag, true);
        assert_eq!(placement, AutomationInjectionPlacement::Head);
        assert!(out.contains("<head><script>bootstrap</script>"));
    }

    #[test]
    fn document_prefers_head_over_body() {
        let html = "<html><head></head><body>app</body></html>";
        let tag = "<script>early</script>";
        let (out, placement) = inject_automation_script_tag(html, tag, false);
        assert_eq!(placement, AutomationInjectionPlacement::Head);
        assert!(out.contains("<head><script>early</script>"));
        assert!(!out.contains("app<script>early</script>"));
    }

    #[test]
    fn document_without_head_injects_after_html_open() {
        let html = "<html><body>only-body</body></html>";
        let tag = "<script>body</script>";
        let (out, placement) = inject_automation_script_tag(html, tag, false);
        assert_eq!(placement, AutomationInjectionPlacement::AfterHtmlOpen);
        assert!(out.contains("<html><script>body</script><body>only-body"));
    }

    #[test]
    fn document_falls_back_to_html_open_without_head_or_body() {
        let html = "<html class=\"x\"></html>";
        let tag = "<script>x</script>";
        let (out, placement) = inject_automation_script_tag(html, tag, false);
        assert_eq!(placement, AutomationInjectionPlacement::AfterHtmlOpen);
        assert!(out.contains("<html class=\"x\"><script>x</script></html>"));
    }

    #[test]
    fn document_prepends_when_no_structure() {
        let html = "not-html";
        let tag = "<script>top</script>";
        let (out, placement) = inject_automation_script_tag(html, tag, false);
        assert_eq!(placement, AutomationInjectionPlacement::DocumentStart);
        assert_eq!(out, "<script>top</script>not-html");
    }

    #[test]
    fn detects_html_document_markers() {
        assert!(looks_like_html_document(
            "<!DOCTYPE html><html><head></head><body></body></html>"
        ));
        assert!(looks_like_html_document("\n\t<html lang=\"en\"></html>"));
        assert!(!looks_like_html_document(
            "Redirecting to https://sg.trip.com/?locale=en-sg."
        ));
    }

    #[test]
    fn does_not_treat_html_embedded_in_javascript_as_a_document() {
        let bundle =
            "const frame={srcDoc:'<!DOCTYPE html><html><head></head><body></body></html>'};";
        assert!(!looks_like_html_document(bundle));
    }
}
