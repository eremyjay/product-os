//! Core graph specification types.
//!
//! A [`GraphSpec`] is the complete, serialisable description of a custom
//! computational graph. It contains the nodes ([`NodeSpec`]), edges
//! ([`EdgeSpec`]), input tensor shapes ([`GraphInput`]), output node,
//! loss function, and optimizer configuration.

use serde::{Deserialize, Serialize};

use super::losses::LossSpec;
use super::operations::OperationType;
use super::optimizers::OptimizerSpec;

/// Complete specification of a custom computational graph.
///
/// This struct is the primary entry point for defining a custom model.
/// It is fully serialisable to / from JSON so that graphs can be stored,
/// shared, and loaded from the frontend graph editor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphSpec {
    /// Human-readable name for this graph.
    pub name: String,
    /// Optional description.
    pub description: Option<String>,
    /// Nodes in the graph.
    pub nodes: Vec<NodeSpec>,
    /// Directed edges connecting nodes.
    pub edges: Vec<EdgeSpec>,
    /// Input tensor specifications (one per input node).
    pub input_shapes: Vec<GraphInput>,
    /// ID of the node whose output is the graph's output.
    pub output_node: String,
    /// Loss function specification.
    pub loss: LossSpec,
    /// Optimizer specification.
    pub optimizer: OptimizerSpec,
}

/// A node in the computational graph.
///
/// Each node performs a single operation (linear layer, activation, etc.).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodeSpec {
    /// Unique identifier for this node within the graph.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// The operation this node performs.
    pub operation: OperationType,
    /// Optional `(x, y)` position for the visual graph editor layout.
    pub position: Option<(f64, f64)>,
}

/// A directed edge connecting two nodes.
///
/// An edge carries a tensor from `from_node`'s output port to
/// `to_node`'s input port.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EdgeSpec {
    /// Source node ID.
    pub from_node: String,
    /// Output port index on the source node (usually 0).
    pub from_port: usize,
    /// Destination node ID.
    pub to_node: String,
    /// Input port index on the destination node.
    pub to_port: usize,
}

/// Input tensor specification.
///
/// Describes the expected shape and data type of a graph input.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphInput {
    /// Name of the input (e.g., `"features"`, `"image"`).
    pub name: String,
    /// Shape of the input tensor. Use `0` for the batch dimension.
    /// For example, `[0, 784]` means `[batch_size, 784]`.
    pub shape: Vec<usize>,
    /// Data type string (e.g., `"float32"`).
    pub dtype: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::operations::ActivationFunction;

    #[test]
    fn test_graph_spec_serialization_roundtrip() {
        let spec = GraphSpec {
            name: "Test Graph".into(),
            description: Some("A test graph".into()),
            nodes: vec![
                NodeSpec {
                    id: "input".into(),
                    name: "Input".into(),
                    operation: OperationType::Input,
                    position: Some((0.0, 0.0)),
                },
                NodeSpec {
                    id: "linear1".into(),
                    name: "Linear".into(),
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
            ],
            input_shapes: vec![GraphInput {
                name: "features".into(),
                shape: vec![0, 4],
                dtype: "float32".into(),
            }],
            output_node: "relu".into(),
            loss: LossSpec::MSE,
            optimizer: OptimizerSpec::Adam {
                lr: 0.001,
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
        };

        let json = serde_json::to_string_pretty(&spec).unwrap();
        let de: GraphSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(de.name, "Test Graph");
        assert_eq!(de.nodes.len(), 3);
        assert_eq!(de.edges.len(), 2);
        assert_eq!(de.output_node, "relu");
    }

    #[test]
    fn test_node_spec_fields() {
        let node = NodeSpec {
            id: "n1".into(),
            name: "Node 1".into(),
            operation: OperationType::Flatten { start_dim: 1 },
            position: Some((100.0, 200.0)),
        };
        assert_eq!(node.id, "n1");
        assert_eq!(node.position, Some((100.0, 200.0)));
    }

    #[test]
    fn test_edge_spec_fields() {
        let edge = EdgeSpec {
            from_node: "a".into(),
            from_port: 0,
            to_node: "b".into(),
            to_port: 1,
        };
        assert_eq!(edge.from_node, "a");
        assert_eq!(edge.to_port, 1);
    }

    #[test]
    fn test_graph_input_fields() {
        let gi = GraphInput {
            name: "features".into(),
            shape: vec![0, 784],
            dtype: "float32".into(),
        };
        assert_eq!(gi.shape[1], 784);
    }
}
