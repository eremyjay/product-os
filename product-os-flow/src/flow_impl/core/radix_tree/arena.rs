//! Immutable, contiguous route index built from the persistent routing tree.

use super::{MethodMap, Node, SmallVec};
use rustc_hash::FxHashMap;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::sync::Arc;

pub(super) struct RouteArena<T> {
    nodes: Vec<ArenaNode<T>>,
    edges: Vec<(String, usize)>,
    wide: Vec<FxHashMap<String, usize>>,
}

struct ArenaNode<T> {
    edges: Range<usize>,
    wide: Option<NonZeroUsize>,
    parameter: Option<NonZeroUsize>,
    wildcard: Option<NonZeroUsize>,
    handlers: Option<Arc<MethodMap<T>>>,
}

// Zero denotes the absence of an index, keeping optional indices one word.
fn encode(index: usize) -> NonZeroUsize {
    NonZeroUsize::new(index.checked_add(1).expect("route index overflow")).unwrap()
}

fn decode(index: NonZeroUsize) -> usize {
    index.get() - 1
}

impl<T: Clone> RouteArena<T> {
    pub(super) fn new(root: &Node<T>) -> Self {
        let mut arena = Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            wide: Vec::new(),
        };
        arena.add(root);
        arena
    }

    fn add(&mut self, node: &Node<T>) -> usize {
        let index = self.nodes.len();
        self.nodes.push(ArenaNode {
            edges: 0..0,
            wide: None,
            parameter: None,
            wildcard: None,
            handlers: node.handlers.clone(),
        });
        let children = node.static_children.entries();
        if children.len() > 8 {
            let mut map = FxHashMap::default();
            for (name, child) in children {
                let target = self.add(child);
                map.insert(name.to_owned(), target);
            }
            let wide = encode(self.wide.len());
            self.wide.push(map);
            self.nodes[index].wide = Some(wide);
        } else {
            let start = self.edges.len();
            self.edges
                .extend(children.iter().map(|(name, _)| (name.to_string(), 0)));
            let end = self.edges.len();
            for (offset, (_, child)) in children.into_iter().enumerate() {
                let target = self.add(child);
                self.edges[start + offset].1 = target;
            }
            self.nodes[index].edges = start..end;
        }
        let parameter = node
            .param_child
            .as_deref()
            .map(|child| encode(self.add(child)));
        let wildcard = node
            .wildcard_child
            .as_deref()
            .map(|child| encode(self.add(child)));
        self.nodes[index].parameter = parameter;
        self.nodes[index].wildcard = wildcard;
        index
    }

    pub(super) fn lookup<'a>(
        &self,
        path: Option<&'a str>,
    ) -> Option<(&MethodMap<T>, SmallVec<[&'a str; 4]>)> {
        self.lookup_node(0, path)
    }

    fn lookup_node<'a>(
        &self,
        index: usize,
        remaining: Option<&'a str>,
    ) -> Option<(&MethodMap<T>, SmallVec<[&'a str; 4]>)> {
        let node = &self.nodes[index];
        let Some(path) = remaining else {
            return node
                .handlers
                .as_deref()
                .map(|handlers| (handlers, SmallVec::new()));
        };
        let (segment, rest) = match path.split_once('/') {
            Some((segment, rest)) => (segment, Some(rest)),
            None => (path, None),
        };
        let child = if let Some(wide) = node.wide {
            self.wide[decode(wide)].get(segment).copied()
        } else {
            self.edges[node.edges.clone()]
                .iter()
                .find(|(name, _)| name == segment)
                .map(|(_, index)| *index)
        };
        if let Some(child) = child {
            if let Some(result) = self.lookup_node(child, rest) {
                return Some(result);
            }
        }
        if !segment.is_empty() {
            if let Some(child) = node.parameter {
                if let Some((handlers, mut captures)) = self.lookup_node(decode(child), rest) {
                    captures.push(segment);
                    return Some((handlers, captures));
                }
            }
        }
        if !path.is_empty() {
            if let Some(child) = node.wildcard {
                if let Some(handlers) = self.nodes[decode(child)].handlers.as_deref() {
                    return Some((handlers, SmallVec::from_slice(&[path])));
                }
            }
        }
        None
    }
}
