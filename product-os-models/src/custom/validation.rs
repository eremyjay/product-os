//! Graph validation: cycle detection, connectivity, shape compatibility.
//!
//! The [`validate_graph`] function checks a
//! [`GraphSpec`] and returns a list of warnings (non-fatal) or an error
//! (fatal). Validation is always run before compilation.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::core::types::ModelError;

use super::graph_spec::GraphSpec;
use super::operations::OperationType;

/// A non-fatal validation warning from graph validation.
/// Associates an optional node ID with a descriptive message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationWarning {
    /// Node ID the warning relates to (if any).
    pub node_id: Option<String>,
    /// Warning message.
    pub message: String,
}

/// Validate a graph specification.
///
/// Returns a list of non-fatal warnings on success. Returns an error if the
/// graph has structural problems that prevent compilation.
///
/// # Checks Performed
///
/// 1. **Duplicate node IDs** -- every node must have a unique ID.
/// 2. **Edge references** -- all edges must reference valid node IDs.
/// 3. **Port counts** -- edges must not exceed a node's input/output port count.
/// 4. **Cycle detection** -- the graph must be a DAG (directed acyclic graph).
/// 5. **Connectivity** -- all nodes must be reachable from an input.
/// 6. **Output node** -- the declared output node must exist.
/// 7. **Input nodes** -- there must be at least one `Input` node matching
///    the `input_shapes` specification.
/// 8. **Expression parsing** -- custom expressions must parse without error.
pub fn validate_graph(spec: &GraphSpec) -> Result<Vec<ValidationWarning>, ModelError> {
    let mut warnings = Vec::new();

    // -- 1. Duplicate node IDs -----------------------------------------------
    let mut node_ids = HashSet::new();
    for node in &spec.nodes {
        if !node_ids.insert(&node.id) {
            return Err(ModelError::InvalidInput(format!(
                "Duplicate node ID: '{}'",
                node.id
            )));
        }
    }

    // -- 2. Edge references --------------------------------------------------
    for edge in &spec.edges {
        if !node_ids.contains(&edge.from_node) {
            return Err(ModelError::InvalidInput(format!(
                "Edge references unknown source node: '{}'",
                edge.from_node
            )));
        }
        if !node_ids.contains(&edge.to_node) {
            return Err(ModelError::InvalidInput(format!(
                "Edge references unknown target node: '{}'",
                edge.to_node
            )));
        }
    }

    // Build adjacency structure
    let node_map: HashMap<&str, &super::graph_spec::NodeSpec> =
        spec.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    // -- 3. Port counts (basic check) ----------------------------------------
    // Count incoming edges per (node, port)
    let mut incoming_counts: HashMap<(&str, usize), usize> = HashMap::new();
    for edge in &spec.edges {
        let key = (edge.to_node.as_str(), edge.to_port);
        *incoming_counts.entry(key).or_insert(0) += 1;
    }

    for (&(node_id, port), &count) in &incoming_counts {
        let node = node_map[node_id];
        let expected_inputs = node.operation.num_input_ports();
        if port >= expected_inputs {
            return Err(ModelError::InvalidInput(format!(
                "Node '{}' ({:?}) has {} input port(s) but edge targets port {}",
                node_id,
                std::mem::discriminant(&node.operation),
                expected_inputs,
                port
            )));
        }
        if count > 1
            && !matches!(
                node.operation,
                OperationType::Add | OperationType::Multiply | OperationType::Concat { .. }
            )
        {
            warnings.push(ValidationWarning {
                node_id: Some(node_id.to_string()),
                message: format!(
                    "Port {} has {} incoming edges; only the last will be used",
                    port, count
                ),
            });
        }
    }

    // -- 4. Cycle detection (Kahn's algorithm) --------------------------------
    let mut in_degree: HashMap<&str, usize> = HashMap::new();
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();

    for node in &spec.nodes {
        in_degree.entry(node.id.as_str()).or_insert(0);
        adj.entry(node.id.as_str()).or_insert_with(Vec::new);
    }
    for edge in &spec.edges {
        *in_degree.entry(edge.to_node.as_str()).or_insert(0) += 1;
        adj.entry(edge.from_node.as_str())
            .or_insert_with(Vec::new)
            .push(edge.to_node.as_str());
    }

    let mut queue: VecDeque<&str> = VecDeque::new();
    for (&node_id, &deg) in &in_degree {
        if deg == 0 {
            queue.push_back(node_id);
        }
    }

    let mut visited_count = 0;
    while let Some(node_id) = queue.pop_front() {
        visited_count += 1;
        if let Some(neighbours) = adj.get(node_id) {
            for &next in neighbours {
                let deg = in_degree.get_mut(next).unwrap();
                *deg -= 1;
                if *deg == 0 {
                    queue.push_back(next);
                }
            }
        }
    }

    if visited_count != spec.nodes.len() {
        return Err(ModelError::InvalidInput(
            "Graph contains a cycle; only directed acyclic graphs (DAGs) are supported".into(),
        ));
    }

    // -- 5. Connectivity (BFS from input nodes) ------------------------------
    let input_node_ids: Vec<&str> = spec
        .nodes
        .iter()
        .filter(|n| matches!(n.operation, OperationType::Input))
        .map(|n| n.id.as_str())
        .collect();

    let mut reachable: HashSet<&str> = HashSet::new();
    let mut bfs_queue: VecDeque<&str> = VecDeque::new();
    for &id in &input_node_ids {
        reachable.insert(id);
        bfs_queue.push_back(id);
    }
    while let Some(current) = bfs_queue.pop_front() {
        if let Some(neighbours) = adj.get(current) {
            for &next in neighbours {
                if reachable.insert(next) {
                    bfs_queue.push_back(next);
                }
            }
        }
    }

    for node in &spec.nodes {
        if !reachable.contains(node.id.as_str()) && !matches!(node.operation, OperationType::Input)
        {
            warnings.push(ValidationWarning {
                node_id: Some(node.id.clone()),
                message: format!("Node '{}' is not reachable from any input node", node.id),
            });
        }
    }

    // -- 6. Output node exists -----------------------------------------------
    if !node_ids.contains(&spec.output_node) {
        return Err(ModelError::InvalidInput(format!(
            "Output node '{}' does not exist in the graph",
            spec.output_node
        )));
    }

    // Check output node is reachable
    if !reachable.contains(spec.output_node.as_str()) {
        return Err(ModelError::InvalidInput(format!(
            "Output node '{}' is not reachable from any input",
            spec.output_node
        )));
    }

    // -- 7. Input nodes match input_shapes -----------------------------------
    if input_node_ids.is_empty() {
        return Err(ModelError::InvalidInput(
            "Graph has no Input nodes; at least one is required".into(),
        ));
    }
    if spec.input_shapes.is_empty() {
        return Err(ModelError::InvalidInput(
            "No input_shapes specified; at least one is required".into(),
        ));
    }
    if input_node_ids.len() != spec.input_shapes.len() {
        warnings.push(ValidationWarning {
            node_id: None,
            message: format!(
                "Number of Input nodes ({}) does not match input_shapes ({})",
                input_node_ids.len(),
                spec.input_shapes.len()
            ),
        });
    }

    // -- 8. Parse custom expressions -----------------------------------------
    for node in &spec.nodes {
        match &node.operation {
            OperationType::Activation {
                function: super::operations::ActivationFunction::Custom { expression },
            }
            | OperationType::CustomExpression { expression } => {
                if let Err(e) = super::expression::parser::parse_expression(expression) {
                    return Err(ModelError::InvalidInput(format!(
                        "Invalid expression in node '{}': {}",
                        node.id, e
                    )));
                }
            }
            _ => {}
        }
    }

    // Validate loss expression
    if let super::losses::LossSpec::Custom { expression } = &spec.loss {
        if let Err(e) = super::expression::parser::parse_expression(expression) {
            return Err(ModelError::InvalidInput(format!(
                "Invalid loss expression: {}",
                e
            )));
        }
    }

    // Validate optimizer expression
    if let super::optimizers::OptimizerSpec::Custom {
        update_expression, ..
    } = &spec.optimizer
    {
        if let Err(e) = super::expression::parser::parse_expression(update_expression) {
            return Err(ModelError::InvalidInput(format!(
                "Invalid optimizer expression: {}",
                e
            )));
        }
    }

    Ok(warnings)
}

/// Compute a topological ordering of node IDs.
///
/// Returns the IDs in an order such that for every edge (u, v), u appears
/// before v. Assumes the graph is a DAG (call [`validate_graph`] first).
pub fn topological_sort(spec: &GraphSpec) -> Result<Vec<String>, ModelError> {
    let mut in_degree: HashMap<&str, usize> = HashMap::new();
    let mut adj: HashMap<&str, Vec<&str>> = HashMap::new();

    for node in &spec.nodes {
        in_degree.entry(node.id.as_str()).or_insert(0);
        adj.entry(node.id.as_str()).or_insert_with(Vec::new);
    }
    for edge in &spec.edges {
        *in_degree.entry(edge.to_node.as_str()).or_insert(0) += 1;
        adj.entry(edge.from_node.as_str())
            .or_insert_with(Vec::new)
            .push(edge.to_node.as_str());
    }

    let mut queue: VecDeque<&str> = VecDeque::new();
    for (&node_id, &deg) in &in_degree {
        if deg == 0 {
            queue.push_back(node_id);
        }
    }

    let mut order = Vec::new();
    while let Some(node_id) = queue.pop_front() {
        order.push(node_id.to_string());
        if let Some(neighbours) = adj.get(node_id) {
            for &next in neighbours {
                let deg = in_degree.get_mut(next).unwrap();
                *deg -= 1;
                if *deg == 0 {
                    queue.push_back(next);
                }
            }
        }
    }

    if order.len() != spec.nodes.len() {
        return Err(ModelError::InvalidInput(
            "Graph contains a cycle; topological sort is not possible".into(),
        ));
    }

    Ok(order)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::graph_spec::*;
    use crate::custom::losses::LossSpec;
    use crate::custom::operations::*;
    use crate::custom::optimizers::OptimizerSpec;

    fn simple_mlp_spec() -> GraphSpec {
        GraphSpec {
            name: "Test MLP".into(),
            description: None,
            nodes: vec![
                NodeSpec {
                    id: "input".into(),
                    name: "Input".into(),
                    operation: OperationType::Input,
                    position: None,
                },
                NodeSpec {
                    id: "linear1".into(),
                    name: "Hidden".into(),
                    operation: OperationType::Linear {
                        in_features: 4,
                        out_features: 8,
                        bias: true,
                    },
                    position: None,
                },
                NodeSpec {
                    id: "relu".into(),
                    name: "ReLU".into(),
                    operation: OperationType::Activation {
                        function: ActivationFunction::ReLU,
                    },
                    position: None,
                },
                NodeSpec {
                    id: "linear2".into(),
                    name: "Output".into(),
                    operation: OperationType::Linear {
                        in_features: 8,
                        out_features: 3,
                        bias: true,
                    },
                    position: None,
                },
            ],
            edges: vec![
                EdgeSpec {
                    from_node: "input".into(),
                    from_port: 0,
                    to_node: "linear1".into(),
                    to_port: 0,
                },
                EdgeSpec {
                    from_node: "linear1".into(),
                    from_port: 0,
                    to_node: "relu".into(),
                    to_port: 0,
                },
                EdgeSpec {
                    from_node: "relu".into(),
                    from_port: 0,
                    to_node: "linear2".into(),
                    to_port: 0,
                },
            ],
            input_shapes: vec![GraphInput {
                name: "features".into(),
                shape: vec![0, 4],
                dtype: "float32".into(),
            }],
            output_node: "linear2".into(),
            loss: LossSpec::MSE,
            optimizer: OptimizerSpec::Adam {
                lr: 0.001,
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
        }
    }

    #[test]
    fn test_validate_valid_graph() {
        let spec = simple_mlp_spec();
        let warnings = validate_graph(&spec).unwrap();
        assert!(warnings.is_empty(), "Expected no warnings: {:?}", warnings);
    }

    #[test]
    fn test_validate_duplicate_node_id() {
        let mut spec = simple_mlp_spec();
        spec.nodes.push(NodeSpec {
            id: "input".into(), // duplicate
            name: "Dupe".into(),
            operation: OperationType::Input,
            position: None,
        });
        assert!(validate_graph(&spec).is_err());
    }

    #[test]
    fn test_validate_invalid_edge_reference() {
        let mut spec = simple_mlp_spec();
        spec.edges.push(EdgeSpec {
            from_node: "nonexistent".into(),
            from_port: 0,
            to_node: "linear1".into(),
            to_port: 0,
        });
        assert!(validate_graph(&spec).is_err());
    }

    #[test]
    fn test_validate_cycle_detection() {
        let mut spec = simple_mlp_spec();
        // Add a back edge to create a cycle
        spec.edges.push(EdgeSpec {
            from_node: "linear2".into(),
            from_port: 0,
            to_node: "linear1".into(),
            to_port: 0,
        });
        let result = validate_graph(&spec);
        assert!(result.is_err());
        let err_msg = format!("{}", result.unwrap_err());
        assert!(
            err_msg.contains("cycle"),
            "Error should mention cycle: {}",
            err_msg
        );
    }

    #[test]
    fn test_validate_missing_output_node() {
        let mut spec = simple_mlp_spec();
        spec.output_node = "nonexistent".into();
        assert!(validate_graph(&spec).is_err());
    }

    #[test]
    fn test_validate_no_input_nodes() {
        let mut spec = simple_mlp_spec();
        // Remove the Input node
        spec.nodes
            .retain(|n| !matches!(n.operation, OperationType::Input));
        spec.edges.retain(|e| e.from_node != "input");
        assert!(validate_graph(&spec).is_err());
    }

    #[test]
    fn test_validate_invalid_expression() {
        let mut spec = simple_mlp_spec();
        spec.nodes.push(NodeSpec {
            id: "custom".into(),
            name: "Custom".into(),
            operation: OperationType::CustomExpression {
                expression: "(unclosed".into(),
            },
            position: None,
        });
        // Need to connect it
        spec.edges.push(EdgeSpec {
            from_node: "relu".into(),
            from_port: 0,
            to_node: "custom".into(),
            to_port: 0,
        });
        assert!(validate_graph(&spec).is_err());
    }

    #[test]
    fn test_topological_sort() {
        let spec = simple_mlp_spec();
        let order = topological_sort(&spec).unwrap();
        assert_eq!(order.len(), 4);
        // input should come first
        assert_eq!(order[0], "input");
        // linear2 should come last
        assert_eq!(order[order.len() - 1], "linear2");
    }

    #[test]
    fn test_topological_sort_skip_connection() {
        // Create a graph with a skip connection (Add node)
        let spec = GraphSpec {
            name: "Skip".into(),
            description: None,
            nodes: vec![
                NodeSpec {
                    id: "input".into(),
                    name: "Input".into(),
                    operation: OperationType::Input,
                    position: None,
                },
                NodeSpec {
                    id: "linear1".into(),
                    name: "L1".into(),
                    operation: OperationType::Linear {
                        in_features: 4,
                        out_features: 4,
                        bias: true,
                    },
                    position: None,
                },
                NodeSpec {
                    id: "relu".into(),
                    name: "ReLU".into(),
                    operation: OperationType::Activation {
                        function: ActivationFunction::ReLU,
                    },
                    position: None,
                },
                NodeSpec {
                    id: "add".into(),
                    name: "Skip Add".into(),
                    operation: OperationType::Add,
                    position: None,
                },
            ],
            edges: vec![
                EdgeSpec {
                    from_node: "input".into(),
                    from_port: 0,
                    to_node: "linear1".into(),
                    to_port: 0,
                },
                EdgeSpec {
                    from_node: "linear1".into(),
                    from_port: 0,
                    to_node: "relu".into(),
                    to_port: 0,
                },
                EdgeSpec {
                    from_node: "relu".into(),
                    from_port: 0,
                    to_node: "add".into(),
                    to_port: 0,
                },
                EdgeSpec {
                    from_node: "input".into(),
                    from_port: 0,
                    to_node: "add".into(),
                    to_port: 1,
                }, // skip
            ],
            input_shapes: vec![GraphInput {
                name: "features".into(),
                shape: vec![0, 4],
                dtype: "float32".into(),
            }],
            output_node: "add".into(),
            loss: LossSpec::MSE,
            optimizer: OptimizerSpec::Sgd {
                lr: 0.01,
                momentum: 0.0,
            },
        };

        let warnings = validate_graph(&spec).unwrap();
        assert!(warnings.is_empty(), "Warnings: {:?}", warnings);

        let order = topological_sort(&spec).unwrap();
        // input before linear1 before relu before add
        let input_pos = order.iter().position(|x| x == "input").unwrap();
        let add_pos = order.iter().position(|x| x == "add").unwrap();
        assert!(input_pos < add_pos);
    }
}
