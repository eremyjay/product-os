use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use dialoguer::Select;

use crate::error::{Result, SandboxError};
use crate::state::AuditCategory;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheMode {
    NoCache,
    CacheByCommand,
    CacheByFullCommand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptResponse {
    Deny,
    AllowOnce,
    AllowSession,
    AllowGlobal,
}

#[derive(Debug, Clone)]
pub struct PromptContext {
    pub category: AuditCategory,
    pub target: String,
    pub message: String,
    pub rule_source: String,
}

/// Trait abstracting the actual user-facing prompt so tests can supply a mock.
pub trait PromptBackend: Send + Sync {
    fn confirm(&self, prompt_text: &str) -> Result<bool>;
    fn prompt_access(&self, context: &PromptContext) -> Result<PromptResponse>;
}

struct DialoguerBackend;

impl PromptBackend for DialoguerBackend {
    fn confirm(&self, prompt_text: &str) -> Result<bool> {
        let selection = Select::new()
            .with_prompt(prompt_text)
            .items(&["Deny", "Allow"])
            .default(0)
            .interact()
            .map_err(|e| SandboxError::Io(std::io::Error::other(e)))?;
        Ok(selection == 1)
    }

    fn prompt_access(&self, context: &PromptContext) -> Result<PromptResponse> {
        let prompt_text = format!(
            "[sandbox] {}\n  Category: {:?}\n  Target: {}\n  Source: {}",
            context.message, context.category, context.target, context.rule_source
        );
        let items = &[
            "Deny",
            "Allow Once",
            "Allow This Session",
            "Allow For This Process",
        ];
        let selection = Select::new()
            .with_prompt(&prompt_text)
            .items(items)
            .default(0)
            .interact()
            .map_err(|e| SandboxError::Io(std::io::Error::other(e)))?;
        Ok(match selection {
            0 => PromptResponse::Deny,
            1 => PromptResponse::AllowOnce,
            2 => PromptResponse::AllowSession,
            3 => PromptResponse::AllowGlobal,
            _ => PromptResponse::Deny,
        })
    }
}

pub struct Prompter {
    cache: HashMap<String, bool>,
    session_allows: HashMap<String, PromptResponse>,
    cache_mode: CacheMode,
    backend: Box<dyn PromptBackend>,
    session_namespace: Option<String>,
}

fn global_prompt_cache() -> &'static Mutex<HashMap<String, bool>> {
    static GLOBAL: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    GLOBAL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn global_access_cache() -> &'static Mutex<HashMap<String, PromptResponse>> {
    static GLOBAL: OnceLock<Mutex<HashMap<String, PromptResponse>>> = OnceLock::new();
    GLOBAL.get_or_init(|| Mutex::new(HashMap::new()))
}

fn namespaced_key(namespace: Option<&str>, key: &str) -> Option<String> {
    namespace.map(|ns| format!("{ns}|{key}"))
}

impl Prompter {
    pub fn new(cache_mode: CacheMode) -> Self {
        Prompter {
            cache: HashMap::new(),
            session_allows: HashMap::new(),
            cache_mode,
            backend: Box::new(DialoguerBackend),
            session_namespace: None,
        }
    }

    pub fn new_with_backend(cache_mode: CacheMode, backend: Box<dyn PromptBackend>) -> Self {
        Prompter {
            cache: HashMap::new(),
            session_allows: HashMap::new(),
            cache_mode,
            backend,
            session_namespace: None,
        }
    }

    pub fn new_for_session(cache_mode: CacheMode, session_namespace: impl Into<String>) -> Self {
        let mut p = Self::new(cache_mode);
        p.session_namespace = Some(session_namespace.into());
        p
    }

    pub fn new_with_backend_for_session(
        cache_mode: CacheMode,
        backend: Box<dyn PromptBackend>,
        session_namespace: impl Into<String>,
    ) -> Self {
        let mut p = Self::new_with_backend(cache_mode, backend);
        p.session_namespace = Some(session_namespace.into());
        p
    }

    /// Cache-key strategy this prompter uses for repeat prompts.
    pub fn cache_mode(&self) -> &CacheMode {
        &self.cache_mode
    }

    /// Returns `true` if the user allows the command, `false` if denied.
    /// Checks cache first based on `cache_mode`.
    pub fn prompt(&mut self, command: &str, args: &[&str], message: &str) -> Result<bool> {
        let cache_key = match self.cache_mode {
            CacheMode::NoCache => None,
            CacheMode::CacheByCommand => Some(command.to_string()),
            CacheMode::CacheByFullCommand => {
                if args.is_empty() {
                    Some(command.to_string())
                } else {
                    Some(format!("{} {}", command, args.join(" ")))
                }
            }
        };

        if let Some(ref key) = cache_key {
            if let Some(&cached) = self.cache.get(key) {
                return Ok(cached);
            }
            if let Some(global_key) = namespaced_key(self.session_namespace.as_deref(), key)
                && let Some(cached) = global_prompt_cache()
                    .lock()
                    .ok()
                    .and_then(|m| m.get(&global_key).copied())
            {
                self.cache.insert(key.clone(), cached);
                return Ok(cached);
            }
        }

        let full_command = if args.is_empty() {
            command.to_string()
        } else {
            format!("{} {}", command, args.join(" "))
        };

        let prompt_text = format!("[sandbox] {message}\n  Command: {full_command}\n  Allow?");

        let allowed = self.backend.confirm(&prompt_text)?;

        if let Some(key) = cache_key {
            if let Some(global_key) = namespaced_key(self.session_namespace.as_deref(), &key)
                && let Ok(mut m) = global_prompt_cache().lock()
            {
                m.insert(global_key, allowed);
            }
            self.cache.insert(key, allowed);
        }

        Ok(allowed)
    }

    pub fn prompt_access(&mut self, context: &PromptContext) -> Result<PromptResponse> {
        let key = format!("{:?}:{}", context.category, context.target);

        if let Some(&cached) = self.session_allows.get(&key)
            && (cached == PromptResponse::AllowSession || cached == PromptResponse::AllowGlobal)
        {
            return Ok(PromptResponse::AllowOnce);
        }
        if let Some(global_key) = namespaced_key(self.session_namespace.as_deref(), &key)
            && let Some(cached) = global_access_cache()
                .lock()
                .ok()
                .and_then(|m| m.get(&global_key).copied())
            && (cached == PromptResponse::AllowSession || cached == PromptResponse::AllowGlobal)
        {
            self.session_allows.insert(key.clone(), cached);
            return Ok(PromptResponse::AllowOnce);
        }

        let response = self.backend.prompt_access(context)?;

        match response {
            PromptResponse::AllowSession | PromptResponse::AllowGlobal => {
                if let Some(global_key) = namespaced_key(self.session_namespace.as_deref(), &key)
                    && let Ok(mut m) = global_access_cache().lock()
                {
                    m.insert(global_key, response);
                }
                self.session_allows.insert(key, response);
            }
            _ => {}
        }

        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    struct MockBackend {
        response: bool,
        access_response: PromptResponse,
        calls: Arc<AtomicUsize>,
    }

    impl MockBackend {
        fn new(response: bool) -> Self {
            MockBackend {
                response,
                access_response: if response {
                    PromptResponse::AllowOnce
                } else {
                    PromptResponse::Deny
                },
                calls: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl PromptBackend for MockBackend {
        fn confirm(&self, _prompt_text: &str) -> Result<bool> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.response)
        }

        fn prompt_access(&self, _context: &PromptContext) -> Result<PromptResponse> {
            Ok(self.access_response)
        }
    }

    #[test]
    fn no_cache_always_prompts() {
        let mut prompter =
            Prompter::new_with_backend(CacheMode::NoCache, Box::new(MockBackend::new(true)));

        let result1 = prompter.prompt("rm", &["-rf"], "dangerous").unwrap();
        let result2 = prompter.prompt("rm", &["-rf"], "dangerous").unwrap();

        assert!(result1);
        assert!(result2);
        assert!(
            prompter.cache.is_empty(),
            "NoCache should never populate cache"
        );
    }

    #[test]
    fn cache_by_command_ignores_args() {
        let mut prompter =
            Prompter::new_with_backend(CacheMode::CacheByCommand, Box::new(MockBackend::new(true)));

        let r1 = prompter.prompt("git", &["push"], "git op").unwrap();
        assert!(r1);
        assert_eq!(prompter.cache.len(), 1);
        assert!(prompter.cache.contains_key("git"));

        // Different args, same command — should hit cache
        let r2 = prompter.prompt("git", &["pull"], "git op").unwrap();
        assert!(r2);
        // Still only 1 cache entry
        assert_eq!(prompter.cache.len(), 1);
    }

    #[test]
    fn cache_by_full_command_distinguishes_args() {
        let mut prompter = Prompter::new_with_backend(
            CacheMode::CacheByFullCommand,
            Box::new(MockBackend::new(false)),
        );

        let r1 = prompter.prompt("git", &["push"], "git op").unwrap();
        assert!(!r1);

        // Different args -> different cache key -> different backend call
        // (though same mock response)
        prompter.prompt("git", &["pull"], "git op").unwrap();

        assert_eq!(prompter.cache.len(), 2);
        assert!(prompter.cache.contains_key("git push"));
        assert!(prompter.cache.contains_key("git pull"));
    }

    #[test]
    fn cache_by_full_command_no_args() {
        let mut prompter = Prompter::new_with_backend(
            CacheMode::CacheByFullCommand,
            Box::new(MockBackend::new(true)),
        );

        prompter.prompt("ls", &[], "list").unwrap();
        assert!(prompter.cache.contains_key("ls"));
    }

    #[test]
    fn cached_deny_is_returned() {
        let mut prompter = Prompter::new_with_backend(
            CacheMode::CacheByCommand,
            Box::new(MockBackend::new(false)),
        );

        let r1 = prompter.prompt("rm", &[], "remove").unwrap();
        assert!(!r1);

        // Second call should return cached deny without hitting the backend
        let r2 = prompter.prompt("rm", &["-rf", "/"], "remove").unwrap();
        assert!(!r2);
    }

    #[test]
    fn session_namespace_shares_cache_across_prompter_instances() {
        let b1 = MockBackend::new(true);
        let calls1 = b1.calls.clone();
        let mut p1 = Prompter::new_with_backend_for_session(
            CacheMode::CacheByCommand,
            Box::new(b1),
            "sess-1",
        );
        assert!(p1.prompt("git", &["status"], "ok").unwrap());
        assert_eq!(calls1.load(Ordering::SeqCst), 1);

        let b2 = MockBackend::new(false);
        let calls2 = b2.calls.clone();
        let mut p2 = Prompter::new_with_backend_for_session(
            CacheMode::CacheByCommand,
            Box::new(b2),
            "sess-1",
        );
        // Should hit global session cache from p1 and skip backend call.
        assert!(p2.prompt("git", &["diff"], "ok").unwrap());
        assert_eq!(calls2.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn allow_global_is_reused_across_same_session_namespace() {
        let mut p1 = Prompter::new_with_backend_for_session(
            CacheMode::NoCache,
            Box::new(MockBackend {
                response: true,
                access_response: PromptResponse::AllowGlobal,
                calls: Arc::new(AtomicUsize::new(0)),
            }),
            "sess-global",
        );

        let response = p1
            .prompt_access(&PromptContext {
                category: AuditCategory::NetworkConnect,
                target: "api.example.com".into(),
                message: "network".into(),
                rule_source: "network.hosts".into(),
            })
            .unwrap();
        assert_eq!(response, PromptResponse::AllowGlobal);

        let mut p2 = Prompter::new_with_backend_for_session(
            CacheMode::NoCache,
            Box::new(MockBackend::new(false)),
            "sess-global",
        );

        let replayed = p2
            .prompt_access(&PromptContext {
                category: AuditCategory::NetworkConnect,
                target: "api.example.com".into(),
                message: "network".into(),
                rule_source: "network.hosts".into(),
            })
            .unwrap();
        assert_eq!(replayed, PromptResponse::AllowOnce);
    }
}
