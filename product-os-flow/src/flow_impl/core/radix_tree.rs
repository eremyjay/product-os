//! Segment-based router with method-aware routing.
//!
//! Features:
//! - Segment-based trie with full-string segment matching
//! - Method-aware routing (GET, POST, PUT, DELETE, etc. on same path)
//! - An eight-entry cache populated by mutable lookups
//! - Parameter values collected only along the matching branch

use product_os_http::HeaderValue;
use product_os_request::Method;
use rustc_hash::{FxBuildHasher, FxHashMap};
use smallvec::SmallVec;
use std::hash::BuildHasher;
use std::prelude::v1::*;
use std::sync::Arc;
#[cfg(feature = "compiled-routes")]
mod arena;
#[cfg(feature = "compiled-routes")]
use std::sync::OnceLock;

// Entries are stored in method order. A bit mask gives constant-time lookup
// without reserving a handler slot for every possible method at every node.
const METHODS: [Method; 10] = [
    Method::GET,
    Method::POST,
    Method::PATCH,
    Method::PUT,
    Method::DELETE,
    Method::TRACE,
    Method::HEAD,
    Method::OPTIONS,
    Method::CONNECT,
    Method::ANY,
];

fn method_bit(method: &Method) -> u16 {
    let index = match method {
        Method::GET => 0,
        Method::POST => 1,
        Method::PATCH => 2,
        Method::PUT => 3,
        Method::DELETE => 4,
        Method::TRACE => 5,
        Method::HEAD => 6,
        Method::OPTIONS => 7,
        Method::CONNECT => 8,
        Method::ANY => 9,
    };
    1 << index
}

/// Per-node method map storing one handler per HTTP method.
#[derive(Clone)]
pub struct MethodMap<T> {
    entries: SmallVec<[T; 1]>,
    methods: u16,
    // Four bits per method preserve registration order for Allow queries.
    registration_order: u64,
    parameter_names: Option<Arc<[String]>>,
    allow: Option<Box<HeaderValue>>,
}

impl<T: Clone> MethodMap<T> {
    fn new() -> Self {
        Self {
            entries: SmallVec::new(),
            methods: 0,
            registration_order: 0,
            parameter_names: None,
            allow: None,
        }
    }

    fn insert(&mut self, method: Method, handler: T, parameter_names: &[String]) {
        let bit = method_bit(&method);
        assert_eq!(
            self.methods & bit,
            0,
            "overlapping method route: handler for {method:?} already exists"
        );
        if self.methods == 0 {
            self.parameter_names =
                (!parameter_names.is_empty()).then(|| Arc::from(parameter_names));
        } else {
            assert_eq!(
                self.parameter_names.as_deref().unwrap_or_default(),
                parameter_names,
                "conflicting parameter names for the same route pattern"
            );
        }
        let index = (self.methods & (bit - 1)).count_ones() as usize;
        self.entries.insert(index, handler);
        self.registration_order |=
            u64::from(bit.trailing_zeros()) << (4 * self.methods.count_ones());
        self.methods |= bit;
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
        let mut methods: Vec<_> = (0..self.methods.count_ones())
            .map(|position| {
                METHODS[((self.registration_order >> (4 * position)) & 0xf) as usize].clone()
            })
            .collect();
        if self.methods & method_bit(&Method::GET) != 0
            && self.methods & method_bit(&Method::HEAD) == 0
        {
            methods.push(Method::HEAD);
        }
        methods
    }

    fn get(&self, method: &Method) -> Option<&T> {
        let bit = method_bit(method);
        if self.methods & bit == 0 {
            return None;
        }
        let index = (self.methods & (bit - 1)).count_ones() as usize;
        self.entries.get(index)
    }

    fn handler_for(&self, method: &Method) -> Option<(&T, Option<&Arc<[String]>>)> {
        let handler = if *method == Method::HEAD {
            self.get(&Method::HEAD).or_else(|| self.get(&Method::GET))
        } else {
            self.get(method)
        }
        .or_else(|| self.get(&Method::ANY))?;
        Some((handler, self.parameter_names.as_ref()))
    }
}

/// Radix tree for fast route matching with method-aware routing.
///
/// Uses a segment-based trie: each node represents one path segment between
/// `/` separators. Small static branches use direct comparisons. Wider
/// branches use shared hash maps with bounded update layers. Parameter and
/// wildcard segments have dedicated child slots.
///
/// Mutable lookups can populate a bounded eight-entry cache. Shared lookups
/// read existing entries without modifying the cache.
pub struct RadixTree<T> {
    root: Arc<Node<T>>,
    hot_cache: Vec<(String, Method, T)>,
    #[cfg(feature = "static-index")]
    static_routes: Arc<FxHashMap<String, StaticRoute<T>>>,
    #[cfg(feature = "compiled-routes")]
    arena: OnceLock<Arc<arena::RouteArena<T>>>,
}

#[cfg(feature = "static-index")]
#[derive(Clone)]
struct StaticRoute<T> {
    first: (Method, T),
    additional: Vec<(Method, T)>,
}

#[cfg(feature = "static-index")]
impl<T> StaticRoute<T> {
    fn get(&self, method: &Method) -> Option<&T> {
        if &self.first.0 == method {
            return Some(&self.first.1);
        }
        self.additional
            .iter()
            .find(|(m, _)| m == method)
            .map(|(_, h)| h)
    }
}

struct Node<T> {
    static_children: StaticChildren<T>,
    /// Single parameterized child (`:param`).
    param_child: Option<Arc<Node<T>>>,
    /// Single wildcard child (`*rest` / `{*rest}`).
    wildcard_child: Option<Arc<Node<T>>>,
    /// Handlers stored per HTTP method at this node.
    // Most nodes are intermediate path segments and have no handlers.
    handlers: Option<Arc<MethodMap<T>>>,
}

// Keep small branches contiguous and allocate a hash table only for wide ones.
const SMALL_BRANCH_LIMIT: usize = 8;
type ChildMap<T> = FxHashMap<String, Arc<Node<T>>>;
type StaticChild<T> = (String, Arc<Node<T>>);
type RouteMatch<'s, 'a, T> = (T, Option<&'s Arc<[String]>>, SmallVec<[&'a str; 4]>);
const MAX_MAP_LAYERS: usize = 8;

// Share wide child maps between snapshots. A modified snapshot records only
// changed children. Periodic compaction bounds lookup work across generations.
#[derive(Clone)]
struct PersistentChildren<T> {
    layers: Vec<Arc<ChildMap<T>>>,
}

impl<T: Clone> PersistentChildren<T> {
    fn new(map: ChildMap<T>) -> Self {
        Self {
            layers: vec![Arc::new(map)],
        }
    }

    fn get(&self, name: &str) -> Option<&Arc<Node<T>>> {
        self.layers.iter().rev().find_map(|layer| layer.get(name))
    }

    fn child_mut(&mut self, name: &str) -> &mut Arc<Node<T>> {
        if Arc::get_mut(self.layers.last_mut().unwrap()).is_none() {
            if self.layers.len() == MAX_MAP_LAYERS {
                let mut merged = FxHashMap::default();
                for layer in &self.layers {
                    merged.extend(
                        layer
                            .iter()
                            .map(|(key, child)| (key.clone(), child.clone())),
                    );
                }
                self.layers = vec![Arc::new(merged)];
            } else {
                self.layers.push(Arc::new(FxHashMap::default()));
            }
        }
        let inherited = if self.layers.last().unwrap().contains_key(name) {
            None
        } else {
            self.get(name).cloned()
        };
        let current = Arc::get_mut(self.layers.last_mut().unwrap()).unwrap();
        current
            .entry(name.to_owned())
            .or_insert_with(|| inherited.unwrap_or_else(|| Arc::new(Node::new())))
    }

    #[cfg(feature = "compiled-routes")]
    fn entries(&self) -> Vec<(&str, &Node<T>)> {
        let mut entries = FxHashMap::default();
        for layer in &self.layers {
            for (name, child) in layer.iter() {
                entries.insert(name.as_str(), child.as_ref());
            }
        }
        entries.into_iter().collect()
    }
}

#[derive(Clone)]
enum StaticChildren<T> {
    Empty,
    One(String, Arc<Node<T>>),
    Few(Box<SmallVec<[StaticChild<T>; 4]>>),
    Many(PersistentChildren<T>),
}

impl<T: Clone> StaticChildren<T> {
    #[cfg(not(feature = "compiled-routes"))]
    fn get(&self, segment: &str) -> Option<&Node<T>> {
        match self {
            Self::Empty => None,
            Self::One(name, child) => (name == segment).then_some(child.as_ref()),
            Self::Few(children) => children
                .iter()
                .find(|(name, _)| name == segment)
                .map(|(_, child)| child.as_ref()),
            Self::Many(children) => children.get(segment).map(Arc::as_ref),
        }
    }

    fn get_or_insert(&mut self, segment: &str) -> &mut Node<T> {
        if matches!(self, Self::Empty) {
            *self = Self::One(segment.to_owned(), Arc::new(Node::new()));
        }
        if matches!(self, Self::One(name, _) if name != segment) {
            let Self::One(name, child) = std::mem::replace(self, Self::Empty) else {
                unreachable!()
            };
            let mut children = SmallVec::new();
            children.push((name, child));
            *self = Self::Few(Box::new(children));
        }
        if let Self::Few(children) = self {
            if !children.iter().any(|(name, _)| name == segment) {
                if children.len() == SMALL_BRANCH_LIMIT {
                    let children = std::mem::take(children.as_mut());
                    let mut map = FxHashMap::default();
                    map.extend(children);
                    *self = Self::Many(PersistentChildren::new(map));
                } else {
                    children.push((segment.to_owned(), Arc::new(Node::new())));
                }
            }
        }
        let child = match self {
            Self::One(_, child) => child,
            Self::Few(children) => {
                &mut children
                    .iter_mut()
                    .find(|(name, _)| name == segment)
                    .unwrap()
                    .1
            }
            Self::Many(children) => children.child_mut(segment),
            Self::Empty => unreachable!(),
        };
        Arc::make_mut(child)
    }

    #[cfg(feature = "compiled-routes")]
    fn entries(&self) -> Vec<(&str, &Node<T>)> {
        match self {
            Self::Empty => Vec::new(),
            Self::One(name, child) => vec![(name, child.as_ref())],
            Self::Few(children) => children
                .iter()
                .map(|(name, child)| (name.as_str(), child.as_ref()))
                .collect(),
            Self::Many(children) => children.entries(),
        }
    }
}

impl<T: Clone> RadixTree<T> {
    /// Create a new empty radix tree
    pub fn new() -> Self {
        Self {
            root: Arc::new(Node::new()),
            hot_cache: Vec::new(),
            #[cfg(feature = "static-index")]
            static_routes: Arc::new(FxHashMap::default()),
            #[cfg(feature = "compiled-routes")]
            arena: OnceLock::new(),
        }
    }

    /// Insert a route handler for a specific HTTP method
    pub fn insert_with_method(&mut self, path: &str, method: Method, handler: T) {
        self.hot_cache.clear();
        #[cfg(feature = "compiled-routes")]
        self.arena.take();
        assert!(path.starts_with('/'), "route paths must start with '/'");
        let segments = path_segments(path);
        let parameter_names: Vec<String> = segments
            .iter()
            .filter_map(|segment| route_parameter_name(segment))
            .collect();
        #[cfg(feature = "static-index")]
        let static_entry = parameter_names
            .is_empty()
            .then(|| (method.clone(), handler.clone()));
        Arc::make_mut(&mut self.root).insert_segments(&segments, method, handler, &parameter_names);
        #[cfg(feature = "static-index")]
        if let Some(entry) = static_entry {
            Arc::make_mut(&mut self.static_routes)
                .entry(path.to_string())
                .and_modify(|route| route.additional.push(entry.clone()))
                .or_insert_with(|| StaticRoute {
                    first: entry,
                    additional: Vec::new(),
                });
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
        self.resolve(path, method)
            .0
            .map(|(handler, names, values)| {
                let params = names
                    .map(|names| {
                        names
                            .iter()
                            .cloned()
                            .zip(values.into_iter().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                (handler, params)
            })
    }

    /// Resolve the path once, returning allowed methods when only the method misses.
    pub(crate) fn resolve<'s, 'a>(
        &'s self,
        path: &'a str,
        method: &Method,
    ) -> (Option<RouteMatch<'s, 'a, T>>, Option<HeaderValue>) {
        if let Some((_, _, handler)) = self
            .hot_cache
            .iter()
            .find(|(p, m, _)| p == path && m == method)
        {
            return (Some((handler.clone(), None, SmallVec::new())), None);
        }

        #[cfg(feature = "static-index")]
        if let Some(entries) = self.static_routes.get(path) {
            let find = |wanted: &Method| entries.get(wanted);
            let handler = if *method == Method::HEAD {
                find(&Method::HEAD)
                    .or_else(|| find(&Method::GET))
                    .or_else(|| find(&Method::ANY))
            } else {
                find(method).or_else(|| find(&Method::ANY))
            };
            if let Some(handler) = handler {
                return (Some((handler.clone(), None, SmallVec::new())), None);
            }
            // The tree provides the cached Allow header for a method mismatch.
        }

        let Some((handlers, values)) = self.lookup_handlers(path_remainder(path)) else {
            return (None, None);
        };
        let Some((handler, names)) = handlers.handler_for(method) else {
            return (None, handlers.allow.as_deref().cloned());
        };
        let mut values = values;
        values.reverse();
        (Some((handler.clone(), names, values)), None)
    }

    #[cfg(not(feature = "compiled-routes"))]
    fn lookup_handlers<'a>(
        &self,
        path: Option<&'a str>,
    ) -> Option<(&MethodMap<T>, SmallVec<[&'a str; 4]>)> {
        let (node, captures) = self.root.lookup_path(path)?;
        Some((node.handlers.as_deref()?, captures))
    }

    #[cfg(feature = "compiled-routes")]
    fn lookup_handlers<'a>(
        &self,
        path: Option<&'a str>,
    ) -> Option<(&MethodMap<T>, SmallVec<[&'a str; 4]>)> {
        self.arena
            .get_or_init(|| Arc::new(arena::RouteArena::new(&self.root)))
            .lookup(path)
    }

    /// Build the optional contiguous route index before serving traffic.
    #[cfg(feature = "compiled-routes")]
    pub fn prepare(&self) {
        self.arena
            .get_or_init(|| Arc::new(arena::RouteArena::new(&self.root)));
    }

    /// Methods registered for the best matching path, including implicit HEAD for GET.
    pub fn methods_for_path(&self, path: &str) -> Option<Vec<Method>> {
        let (handlers, _) = self.lookup_handlers(path_remainder(path))?;
        Some(handlers.allowed_methods())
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
            #[cfg(feature = "static-index")]
            static_routes: self.static_routes.clone(),
            #[cfg(feature = "compiled-routes")]
            arena: self.arena.clone(),
        }
    }
}

impl<T: Clone> Node<T> {
    fn new() -> Self {
        Self {
            static_children: StaticChildren::Empty,
            param_child: None,
            wildcard_child: None,
            handlers: None,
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
            let handlers = self
                .handlers
                .get_or_insert_with(|| Arc::new(MethodMap::new()));
            Arc::make_mut(handlers).insert(method, handler, parameter_names);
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
                    .get_or_insert_with(|| Arc::new(Node::new()));
                Arc::make_mut(child).insert_segments(rest, method, handler, parameter_names);
            } else {
                assert!(!inner.is_empty(), "route parameters need a name");
                assert!(
                    self.wildcard_child.is_none(),
                    "parameter and wildcard routes at the same position conflict"
                );
                let child = self
                    .param_child
                    .get_or_insert_with(|| Arc::new(Node::new()));
                Arc::make_mut(child).insert_segments(rest, method, handler, parameter_names);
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
                .get_or_insert_with(|| Arc::new(Node::new()));
            Arc::make_mut(child).insert_segments(rest, method, handler, parameter_names);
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
                .get_or_insert_with(|| Arc::new(Node::new()));
            Arc::make_mut(child).insert_segments(rest, method, handler, parameter_names);
        } else {
            // Static segment
            let child = self.static_children.get_or_insert(segment);
            child.insert_segments(rest, method, handler, parameter_names);
        }
    }

    // Parameter values are collected in reverse order as recursion unwinds.
    #[cfg(not(feature = "compiled-routes"))]
    fn lookup_path<'a>(
        &self,
        remaining: Option<&'a str>,
    ) -> Option<(&Self, SmallVec<[&'a str; 4]>)> {
        let Some(path) = remaining else {
            return self.handlers.as_ref().map(|_| (self, SmallVec::new()));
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
                    params.push(segment);
                    return Some((node, params));
                }
            }
        }
        if let Some(child) = &self.wildcard_child {
            if !path.is_empty() && child.handlers.is_some() {
                return Some((child, SmallVec::from_slice(&[path])));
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
            static_children: self.static_children.clone(),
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
