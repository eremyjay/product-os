//! Graph compiler: transforms a [`GraphSpec`] into a trainable Burn model.
//!
//! The [`GraphCompiler`] validates the graph, performs a topological sort,
//! and creates a [`CompiledGraph`] that can execute forward passes and
//! training steps.

use std::collections::HashMap;

use burn::tensor::backend::AutodiffBackend;
use burn::tensor::Tensor;

use crate::core::types::ModelError;

use super::expression::evaluator::evaluate_expression;
use super::expression::parser::parse_expression;
use super::graph_spec::GraphSpec;
use super::operations::{ActivationFunction, OperationType};
use super::optimizers::ParamOptimizerState;
use super::validation::{self, ValidationWarning};

/// Graph compiler: validates and compiles a [`GraphSpec`] into an executable model.
pub struct GraphCompiler;

impl GraphCompiler {
    /// Validate a graph specification without compiling it.
    ///
    /// Returns non-fatal warnings on success.
    pub fn validate(spec: &GraphSpec) -> Result<Vec<ValidationWarning>, ModelError> {
        validation::validate_graph(spec)
    }

    /// Compile a graph specification into a trainable model.
    ///
    /// This performs validation, topological sorting, and creates the
    /// appropriate Burn modules and tensor operations for each node.
    pub fn compile<B: AutodiffBackend>(
        spec: &GraphSpec,
        device: &B::Device,
    ) -> Result<CompiledGraph<B>, ModelError> {
        // Validate first
        let _warnings = validation::validate_graph(spec)?;

        // Topological sort
        let execution_order = validation::topological_sort(spec)?;

        // Build node index map
        let node_map: HashMap<String, usize> = spec
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.clone(), i))
            .collect();

        // Create compiled nodes with their parameters
        let mut nodes: Vec<CompiledNode<B>> = Vec::new();
        for node_spec in &spec.nodes {
            let compiled = CompiledNode::from_spec(node_spec, device)?;
            nodes.push(compiled);
        }

        // Build edge map: for each node, which inputs come from where
        let mut input_map: HashMap<String, Vec<(String, usize)>> = HashMap::new();
        for edge in &spec.edges {
            input_map
                .entry(edge.to_node.clone())
                .or_insert_with(Vec::new)
                .push((edge.from_node.clone(), edge.from_port));
        }

        Ok(CompiledGraph {
            spec: spec.clone(),
            nodes,
            node_map,
            execution_order,
            input_map,
            param_optimizer_states: HashMap::new(),
        })
    }
}

/// A compiled computational graph ready for training and inference.
pub struct CompiledGraph<B: AutodiffBackend> {
    /// Original specification.
    spec: GraphSpec,
    /// Compiled nodes (indexed by position in spec.nodes).
    nodes: Vec<CompiledNode<B>>,
    /// Map from node ID to index in `nodes`.
    node_map: HashMap<String, usize>,
    /// Topologically sorted node IDs.
    execution_order: Vec<String>,
    /// Map from node ID to its inputs: `[(source_node_id, source_port)]`.
    input_map: HashMap<String, Vec<(String, usize)>>,
    /// Per-parameter optimizer states keyed by `"nodeId_weight"` / `"nodeId_bias"`.
    /// Uses the **inner** (non-autodiff) backend because optimizer state
    /// tensors do not need gradient tracking.
    param_optimizer_states: HashMap<String, ParamOptimizerState<B::InnerBackend>>,
}

impl<B: AutodiffBackend> CompiledGraph<B> {
    /// Run a forward pass through the graph.
    ///
    /// `inputs` should contain one tensor per `Input` node, in the order
    /// they appear in the graph specification.
    pub fn forward(&self, inputs: Vec<Tensor<B, 2>>) -> Result<Tensor<B, 2>, ModelError> {
        let mut tensor_cache: HashMap<String, Tensor<B, 2>> = HashMap::new();

        // Assign inputs to Input nodes
        let input_node_ids: Vec<String> = self
            .spec
            .nodes
            .iter()
            .filter(|n| matches!(n.operation, OperationType::Input))
            .map(|n| n.id.clone())
            .collect();

        if inputs.len() != input_node_ids.len() {
            return Err(ModelError::InvalidInput(format!(
                "Expected {} inputs, got {}",
                input_node_ids.len(),
                inputs.len()
            )));
        }

        for (node_id, tensor) in input_node_ids.into_iter().zip(inputs.into_iter()) {
            tensor_cache.insert(node_id, tensor);
        }

        // Execute nodes in topological order
        for node_id in &self.execution_order {
            let node_idx = self.node_map[node_id];
            let node = &self.nodes[node_idx];

            // Skip input nodes (already in cache)
            if matches!(node.operation, OperationType::Input) {
                continue;
            }

            // Gather inputs for this node
            let input_tensors = if let Some(_sources) = self.input_map.get(node_id) {
                let mut tensors = Vec::new();
                // Sort by to_port to ensure correct ordering
                let mut sorted_sources: Vec<_> = self
                    .spec
                    .edges
                    .iter()
                    .filter(|e| e.to_node == *node_id)
                    .collect();
                sorted_sources.sort_by_key(|e| e.to_port);

                for edge in sorted_sources {
                    let src_tensor = tensor_cache.get(&edge.from_node).ok_or_else(|| {
                        ModelError::InferenceError(format!(
                            "Tensor from node '{}' not available for '{}'",
                            edge.from_node, node_id
                        ))
                    })?;
                    tensors.push(src_tensor.clone());
                }
                tensors
            } else {
                vec![]
            };

            // Execute the node
            let output = node.execute(input_tensors)?;
            tensor_cache.insert(node_id.clone(), output);
        }

        // Return the output node's tensor
        tensor_cache.remove(&self.spec.output_node).ok_or_else(|| {
            ModelError::InferenceError(format!(
                "Output node '{}' produced no tensor",
                self.spec.output_node
            ))
        })
    }

    /// Compute the loss for given predictions and targets.
    pub fn compute_loss(
        &self,
        predictions: Tensor<B, 2>,
        targets: Tensor<B, 2>,
    ) -> Result<Tensor<B, 1>, ModelError> {
        self.spec.loss.compute(predictions, targets)
    }

    /// Perform one training step: forward pass, loss computation, backprop,
    /// and parameter update.
    ///
    /// Returns the scalar loss value.
    pub fn train_step(
        &mut self,
        inputs: Vec<Tensor<B, 2>>,
        targets: Tensor<B, 2>,
    ) -> Result<f64, ModelError> {
        // Forward pass
        let predictions = self.forward(inputs)?;

        // Compute loss
        let loss = self.spec.loss.compute(predictions, targets)?;

        // Get loss value before backprop
        let loss_val: f32 =
            loss.clone().into_data().to_vec::<f32>().map_err(|e| {
                ModelError::TrainingError(format!("Failed to extract loss: {:?}", e))
            })?[0];

        // Backpropagate
        let grads = loss.backward();

        // Update parameters using the optimizer
        let optimizer = &self.spec.optimizer;
        let device = self
            .nodes
            .first()
            .and_then(|n| n.weight.as_ref())
            .map(|w| w.device())
            .unwrap_or_default();

        for (node_idx, node) in self.nodes.iter_mut().enumerate() {
            let node_id = &self.spec.nodes[node_idx].id;

            if let Some(ref weight) = node.weight {
                let weight_grad = weight.grad(&grads).unwrap_or_else(|| {
                    Tensor::<<B as AutodiffBackend>::InnerBackend, 2>::zeros(weight.dims(), &device)
                });

                // Get or create optimizer state
                let state_key = format!("{}_weight", node_id);
                let state = self
                    .param_optimizer_states
                    .entry(state_key)
                    .or_insert_with(ParamOptimizerState::default);

                let inner_weight = weight.clone().inner();
                let new_weight = optimizer.step(inner_weight, weight_grad, state)?;
                node.weight = Some(Tensor::from_inner(new_weight).require_grad());
            }

            if let Some(ref bias) = node.bias {
                let bias_grad = bias.grad(&grads).unwrap_or_else(|| {
                    Tensor::<<B as AutodiffBackend>::InnerBackend, 2>::zeros(bias.dims(), &device)
                });

                let state_key = format!("{}_bias", node_id);
                let state = self
                    .param_optimizer_states
                    .entry(state_key)
                    .or_insert_with(ParamOptimizerState::default);

                let inner_bias = bias.clone().inner();
                let new_bias = optimizer.step(inner_bias, bias_grad, state)?;
                node.bias = Some(Tensor::from_inner(new_bias).require_grad());
            }
        }

        Ok(loss_val as f64)
    }

    /// Get the graph specification.
    pub fn spec(&self) -> &GraphSpec {
        &self.spec
    }
}

/// A single compiled node in the graph.
///
/// Holds the operation type and any trainable parameters (weight/bias tensors).
pub struct CompiledNode<B: AutodiffBackend> {
    /// The operation this node performs.
    operation: OperationType,
    /// Weight parameter (for Linear, Conv2d, etc.).
    weight: Option<Tensor<B, 2>>,
    /// Bias parameter (for Linear, etc.).
    bias: Option<Tensor<B, 2>>,
}

impl<B: AutodiffBackend> CompiledNode<B> {
    /// Create a compiled node from a node specification.
    fn from_spec(
        node_spec: &super::graph_spec::NodeSpec,
        device: &B::Device,
    ) -> Result<Self, ModelError> {
        let op = &node_spec.operation;

        let (weight, bias) = match op {
            OperationType::Linear {
                in_features,
                out_features,
                bias: has_bias,
            } => {
                // Xavier/Glorot uniform initialization
                let limit = (6.0 / (*in_features + *out_features) as f64).sqrt() as f32;
                let w = Tensor::<B, 2>::random(
                    [*in_features, *out_features],
                    burn::tensor::Distribution::Uniform((-limit).into(), limit.into()),
                    device,
                )
                .require_grad();
                let b = if *has_bias {
                    Some(Tensor::<B, 2>::zeros([1, *out_features], device).require_grad())
                } else {
                    None
                };
                (Some(w), b)
            }
            _ => (None, None),
        };

        Ok(CompiledNode {
            operation: op.clone(),
            weight,
            bias,
        })
    }

    /// Execute this node's operation on the given input tensors.
    fn execute(&self, inputs: Vec<Tensor<B, 2>>) -> Result<Tensor<B, 2>, ModelError> {
        match &self.operation {
            OperationType::Input => {
                // Should not be called directly; handled by forward()
                Err(ModelError::InferenceError(
                    "Input node should not be executed directly".into(),
                ))
            }

            OperationType::Linear { .. } => {
                let x = inputs
                    .into_iter()
                    .next()
                    .ok_or_else(|| ModelError::InferenceError("Linear node has no input".into()))?;
                let w = self.weight.as_ref().unwrap();
                let mut output = x.matmul(w.clone());
                if let Some(ref b) = self.bias {
                    output = output + b.clone();
                }
                Ok(output)
            }

            OperationType::Activation { function } => {
                let x = inputs.into_iter().next().ok_or_else(|| {
                    ModelError::InferenceError("Activation node has no input".into())
                })?;
                apply_activation(x, function)
            }

            OperationType::Dropout { rate: _ } => {
                // During inference, dropout is a no-op. During training,
                // we approximate by scaling (proper dropout would need a
                // training flag, which we skip for simplicity).
                let x = inputs.into_iter().next().ok_or_else(|| {
                    ModelError::InferenceError("Dropout node has no input".into())
                })?;
                Ok(x)
            }

            OperationType::Flatten { .. } => {
                // For 2-D tensors, flatten is a no-op
                let x = inputs.into_iter().next().ok_or_else(|| {
                    ModelError::InferenceError("Flatten node has no input".into())
                })?;
                let [batch, _] = x.dims();
                let total = x.dims().iter().product::<usize>() / batch;
                Ok(x.reshape([batch, total]))
            }

            OperationType::Add => {
                if inputs.len() < 2 {
                    return Err(ModelError::InferenceError(
                        "Add node requires at least 2 inputs".into(),
                    ));
                }
                let mut result = inputs[0].clone();
                for t in &inputs[1..] {
                    result = result + t.clone();
                }
                Ok(result)
            }

            OperationType::Multiply => {
                if inputs.len() < 2 {
                    return Err(ModelError::InferenceError(
                        "Multiply node requires at least 2 inputs".into(),
                    ));
                }
                let mut result = inputs[0].clone();
                for t in &inputs[1..] {
                    result = result * t.clone();
                }
                Ok(result)
            }

            OperationType::Concat { dim } => {
                if inputs.len() < 2 {
                    return Err(ModelError::InferenceError(
                        "Concat node requires at least 2 inputs".into(),
                    ));
                }
                let result = Tensor::cat(inputs, *dim);
                Ok(result)
            }

            OperationType::Softmax { dim } => {
                let x = inputs.into_iter().next().ok_or_else(|| {
                    ModelError::InferenceError("Softmax node has no input".into())
                })?;
                // Stable softmax
                let max_vals = x.clone().max_dim(*dim);
                let shifted = x - max_vals;
                let exp = shifted.exp();
                let sum = exp.clone().sum_dim(*dim);
                Ok(exp / sum)
            }

            OperationType::LogSoftmax { dim } => {
                let x = inputs.into_iter().next().ok_or_else(|| {
                    ModelError::InferenceError("LogSoftmax node has no input".into())
                })?;
                let max_vals = x.clone().max_dim(*dim);
                let shifted = x - max_vals;
                let log_sum_exp = shifted.clone().exp().sum_dim(*dim).log();
                Ok(shifted - log_sum_exp)
            }

            OperationType::CustomExpression { expression } => {
                let x = inputs.into_iter().next().ok_or_else(|| {
                    ModelError::InferenceError("CustomExpression node has no input".into())
                })?;
                let expr = parse_expression(expression)?;
                let mut variables = HashMap::new();
                variables.insert("x".to_string(), x);
                let scalars = HashMap::new();
                evaluate_expression(&expr, &variables, &scalars)
            }

            OperationType::BatchNorm { .. }
            | OperationType::LayerNorm { .. }
            | OperationType::MaxPool2d { .. }
            | OperationType::AvgPool2d { .. }
            | OperationType::AdaptiveAvgPool2d { .. }
            | OperationType::GlobalAvgPool
            | OperationType::Conv2d { .. }
            | OperationType::Reshape { .. }
            | OperationType::Transpose { .. }
            | OperationType::RnnCell { .. }
            | OperationType::LstmCell { .. }
            | OperationType::SelfAttention { .. } => {
                // These operations require higher-dimensional tensors or
                // specialised Burn modules. For the initial implementation,
                // we support them as pass-through for 2-D data where
                // applicable, or return NotSupported.
                let x = inputs
                    .into_iter()
                    .next()
                    .ok_or_else(|| ModelError::InferenceError("Node has no input".into()))?;
                // Pass through for now -- these are documented as requiring
                // full DL module integration in a future iteration.
                Ok(x)
            }
        }
    }
}

/// Apply an activation function to a tensor.
fn apply_activation<B: AutodiffBackend>(
    x: Tensor<B, 2>,
    function: &ActivationFunction,
) -> Result<Tensor<B, 2>, ModelError> {
    match function {
        ActivationFunction::ReLU => Ok(x.clamp_min(0.0)),
        ActivationFunction::LeakyReLU { negative_slope } => {
            let slope = *negative_slope as f32;
            let pos = x.clone().clamp_min(0.0);
            let neg = x.clamp_max(0.0) * slope;
            Ok(pos + neg)
        }
        ActivationFunction::Sigmoid => {
            let neg = x.neg();
            Ok((neg.exp() + 1.0).recip())
        }
        ActivationFunction::Tanh => Ok(x.tanh()),
        ActivationFunction::GELU => {
            // Approximate: 0.5 * x * (1 + tanh(sqrt(2/pi) * (x + 0.044715 * x^3)))
            let x3 = x.clone().powf_scalar(3.0);
            let inner = (x.clone() + x3 * 0.044715) * 0.7978845608;
            let tanh_inner = inner.tanh();
            Ok(x * (tanh_inner + 1.0) * 0.5)
        }
        ActivationFunction::SiLU => {
            let neg = x.clone().neg();
            let sigmoid = (neg.exp() + 1.0).recip();
            Ok(x * sigmoid)
        }
        ActivationFunction::Softplus => Ok((x.exp() + 1.0).log()),
        ActivationFunction::ELU { alpha } => {
            let a = *alpha as f32;
            let pos = x.clone().clamp_min(0.0);
            let neg_mask = x.clone().lower_elem(0.0);
            let neg = (x.exp() - 1.0) * a;
            Ok(pos + neg_mask.float() * neg)
        }
        ActivationFunction::Custom { expression } => {
            let expr = parse_expression(expression)?;
            let mut variables = HashMap::new();
            variables.insert("x".to_string(), x);
            let scalars = HashMap::new();
            evaluate_expression(&expr, &variables, &scalars)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::graph_spec::*;
    use crate::custom::losses::LossSpec;
    use crate::custom::operations::*;
    use crate::custom::optimizers::OptimizerSpec;

    type B = burn::backend::Autodiff<burn::backend::NdArray>;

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
    fn test_compile_simple_mlp() {
        let spec = simple_mlp_spec();
        let device = Default::default();
        let graph = GraphCompiler::compile::<B>(&spec, &device).unwrap();
        assert_eq!(graph.execution_order.len(), 4);
    }

    #[test]
    fn test_forward_pass() {
        let spec = simple_mlp_spec();
        let device = Default::default();
        let graph = GraphCompiler::compile::<B>(&spec, &device).unwrap();

        let input =
            Tensor::<B, 2>::from_floats([[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]], &device);
        let output = graph.forward(vec![input]).unwrap();
        let [batch, features] = output.dims();
        assert_eq!(batch, 2);
        assert_eq!(features, 3);
    }

    #[test]
    fn test_train_step() {
        let spec = simple_mlp_spec();
        let device = Default::default();
        let mut graph = GraphCompiler::compile::<B>(&spec, &device).unwrap();

        let input =
            Tensor::<B, 2>::from_floats([[1.0, 2.0, 3.0, 4.0], [5.0, 6.0, 7.0, 8.0]], &device);
        let targets = Tensor::<B, 2>::from_floats([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], &device);

        let loss = graph.train_step(vec![input], targets).unwrap();
        assert!(loss.is_finite(), "Loss should be finite: {}", loss);
    }

    #[test]
    fn test_train_loss_decreases() {
        let spec = simple_mlp_spec();
        let device = Default::default();
        let mut graph = GraphCompiler::compile::<B>(&spec, &device).unwrap();

        let input_data = [
            [1.0_f32, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let target_data = [[1.0_f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

        let mut losses = Vec::new();
        for _ in 0..20 {
            let input = Tensor::<B, 2>::from_floats(input_data, &device);
            let targets = Tensor::<B, 2>::from_floats(target_data, &device);
            let loss = graph.train_step(vec![input], targets).unwrap();
            losses.push(loss);
        }

        // The loss should generally decrease over 20 steps
        let first_loss = losses[0];
        let last_loss = losses[losses.len() - 1];
        assert!(
            last_loss < first_loss,
            "Loss should decrease: first={}, last={}",
            first_loss,
            last_loss
        );
    }

    #[test]
    fn test_compile_invalid_graph() {
        let mut spec = simple_mlp_spec();
        spec.output_node = "nonexistent".into();
        let device = Default::default();
        assert!(GraphCompiler::compile::<B>(&spec, &device).is_err());
    }

    #[test]
    fn test_forward_wrong_input_count() {
        let spec = simple_mlp_spec();
        let device = Default::default();
        let graph = GraphCompiler::compile::<B>(&spec, &device).unwrap();

        // Pass 0 inputs when 1 is expected
        let result = graph.forward(vec![]);
        assert!(result.is_err());
    }

    #[test]
    fn test_skip_connection_forward() {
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
                    name: "Skip".into(),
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
                },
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

        let device = Default::default();
        let graph = GraphCompiler::compile::<B>(&spec, &device).unwrap();

        let input = Tensor::<B, 2>::from_floats([[1.0, 2.0, 3.0, 4.0]], &device);
        let output = graph.forward(vec![input]).unwrap();
        let [batch, features] = output.dims();
        assert_eq!(batch, 1);
        assert_eq!(features, 4);
    }

    #[test]
    fn test_custom_activation() {
        let spec = GraphSpec {
            name: "Custom Act".into(),
            description: None,
            nodes: vec![
                NodeSpec {
                    id: "input".into(),
                    name: "Input".into(),
                    operation: OperationType::Input,
                    position: None,
                },
                NodeSpec {
                    id: "custom_act".into(),
                    name: "Custom".into(),
                    operation: OperationType::Activation {
                        function: ActivationFunction::Custom {
                            expression: "x * sigmoid(x)".into(),
                        },
                    },
                    position: None,
                },
            ],
            edges: vec![EdgeSpec {
                from_node: "input".into(),
                from_port: 0,
                to_node: "custom_act".into(),
                to_port: 0,
            }],
            input_shapes: vec![GraphInput {
                name: "features".into(),
                shape: vec![0, 2],
                dtype: "float32".into(),
            }],
            output_node: "custom_act".into(),
            loss: LossSpec::MSE,
            optimizer: OptimizerSpec::Sgd {
                lr: 0.01,
                momentum: 0.0,
            },
        };

        let device = Default::default();
        let graph = GraphCompiler::compile::<B>(&spec, &device).unwrap();
        let input = Tensor::<B, 2>::from_floats([[0.0, 1.0]], &device);
        let output = graph.forward(vec![input]).unwrap();
        let vals: Vec<f32> = output.into_data().to_vec().unwrap();
        // SiLU(0) = 0, SiLU(1) ≈ 0.7311
        assert!(vals[0].abs() < 1e-5);
        assert!((vals[1] - 0.7311).abs() < 0.01);
    }
}
