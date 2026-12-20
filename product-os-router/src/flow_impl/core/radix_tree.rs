//! Segment-based router with method-aware routing.
//!
//! Features:
//! - Segment-based trie with full-string segment matching
//! - Method-aware routing (GET, POST, PUT, DELETE, etc. on same path)
//! - An eight-entry cache populated by mutable lookups
//! - Parameter values collected only along the matching branch

use product_os_http::HeaderValue;
use product_os_request::Method;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::prelude::v1::*;

/// Per-node method map storing one handler per HTTP method.
#[derive(Clone)]
pub struct MethodMap<T> {
    entries: SmallVec<[(Method, T, Vec<String>); 4]>,
    allow: Option<Box<HeaderValue>>,
}

impl<T: Clone> MethodMap<T> {
    fn new() -> Self {
        Self {
            entries: SmallVec::new(),
            allow: None,
        }
    }

    fn insert(&mut self, method: Method, handler: T, parameter_names: Vec<String>) {
        assert!(
            self.entries
                .iter()
                .all(|(_, _, existing_names)| existing_names.as_slice()
                    == parameter_names.as_slice()),
            "conflicting parameter names for the same route pattern"
        );
        assert!(
            self.entries
                .iter()
                .all(|(existing_method, _, _)| *existing_method != method),
            "overlapping method route: handler for {method:?} already exists"
        );
        self.entries.push((method, handler, parameter_names));
        let mut names: Vec<_> = self
            .allowed_methods()
            .into_iter()
            .filter(|method| *method != Method::ANY)
            .map(|method| method.to_http_method().as_str().to_owned())
            .collect();
        names.sort();
        self.allow = Some(Box::new(HeaderValue::from_str(&names.join(", ")).unwrap()));
    }

    fn allowed_methods(&self) -> Vec<Method> {
        let mut methods: Vec<Method> = self
            .entries
            .iter()
            .map(|(method, _, _)| method.clone())
            .collect();
        if methods.contains(&Method::GET) && !methods.contains(&Method::HEAD) {
            methods.push(Method::HEAD);
        }
        methods
    }

    fn get(&self, method: &Method, allow_any: bool) -> Option<(&T, &[String])> {
        self.entries
            .iter()
            .find(|(m, _, _)| m == method)
            .or_else(|| {
                allow_any
                    .then(|| self.entries.iter().find(|(m, _, _)| *m == Method::ANY))
                    .flatten()
            })
            .map(|(_, handler, names)| (handler, names.as_slice()))
    }

    #[allow(dead_code)]
    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Radix tree for fast route matching with method-aware routing.
///
/// Uses a segment-based trie: each node represents one path segment between
/// `/` separators. Static segments are stored in a `FxHashMap<String, Node>`,
/// while parameter (`:`) and wildcard (`*`) segments have dedicated child
/// slots.
///
/// Mutable lookups can populate a bounded eight-entry cache. Shared lookups
/// read existing entries without modifying the cache.
pub struct RadixTree<T> {
    root: Node<T>,
    hot_cache: SmallVec<[(String, Method, T); 8]>,
    #[cfg(feature = "flow_static_index")]
    static_routes: FxHashMap<String, Vec<(Method, T)>>,
}

struct Node<T> {
    /// Exact-match static children keyed by the full segment string.
    static_children: FxHashMap<String, Box<Node<T>>>,
    /// Single parameterized child (`:param`).
    param_child: Option<Box<Node<T>>>,
    /// Single wildcard child (`*rest` / `{*rest}`).
    wildcard_child: Option<Box<Node<T>>>,
    /// Handlers stored per HTTP method at this node.
    handlers: MethodMap<T>,
}

impl<T: Clone> RadixTree<T> {
    /// Create a new empty radix tree
    pub fn new() -> Self {
        Self {
            root: Node::new(),
            hot_cache: SmallVec::new(),
            #[cfg(feature = "flow_static_index")]
            static_routes: FxHashMap::default(),
        }
    }

    /// Insert a route handler for a specific HTTP method
    pub fn insert_with_method(&mut self, path: &str, method: Method, handler: T) {
        self.hot_cache.clear();
        assert!(path.starts_with('/'), "route paths must start with '/'");
        let segments = path_segments(path);
        let parameter_names: Vec<String> = segments
            .iter()
            .filter_map(|segment| route_parameter_name(segment))
            .collect();
        #[cfg(feature = "flow_static_index")]
        let static_entry = parameter_names
            .is_empty()
            .then(|| (method.clone(), handler.clone()));
        self.root
            .insert_segments(&segments, method, handler, &parameter_names);
        #[cfg(feature = "flow_static_index")]
        if let Some(entry) = static_entry {
            self.static_routes
                .entry(path.to_string())
                .or_default()
                .push(entry);
        }
    }

    /// Insert a route handler (defaults to GET)
    pub fn insert(&mut self, path: &str, handler: T) {
        self.insert_with_method(path, Method::GET, handler);
    }

    /// Look up a route for a specific HTTP method, returning handler and params
    pub fn lookup_with_method(
        &mut self,
        path: &str,
        method: &Method,
    ) -> Option<(T, Vec<(String, String)>)> {
        let (handler, params) = self.lookup_with_method_shared(path, method)?;
        if params.is_empty()
            && !self
                .hot_cache
                .iter()
                .any(|(p, m, _)| p == path && m == method)
        {
            if self.hot_cache.len() == 8 {
                self.hot_cache.remove(0);
            }
            self.hot_cache
                .push((path.to_string(), method.clone(), handler.clone()));
        }
        Some((handler, params))
    }

    /// Look up a route without mutating the tree or its cache.
    pub fn lookup_with_method_shared(
        &self,
        path: &str,
        method: &Method,
    ) -> Option<(T, Vec<(String, String)>)> {
        self.resolve(path, method).0
    }

    /// Resolve the path once, returning allowed methods when only the method misses.
    pub(crate) fn resolve(
        &self,
        path: &str,
        method: &Method,
    ) -> (Option<(T, Vec<(String, String)>)>, Option<HeaderValue>) {
        if let Some((_, _, handler)) = self
            .hot_cache
            .iter()
            .find(|(p, m, _)| p == path && m == method)
        {
            return (Some((handler.clone(), vec![])), None);
        }

        #[cfg(feature = "flow_static_index")]
        if let Some(entries) = self.static_routes.get(path) {
            let find = |wanted: &Method| {
                entries
                    .iter()
                    .find(|(method, _)| method == wanted)
                    .map(|(_, handler)| handler)
            };
            let handler = if *method == Method::HEAD {
                find(&Method::HEAD)
                    .or_else(|| find(&Method::GET))
                    .or_else(|| find(&Method::ANY))
            } else {
                find(method).or_else(|| find(&Method::ANY))
            };
            if let Some(handler) = handler {
                return (Some((handler.clone(), vec![])), None);
            }
            // The tree provides the cached Allow header for a method mismatch.
        }

        let Some((node, mut values)) = self.root.lookup_path(path_remainder(path)) else {
            return (None, None);
        };
        let Some((handler, names)) = node.handler_for(method) else {
            return (None, node.handlers.allow.as_deref().cloned());
        };
        values.reverse();
        let params = names.iter().cloned().zip(values).collect();
        (Some((handler.clone(), params)), None)
    }

    /// Methods registered for the best matching path, including implicit HEAD for GET.
    pub fn methods_for_path(&self, path: &str) -> Option<Vec<Method>> {
        let (node, _) = self.root.lookup_path(path_remainder(path))?;
        Some(node.allowed_methods())
    }

    /// Look up a route (defaults to GET)
    pub fn lookup(&mut self, path: &str) -> Option<(T, Vec<(String, String)>)> {
        self.lookup_with_method(path, &Method::GET)
    }
}

impl<T: Clone> Clone for RadixTree<T> {
    fn clone(&self) -> Self {
        Self {
            root: self.root.clone(),
            hot_cache: self.hot_cache.clone(),
            #[cfg(feature = "flow_static_index")]
            static_routes: self.static_routes.clone(),
        }
    }
}

impl<T: Clone> Node<T> {
    fn new() -> Self {
        Self {
            static_children: FxHashMap::default(),
            param_child: None,
            wildcard_child: None,
            handlers: MethodMap::new(),
        }
    }

    fn insert_segments(
        &mut self,
        segments: &[&str],
        method: Method,
        handler: T,
        parameter_names: &[String],
    ) {
        if segments.is_empty() {
            self.handlers
                .insert(method, handler, parameter_names.to_vec());
            return;
        }

        let segment = segments[0];
        let rest = &segments[1..];

        if segment.starts_with('{') && segment.ends_with('}') {
            let inner = &segment[1..segment.len() - 1];
            if let Some(stripped) = inner.strip_prefix('*') {
                assert!(
                    !stripped.is_empty(),
                    "wildcard route parameters need a name"
                );
                assert!(rest.is_empty(), "wildcard route parameters must be final");
                assert!(
                    self.param_child.is_none(),
                    "parameter and wildcard routes at the same position conflict"
                );
                let child = self
                    .wildcard_child
                    .get_or_insert_with(|| Box::new(Node::new()));
                child.insert_segments(rest, method, handler, parameter_names);
            } else {
                assert!(!inner.is_empty(), "route parameters need a name");
                assert!(
                    self.wildcard_child.is_none(),
                    "parameter and wildcard routes at the same position conflict"
                );
                let child = self
                    .param_child
                    .get_or_insert_with(|| Box::new(Node::new()));
                child.insert_segments(rest, method, handler, parameter_names);
            }
        } else if segment.starts_with(':') {
            // Express-style parameter: :id
            assert!(segment.len() > 1, "route parameters need a name");
            assert!(
                self.wildcard_child.is_none(),
                "parameter and wildcard routes at the same position conflict"
            );
            let child = self
                .param_child
                .get_or_insert_with(|| Box::new(Node::new()));
            child.insert_segments(rest, method, handler, parameter_names);
        } else if segment.starts_with('*') {
            // Star wildcard: *path
            assert!(segment.len() > 1, "wildcard route parameters need a name");
            assert!(rest.is_empty(), "wildcard route parameters must be final");
            assert!(
                self.param_child.is_none(),
                "parameter and wildcard routes at the same position conflict"
            );
            let child = self
                .wildcard_child
                .get_or_insert_with(|| Box::new(Node::new()));
            child.insert_segments(rest, method, handler, parameter_names);
        } else {
            // Static segment
            let child = self
                .static_children
                .entry(segment.to_string())
                .or_insert_with(|| Box::new(Node::new()));
            child.insert_segments(rest, method, handler, parameter_names);
        }
    }

    fn handler_for(&self, method: &Method) -> Option<(&T, &[String])> {
        if *method == Method::HEAD {
            self.handlers
                .get(&Method::HEAD, false)
                .or_else(|| self.handlers.get(&Method::GET, false))
                .or_else(|| self.handlers.get(method, true))
        } else {
            self.handlers.get(method, true)
        }
    }

    fn allowed_methods(&self) -> Vec<Method> {
        self.handlers.allowed_methods()
    }

    // Parameter values are collected in reverse order as recursion unwinds.
    fn lookup_path(&self, remaining: Option<&str>) -> Option<(&Self, Vec<String>)> {
        let Some(path) = remaining else {
            return (!self.handlers.is_empty()).then(|| (self, Vec::new()));
        };
        let (segment, rest) = match path.split_once('/') {
            Some((segment, rest)) => (segment, Some(rest)),
            None => (path, None),
        };
        if let Some(child) = self.static_children.get(segment) {
            if let Some(result) = child.lookup_path(rest) {
                return Some(result);
            }
        }
        if !segment.is_empty() {
            if let Some(child) = &self.param_child {
                if let Some((node, mut params)) = child.lookup_path(rest) {
                    params.push(segment.to_string());
                    return Some((node, params));
                }
            }
        }
        if let Some(child) = &self.wildcard_child {
            if !path.is_empty() && !child.handlers.is_empty() {
                return Some((child, vec![path.to_string()]));
            }
        }
        None
    }
}

fn path_remainder(path: &str) -> Option<&str> {
    let path = path.strip_prefix('/').unwrap_or(path);
    (!path.is_empty()).then_some(path)
}

fn path_segments(path: &str) -> Vec<&str> {
    let path = path.strip_prefix('/').unwrap_or(path);
    if path.is_empty() {
        Vec::new()
    } else {
        path.split('/').collect()
    }
}

fn route_parameter_name(segment: &str) -> Option<String> {
    if let Some(inner) = segment
        .strip_prefix('{')
        .and_then(|value| value.strip_suffix('}'))
    {
        return Some(inner.strip_prefix('*').unwrap_or(inner).to_string());
    }
    if let Some(name) = segment.strip_prefix(':') {
        return Some(name.to_string());
    }
    if let Some(name) = segment.strip_prefix('*') {
        return Some(name.to_string());
    }
    None
}

/*
 * Matching is path-first: static children, then parameters, then wildcards.
 * Parameter names are attached to the selected method endpoint rather than
 * trie edges, so sibling routes with a shared dynamic prefix retain their own
 * extractor names.
 */

impl<T: Clone> Clone for Node<T> {
    fn clone(&self) -> Self {
        Self {
            static_children: self
                .static_children
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            param_child: self.param_child.clone(),
            wildcard_child: self.wildcard_child.clone(),
            handlers: self.handlers.clone(),
        }
    }
}

impl<T: Clone> Default for RadixTree<T> {
    fn default() -> Self {
        Self::new()
    }
}
