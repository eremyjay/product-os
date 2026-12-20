//! Educational content for the Multi-Layer Perceptron (MLP).
//!
//! Covers perceptrons, backpropagation, activation functions, and the
//! universal approximation theorem.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the MLP model kind.
pub fn mlp_education() -> EducationContent {
    EducationContent {
        title: "Multi-Layer Perceptron (MLP)".into(),
        summary: "A feedforward neural network with one or more hidden layers, \
                  capable of learning non-linear relationships through backpropagation."
            .into(),
        theory: r#"## Multi-Layer Perceptron

An MLP consists of an input layer, one or more hidden layers, and an output layer.
Each layer is **fully connected** (dense) to the next -- every neuron in one layer
connects to every neuron in the following layer.

### Forward Pass

For a network with $L$ layers, the forward pass computes:

$$\mathbf{h}_0 = \mathbf{x}$$
$$\mathbf{z}_l = \mathbf{W}_l \mathbf{h}_{l-1} + \mathbf{b}_l$$
$$\mathbf{h}_l = \sigma(\mathbf{z}_l)$$
$$\hat{y} = \mathbf{h}_L$$

where $\sigma$ is the activation function (ReLU, Sigmoid, Tanh, GELU, etc.).

### Backpropagation

Weights are updated using gradient descent and the chain rule:

$$\frac{\partial \mathcal{L}}{\partial \mathbf{W}_l} = \frac{\partial \mathcal{L}}{\partial \mathbf{z}_l} \mathbf{h}_{l-1}^T$$

The gradient flows backward through the network, updating weights in each layer
to minimise the loss function $\mathcal{L}$.

### Activation Functions

The choice of activation function significantly impacts training dynamics:

- **ReLU** $\max(0, x)$: Most popular, avoids vanishing gradients for positive inputs
- **LeakyReLU**: Like ReLU but with a small slope for negative inputs
- **Sigmoid** $\frac{1}{1 + e^{-x}}$: Outputs in $(0, 1)$, can cause vanishing gradients
- **Tanh**: Outputs in $(-1, 1)$, zero-centred but can still vanish
- **GELU**: Smooth approximation of ReLU, popular in Transformers
- **SiLU/Swish** $x \cdot \sigma(x)$: Self-gated, smooth, non-monotonic

### Universal Approximation Theorem

A feedforward network with a single hidden layer containing a finite number of
neurons can approximate any continuous function on compact subsets of $\mathbb{R}^n$,
given a suitable activation function. In practice, deeper networks with fewer
neurons per layer tend to generalise better than very wide shallow networks.

### Regularisation

MLPs are prone to overfitting, especially on small datasets. Common techniques:

- **Dropout**: Randomly zero out neurons during training (typically 10-50%)
- **Batch Normalisation**: Normalise layer inputs to stabilise training
- **Weight Decay** (L2 regularisation): Penalise large weights
- **Early Stopping**: Halt training when validation loss stops improving
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Input Layer".into(),
                description: "Features are fed into the network as a vector. \
                              Each feature corresponds to one input neuron."
                    .into(),
                visualization_hint: Some("network_diagram".into()),
            },
            EducationStep {
                title: "Hidden Layers".into(),
                description: "Each hidden layer applies a linear transformation \
                              (weights + bias) followed by a non-linear activation \
                              function. Multiple layers allow the network to learn \
                              hierarchical representations."
                    .into(),
                visualization_hint: Some("activation_plot".into()),
            },
            EducationStep {
                title: "Forward Pass".into(),
                description: "Data flows forward through each layer. At each layer, \
                              z = Wx + b is computed, then the activation function is \
                              applied: h = σ(z)."
                    .into(),
                visualization_hint: Some("forward_animation".into()),
            },
            EducationStep {
                title: "Loss Computation".into(),
                description: "The output is compared to the target using a loss function: \
                              cross-entropy for classification or MSE for regression."
                    .into(),
                visualization_hint: Some("loss_curve".into()),
            },
            EducationStep {
                title: "Backpropagation".into(),
                description: "Gradients of the loss w.r.t. each weight are computed \
                              using the chain rule, flowing backward through the network."
                    .into(),
                visualization_hint: Some("gradient_flow".into()),
            },
            EducationStep {
                title: "Weight Update".into(),
                description: "Weights are updated in the direction that reduces the \
                              loss: W ← W - η · ∂L/∂W, where η is the learning rate."
                    .into(),
                visualization_hint: Some("optimizer_step".into()),
            },
        ],
        use_cases: vec![
            "Tabular data classification and regression".into(),
            "Feature learning from structured data".into(),
            "Baseline deep learning model for comparison".into(),
            "Non-linear function approximation".into(),
            "Multi-class and multi-label classification".into(),
        ],
        limitations: vec![
            "Not suitable for spatial data (use CNNs instead)".into(),
            "Not suitable for sequential data (use RNNs/Transformers instead)".into(),
            "Can overfit on small datasets without regularisation".into(),
            "Requires numerical input (categorical data must be encoded)".into(),
            "Does not capture feature interactions as naturally as tree-based models".into(),
            "Training can be slow without GPU acceleration".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Forward Pass".into(),
                latex: r"\mathbf{h}_l = \sigma(\mathbf{W}_l \mathbf{h}_{l-1} + \mathbf{b}_l)".into(),
                description: "Each layer transforms the previous layer's output through \
                              a linear transformation and activation function."
                    .into(),
            },
            Formula {
                name: "Cross-Entropy Loss".into(),
                latex: r"\mathcal{L} = -\frac{1}{N}\sum_{i=1}^{N}\sum_{c=1}^{C} y_{i,c} \log(\hat{y}_{i,c})".into(),
                description: "Loss function for classification: measures the divergence \
                              between predicted probabilities and true class labels."
                    .into(),
            },
            Formula {
                name: "Mean Squared Error".into(),
                latex: r"\mathcal{L} = \frac{1}{N}\sum_{i=1}^{N}(y_i - \hat{y}_i)^2".into(),
                description: "Loss function for regression: measures the average squared \
                              difference between predictions and targets."
                    .into(),
            },
            Formula {
                name: "Gradient Descent Update".into(),
                latex: r"\mathbf{W} \leftarrow \mathbf{W} - \eta \frac{\partial \mathcal{L}}{\partial \mathbf{W}}".into(),
                description: "Weight update rule: move weights in the direction that \
                              minimises the loss, scaled by the learning rate η."
                    .into(),
            },
            Formula {
                name: "Universal Approximation".into(),
                latex: r"\forall \epsilon > 0,\ \exists\ f_{NN}: \|f_{NN}(\mathbf{x}) - f(\mathbf{x})\| < \epsilon".into(),
                description: "A neural network with sufficient width can approximate \
                              any continuous function to arbitrary precision."
                    .into(),
            },
        ],
        references: vec![
            Reference {
                title: "Deep Learning (Goodfellow, Bengio, Courville)".into(),
                url: Some("https://www.deeplearningbook.org/".into()),
                authors: Some("Ian Goodfellow, Yoshua Bengio, Aaron Courville".into()),
            },
            Reference {
                title: "Approximation by Superpositions of a Sigmoidal Function".into(),
                url: Some("https://doi.org/10.1007/BF02551274".into()),
                authors: Some("George Cybenko".into()),
            },
            Reference {
                title: "Rectified Linear Units Improve Restricted Boltzmann Machines".into(),
                url: Some("https://www.cs.toronto.edu/~fritz/absps/reluICML.pdf".into()),
                authors: Some("Vinod Nair, Geoffrey E. Hinton".into()),
            },
            Reference {
                title: "Adam: A Method for Stochastic Optimization".into(),
                url: Some("https://arxiv.org/abs/1412.6980".into()),
                authors: Some("Diederik P. Kingma, Jimmy Ba".into()),
            },
            Reference {
                title: "Dropout: A Simple Way to Prevent Neural Networks from Overfitting".into(),
                url: Some("https://jmlr.org/papers/v15/srivastava14a.html".into()),
                authors: Some("Nitish Srivastava et al.".into()),
            },
        ],
        training_tips: vec![
            "Normalize or standardize input features — MLPs are sensitive to feature scaling".into(),
            "Start with 1-2 hidden layers and increase depth only if underfitting".into(),
            "Use ReLU activation by default; switch to GELU or SiLU for Transformer-like performance".into(),
            "Apply dropout (0.1-0.5) between hidden layers to prevent overfitting".into(),
            "Use the Adam optimizer with a learning rate around 1e-3 as a reliable starting point".into(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mlp_education_content() {
        let edu = mlp_education();
        assert_eq!(edu.title, "Multi-Layer Perceptron (MLP)");
        assert!(!edu.summary.is_empty());
        assert!(!edu.theory.is_empty());
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.use_cases.is_empty());
        assert!(!edu.limitations.is_empty());
        assert!(!edu.key_formulas.is_empty());
        assert!(!edu.references.is_empty());
    }

    #[test]
    fn test_mlp_education_has_key_topics() {
        let edu = mlp_education();
        assert!(edu.theory.contains("Universal Approximation"));
        assert!(edu.theory.contains("Backpropagation"));
        assert!(edu.theory.contains("ReLU"));
        assert!(edu.theory.contains("Dropout"));
    }

    #[test]
    fn test_mlp_education_formulas() {
        let edu = mlp_education();
        assert!(edu.key_formulas.len() >= 4);
        let formula_names: Vec<&str> = edu.key_formulas.iter().map(|f| f.name.as_str()).collect();
        assert!(formula_names.contains(&"Forward Pass"));
        assert!(formula_names.contains(&"Cross-Entropy Loss"));
        assert!(formula_names.contains(&"Gradient Descent Update"));
    }

    #[test]
    fn test_mlp_education_references() {
        let edu = mlp_education();
        assert!(edu.references.len() >= 3);
        let has_goodfellow = edu
            .references
            .iter()
            .any(|r| r.title.contains("Deep Learning"));
        assert!(has_goodfellow, "Should reference Goodfellow et al.");
    }
}
