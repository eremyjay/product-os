use crate::action::{Action, ActionMemory};
use crate::request::Request;
use crate::response::ResponseContent;
use async_trait::async_trait;
use product_os_request::Method;
use product_os_routing::{BeforeResult, RequestData};
use product_os_server::{HeaderMap, StatusCode};
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt::{Display, Formatter};
use std::ops::Range;
use std::time::Instant;

pub mod actor_script;
pub mod actors;
pub mod default_actor;
pub mod multi_step_actor;
pub mod one_time_actor;
pub mod persist_actor;

#[async_trait]
pub trait Actor: Send + Sync {
    async fn init(&mut self);
    async fn check_response_content_valid(
        &self,
        request: &Request,
        response_content: &mut ResponseContent,
    ) -> Result<(), ProductOSError>;
    async fn act_on_response_content(
        &self,
        response_content: &mut ResponseContent,
        memory: &mut ActionMemory,
        input_action: &Option<Action>,
    ) -> Result<Option<Action>, ProductOSError>;
    async fn act_on_http_request(
        &self,
        uri: &mut String,
        method: &mut Method,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
    ) -> Result<(), ProductOSError>;
    async fn act_on_http_response(
        &self,
        status: &mut StatusCode,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
        request_data: &RequestData,
    ) -> Result<(), ProductOSError>;
    async fn act_on_http_and_bypass(
        &self,
        uri: &mut String,
        method: &mut Method,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
    ) -> Result<Option<BeforeResult>, ProductOSError>;

    async fn get_kind(&self) -> uuid::Uuid;

    fn get_identifier(&self) -> String;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BehaviourKind {
    Human,
    Robot,
}

impl Display for BehaviourKind {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        let value = format!("{:?}", self).to_lowercase();
        write!(f, "{}", value)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Behaviour {
    pub kind: BehaviourKind,
    pub typing_range: Range<usize>,
    pub waiting_range: Range<usize>,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            kind: BehaviourKind::Human,
            typing_range: Default::default(),
            waiting_range: Default::default(),
        }
    }
}

impl Behaviour {
    /// Generate a human-like delay with optional natural variation.
    ///
    /// If `use_gaussian_noise` is true, adds small gaussian noise variations
    /// to make timing patterns less predictable and more human-like.
    pub fn generate_delay(&self, use_gaussian_noise: bool) -> std::time::Duration {
        use product_os_random::{RandomGenerator, Rng, RNG};

        let base_ms = if self.waiting_range.is_empty() {
            500
        } else {
            RandomGenerator::get_random_usize_one_time(
                self.waiting_range.start,
                self.waiting_range.end,
                &mut None::<RNG>,
            )
        };

        if use_gaussian_noise {
            // Add gaussian noise for more natural variation
            // Use Box-Muller transform for gaussian distribution
            let mut rng = rand::thread_rng();
            let u1: f64 = rng.gen();
            let u2: f64 = rng.gen();
            let z0 = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();

            // Scale to ~±200ms with ~95% within that range
            let noise = z0 * 100.0;
            let total_ms = (base_ms as f64 + noise).max(0.0) as u64;
            std::time::Duration::from_millis(total_ms)
        } else {
            std::time::Duration::from_millis(base_ms as u64)
        }
    }

    /// Generate delay between keystrokes when typing.
    pub fn generate_typing_delay(&self) -> std::time::Duration {
        use product_os_random::{RandomGenerator, RNG};

        let base_ms = if self.typing_range.is_empty() {
            50
        } else {
            RandomGenerator::get_random_usize_one_time(
                self.typing_range.start,
                self.typing_range.end,
                &mut None::<RNG>,
            )
        };
        std::time::Duration::from_millis(base_ms as u64)
    }
}

/// State tracker for adaptive popup dismissal.
///
/// Tracks which popup selectors have already been dismissed and implements
/// frequency reduction to avoid redundant popup checks after successful dismissals.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct PopupDismissalState {
    /// Set of selectors that have been successfully dismissed
    dismissed_selectors: HashSet<String>,

    /// Counter for the number of popup checks performed
    check_count: usize,

    /// Timestamp of the last popup check
    last_check_time: Option<Instant>,
}

impl Default for PopupDismissalState {
    fn default() -> Self {
        Self::new()
    }
}

#[allow(dead_code)]
impl PopupDismissalState {
    /// Create a new popup dismissal state tracker.
    pub fn new() -> Self {
        Self {
            dismissed_selectors: HashSet::new(),
            check_count: 0,
            last_check_time: None,
        }
    }

    /// Check if a popup check should be performed.
    ///
    /// After successful dismissals, reduces check frequency to avoid overhead.
    /// Returns false if the feature is disabled or if checks should be skipped.
    pub fn should_check(&mut self, enabled: bool) -> bool {
        if !enabled {
            return false;
        }

        self.check_count += 1;
        self.last_check_time = Some(Instant::now());

        // After successful dismissals and 3+ checks, reduce frequency
        // Only check every 3rd time to reduce overhead
        if !self.dismissed_selectors.is_empty() && self.check_count > 3 {
            self.check_count % 3 == 0
        } else {
            true
        }
    }

    /// Mark a selector as successfully dismissed.
    pub fn mark_dismissed(&mut self, selector: String) {
        self.dismissed_selectors.insert(selector);
    }

    /// Check if a selector was previously dismissed.
    pub fn was_dismissed(&self, selector: &str) -> bool {
        self.dismissed_selectors.contains(selector)
    }

    /// Get the number of unique selectors that have been dismissed.
    pub fn dismissed_count(&self) -> usize {
        self.dismissed_selectors.len()
    }

    /// Reset the state tracker (useful for testing or new sessions).
    pub fn reset(&mut self) {
        self.dismissed_selectors.clear();
        self.check_count = 0;
        self.last_check_time = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_popup_dismissal_frequency_reduction() {
        let mut state = PopupDismissalState::new();

        // Initially, should always check
        assert!(state.should_check(true));
        assert!(state.should_check(true));
        assert!(state.should_check(true));

        // Mark one as dismissed
        state.mark_dismissed("selector1".to_string());

        // After 3 checks with dismissals, should reduce frequency
        let mut check_results = Vec::new();
        for _ in 0..10 {
            check_results.push(state.should_check(true));
        }

        // Should skip some checks (not all should be true)
        let check_count = check_results.iter().filter(|&&x| x).count();
        assert!(check_count < 10);
        assert!(check_count > 0);
    }

    #[test]
    fn test_popup_dismissal_disabled() {
        let mut state = PopupDismissalState::new();
        assert!(!state.should_check(false));
        assert!(!state.should_check(false));
    }

    #[test]
    fn test_popup_dismissal_tracking() {
        let mut state = PopupDismissalState::new();

        assert!(!state.was_dismissed("selector1"));
        state.mark_dismissed("selector1".to_string());
        assert!(state.was_dismissed("selector1"));
        assert_eq!(state.dismissed_count(), 1);

        state.mark_dismissed("selector2".to_string());
        assert_eq!(state.dismissed_count(), 2);

        state.reset();
        assert_eq!(state.dismissed_count(), 0);
        assert!(!state.was_dismissed("selector1"));
    }

    #[test]
    fn test_behaviour_generate_delay() {
        let behaviour = Behaviour {
            kind: BehaviourKind::Human,
            typing_range: 50..150,
            waiting_range: 500..1500,
        };

        // Test without gaussian noise
        let delay = behaviour.generate_delay(false);
        assert!(delay.as_millis() >= 500);
        assert!(delay.as_millis() <= 1500);

        // Test with gaussian noise - should still be reasonable
        let delay_with_noise = behaviour.generate_delay(true);
        // Allow for wider range due to gaussian noise
        assert!(delay_with_noise.as_millis() < 10000);
    }

    #[test]
    fn test_behaviour_generate_typing_delay() {
        let behaviour = Behaviour {
            kind: BehaviourKind::Human,
            typing_range: 50..150,
            waiting_range: 500..1500,
        };

        let delay = behaviour.generate_typing_delay();
        assert!(delay.as_millis() >= 50);
        assert!(delay.as_millis() <= 150);
    }
}
