//! Education content for t-SNE.

use crate::core::traits::*;

/// Returns education content for t-SNE (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "t-SNE".into(),
        summary: "Non-linear dimensionality reduction that preserves local structure using Student-t distribution.".into(),
        theory: r#"
## t-SNE

t-Distributed Stochastic Neighbor Embedding (t-SNE) is a non-linear dimensionality reduction technique that preserves local neighbourhood structure.

### High-Dimensional Affinities

$$p_{j|i} = \frac{\exp(-\|\mathbf{x}_i - \mathbf{x}_j\|^2 / 2\sigma_i^2)}{\sum_{k \neq i} \exp(-\|\mathbf{x}_i - \mathbf{x}_k\|^2 / 2\sigma_i^2)}$$

The bandwidth $\sigma_i$ is set so that the perplexity matches a target (e.g. 30).

### Low-Dimensional Affinities (Student-t)

$$q_{ij} = \frac{(1 + \|\mathbf{y}_i - \mathbf{y}_j\|^2)^{-1}}{\sum_{k \neq l} (1 + \|\mathbf{y}_k - \mathbf{y}_l\|^2)^{-1}}$$

The heavy tails of the Student-t distribution allow moderate distances to be represented as large gaps, reducing crowding.

### Optimization

Minimize KL divergence between $p$ and $q$ via gradient descent with momentum.
"#.into(),
        how_it_works: vec![
            EducationStep {
                title: "Perplexity".into(),
                description: "Set bandwidth so each point has ~perplexity effective neighbours.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Affinities".into(),
                description: "Compute pairwise Gaussian affinities in high dimension.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Optimize".into(),
                description: "Gradient descent to match low-dim Student-t affinities to high-dim affinities.".into(),
                visualization_hint: Some("embedding_evolution".into()),
            },
        ],
        use_cases: vec![
            "Visualisation of high-dimensional data".into(),
            "Exploratory data analysis".into(),
            "Cluster visualisation".into(),
        ],
        limitations: vec![
            "Computational cost O(n²)".into(),
            "Does not preserve global structure".into(),
            "No out-of-sample extension (transductive)".into(),
            "Sensitive to perplexity".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "High-dim affinity".into(),
                latex: r"p_{j|i} \propto \exp(-\|\mathbf{x}_i - \mathbf{x}_j\|^2 / 2\sigma^2)".into(),
                description: "Gaussian kernel".into(),
            },
            Formula {
                name: "Low-dim affinity".into(),
                latex: r"q_{ij} \propto (1 + \|\mathbf{y}_i - \mathbf{y}_j\|^2)^{-1}".into(),
                description: "Student-t kernel".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Visualizing Data using t-SNE".into(),
                url: None,
                authors: Some("van der Maaten, Hinton (2008)".into()),
            },
        ],
        training_tips: vec![
            "Perplexity 5-50 typical; 30 is a good default".into(),
            "Standardize features before running t-SNE".into(),
        ],
    }
}
