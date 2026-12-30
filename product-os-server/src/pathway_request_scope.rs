//! Request-future cancellation scope for Pathway service dispatch.

use product_os_router::pathway::{CancellationToken, RequestContext};

pub(crate) struct RequestScope {
    context: RequestContext,
}

impl RequestScope {
    pub(crate) fn new() -> Self {
        Self {
            context: RequestContext::new().with_cancellation(CancellationToken::new()),
        }
    }

    pub(crate) fn context(&self) -> &RequestContext {
        &self.context
    }
}

impl Drop for RequestScope {
    fn drop(&mut self) {
        if let Some(token) = self.context.cancellation() {
            token.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_are_independent_and_cancel_on_drop() {
        let first = RequestScope::new();
        let second = RequestScope::new();
        let first_token = first.context().cancellation().unwrap().clone();
        let second_token = second.context().cancellation().unwrap().clone();
        drop(first);
        assert!(first_token.is_cancelled());
        assert!(!second_token.is_cancelled());
        drop(second);
        assert!(second_token.is_cancelled());
    }
}
