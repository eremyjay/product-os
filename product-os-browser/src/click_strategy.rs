//! How in-page click actions are dispatched over the automation websocket.

use serde::{Deserialize, Serialize};

/// Strategy for dispatching a click in the browser page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClickStrategy {
    /// `native` then `mouse_sequence` when a step throws or returns false.
    #[default]
    Auto,
    /// `HTMLElement.click()` only.
    Native,
    /// Synthetic `mousedown` / `mouseup` / `click` mouse sequence.
    MouseSequence,
}

impl ClickStrategy {
    pub fn as_wire_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Native => "native",
            Self::MouseSequence => "mouse_sequence",
        }
    }
}
