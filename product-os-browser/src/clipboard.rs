//! Host text clipboard access with an in-memory fallback for automation sessions.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::ResponseContent;
use crate::{Behaviour, ProductOSError, SearchKind};

/// Backend that supplied or accepted clipboard text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardSource {
    Native,
    Session,
}

/// Text read from a clipboard along with the backend that supplied it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardText {
    pub text: String,
    pub source: ClipboardSource,
}

/// Stable description of an injected-page element used by clipboard helpers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardElementTarget {
    pub selector: String,
    pub which: i8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// How text is applied to an editable target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardPasteMode {
    #[default]
    Insert,
    Replace,
}

/// Cross-platform host clipboard with a caller-owned session fallback.
///
/// The native desktop clipboard is always preferred. The session value is retained on every
/// successful write so a later native clipboard failure can still complete an automation flow.
#[derive(Clone, Debug, Default)]
pub struct Clipboard {
    session_text: Arc<Mutex<Option<String>>>,
}

impl Clipboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_text(&self) -> Result<ClipboardText, ProductOSError> {
        match native_read() {
            Ok(text) => Ok(ClipboardText {
                text,
                source: ClipboardSource::Native,
            }),
            Err(native_error) => self
                .session_text
                .lock()
                .clone()
                .map(|text| ClipboardText {
                    text,
                    source: ClipboardSource::Session,
                })
                .ok_or_else(|| {
                    ProductOSError::GenericError(format!(
                "native clipboard unavailable and this session has no fallback text: {native_error}"
            ))
                }),
        }
    }

    pub fn write_text(&self, text: impl Into<String>) -> Result<ClipboardSource, ProductOSError> {
        let text = text.into();
        // Preserve a session fallback even when the host write succeeds.
        *self.session_text.lock() = Some(text.clone());
        match native_write(text) {
            Ok(()) => Ok(ClipboardSource::Native),
            Err(_) => Ok(ClipboardSource::Session),
        }
    }

    pub fn session_text(&self) -> Option<String> {
        self.session_text.lock().clone()
    }
}

impl ResponseContent {
    /// Copy text represented by an observed element into this clipboard.
    pub async fn copy_element_to_clipboard(
        &self,
        clipboard: &Clipboard,
        target: ClipboardElementTarget,
    ) -> Result<ClipboardSource, ProductOSError> {
        let text = self
            .execute_script_for_result(
                clipboard_helper_script("___pos_clipboard_element_text", &target)?,
                vec![],
            )
            .await?
            .as_str()
            .ok_or_else(|| {
                ProductOSError::GenericError("clipboard source is not a text element".into())
            })?
            .to_string();
        clipboard.write_text(text)
    }

    /// Read clipboard text and apply it through the standard type transport.
    ///
    /// This deliberately does not synthesize a `paste` event or mutate the DOM before typing:
    /// controlled editors can reject an injected paste while accepting their normal input path.
    pub async fn paste_clipboard_into_element(
        &self,
        clipboard: &Clipboard,
        target: ClipboardElementTarget,
        mode: ClipboardPasteMode,
    ) -> Result<ClipboardSource, ProductOSError> {
        let ClipboardText { text, source } = clipboard.read_text()?;
        let search = match target.target.as_deref() {
            Some(frame) if !frame.is_empty() => format!("{frame}%%{}", target.selector),
            _ => target.selector,
        };
        self.type_text_with_clear(
            search,
            SearchKind::CSS,
            target.which,
            text,
            mode == ClipboardPasteMode::Replace,
            Behaviour::default(),
        )
        .await?;
        Ok(source)
    }
}

fn clipboard_helper_script<T: Serialize>(
    name: &str,
    payload: &T,
) -> Result<String, ProductOSError> {
    let payload =
        serde_json::to_string(payload).map_err(|e| ProductOSError::GenericError(e.to_string()))?;
    Ok(format!(
        "(function(){{if(typeof {name} !== 'function'){{throw new Error('missing injected helper: {name}');}}return {name}({payload});}})()"
    ))
}

fn native_read() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    return run_clipboard_command("pbpaste", &[], None);
    #[cfg(target_os = "windows")]
    return run_clipboard_command(
        "powershell",
        &["-NoProfile", "-Command", "Get-Clipboard -Raw"],
        None,
    );
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if let Ok(text) = run_clipboard_command("wl-paste", &["--no-newline"], None) {
                return Ok(text);
            }
        }
        return run_clipboard_command("xclip", &["-selection", "clipboard", "-o"], None);
    }
    #[allow(unreachable_code)]
    Err("native clipboard is unsupported on this host".into())
}

fn native_write(text: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    return run_clipboard_command("pbcopy", &[], Some(text)).map(|_| ());
    #[cfg(target_os = "windows")]
    return run_clipboard_command(
        "powershell",
        &[
            "-NoProfile",
            "-Command",
            "Set-Clipboard -Value ([Console]::In.ReadToEnd())",
        ],
        Some(text),
    )
    .map(|_| ());
    #[cfg(target_os = "linux")]
    {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            if run_clipboard_command("wl-copy", &[], Some(text.clone())).is_ok() {
                return Ok(());
            }
        }
        return run_clipboard_command("xclip", &["-selection", "clipboard", "-i"], Some(text))
            .map(|_| ());
    }
    #[allow(unreachable_code)]
    Err("native clipboard is unsupported on this host".into())
}

fn run_clipboard_command(
    command: &str,
    args: &[&str],
    input: Option<String>,
) -> Result<String, String> {
    let mut child = Command::new(command)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{command} unavailable: {e}"))?;
    if let Some(input) = input {
        child
            .stdin
            .as_mut()
            .ok_or_else(|| format!("{command} has no stdin"))?
            .write_all(input.as_bytes())
            .map_err(|e| format!("failed to write to {command}: {e}"))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|e| format!("failed to run {command}: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{command} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|e| format!("{command} returned non-text clipboard data: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_text_is_available_without_native_clipboard() {
        let clipboard = Clipboard::new();
        *clipboard.session_text.lock() = Some("hello\nworld".into());
        assert_eq!(clipboard.session_text().as_deref(), Some("hello\nworld"));
    }

    #[test]
    fn injected_paste_helper_uses_framework_compatible_event_order() {
        let Some(asset_dir) = std::env::var_os("PRODUCT_OS_BROWSER_ASSET_DIR") else {
            eprintln!("PRODUCT_OS_BROWSER_ASSET_DIR is unset; skipping asset-content assertions");
            return;
        };
        let helper_path = std::path::PathBuf::from(asset_dir)
            .join("scripts/automation_helpers.js");
        let Ok(helper) = std::fs::read_to_string(helper_path) else {
            eprintln!("proprietary automation helper is not present in this source package; skipping asset-content assertions");
            return;
        };
        let paste = helper
            .split("function ___pos_paste_clipboard_text(payload) {")
            .nth(1)
            .expect("clipboard paste helper is present");
        let paste_event = paste.find("ClipboardEvent(\"paste\"").unwrap();
        let before_input = paste.find("InputEvent(\"beforeinput\"").unwrap();
        let input = paste.find("InputEvent(\"input\"").unwrap();
        assert!(paste_event < before_input && before_input < input);
        assert!(paste.contains("nativeSetter.set.call(el, nextValue)"));
        assert!(paste.contains("document.execCommand(\"insertText\", false, text)"));
        assert!(paste.contains("___reconcile_pasted_editable_state(el)"));
        assert!(paste.contains("___pos_editable_paste_target(el)"));
    }
}
