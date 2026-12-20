//! Optimized radix tree router with method-aware routing and hot caching
//!
//! Features:
//! - Segment-based trie with full-string segment matching
//! - Method-aware routing (GET, POST, PUT, DELETE, etc. on same path)
//! - Hot path caching (last 8 lookups cached inline)
//! - Zero-allocation parameter extraction

use product_os_request::Method;
use rustc_hash::FxHashMap;
use smallvec::SmallVec;
use std::prelude::v1::*;

/// Per-node method map storing one handler per HTTP method.
#[derive(Clone)]
pub struct MethodMap<T> {
    entries: SmallVec<[(Method, T, Vec<String>); 4]>,
}

impl<T: Clone> MethodMap<T> {
    fn new() -> Self {
        Self {
            entries: SmallVec::new(),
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
/// # Hot Cache
///
/// The last 8 `(path, method)` lookups are cached inline using `SmallVec`,
/// giving O(1) retrieval for hot paths without heap allocation.
pub struct RadixTree<T> {
    root: Node<T>,
    hot_cache: SmallVec<[(String, Method, T); 8]>,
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
        self.root
            .insert_segments(&segments, method, handler, &parameter_names);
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
        if let Some((_, _, handler)) = self
            .hot_cache
            .iter()
            .find(|(p, m, _)| p == path && m == method)
        {
            return Some((handler.clone(), vec![]));
        }

        let segments = path_segments(path);
        let (node, values) = self.root.lookup_path(&segments)?;
        let (handler, names) = if *method == Method::HEAD {
            node.handlers
                .get(&Method::HEAD, false)
                .or_else(|| node.handlers.get(&Method::GET, false))
                .or_else(|| node.handlers.get(method, true))
        } else {
            node.handlers.get(method, true)
        }?;
        let params = names.iter().cloned().zip(values).collect();

        Some((handler.clone(), params))
    }

    /// Methods registered for the best matching path, including implicit HEAD for GET.
    pub fn methods_for_path(&self, path: &str) -> Option<Vec<Method>> {
        let segments = path_segments(path);
        let (node, _) = self.root.lookup_path(&segments)?;
        let mut methods: Vec<Method> = node
            .handlers
            .entries
            .iter()
            .map(|(method, _, _)| method.clone())
            .collect();
        if methods.contains(&Method::GET) && !methods.contains(&Method::HEAD) {
            methods.push(Method::HEAD);
        }
        Some(methods)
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

    fn lookup_path<'a>(&'a self, segments: &[&str]) -> Option<(&'a Self, Vec<String>)> {
        if segments.is_empty() {
            return (!self.handlers.is_empty()).then(|| (self, Vec::new()));
        }
        let (segment, rest) = segments.split_first()?;
        if let Some(child) = self.static_children.get(*segment) {
            if let Some(result) = child.lookup_path(rest) {
                return Some(result);
            }
        }
        if !segment.is_empty() {
            if let Some(child) = &self.param_child {
                if let Some((node, mut params)) = child.lookup_path(rest) {
                    params.insert(0, (*segment).to_string());
                    return Some((node, params));
                }
            }
        }
        if let Some(child) = &self.wildcard_child {
            let value = segments.join("/");
            if !value.is_empty() && !child.handlers.is_empty() {
                return Some((child, vec![value]));
            }
        }
        None
    }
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
