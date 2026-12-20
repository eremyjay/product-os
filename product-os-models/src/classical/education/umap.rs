//! Education content for UMAP.

use crate::core::traits::*;

/// Returns education content for UMAP (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "UMAP".into(),
        summary: "Uniform Manifold Approximation and Projection: preserves both local and global structure.".into(),
        theory: r#"
## UMAP

UMAP (Uniform Manifold Approximation and Projection) is a manifold learning technique for dimensionality reduction that preserves both local and global structure.

### Fuzzy Simplicial Sets

1. **k-NN graph**: For each point, find k nearest neighbours
2. **Fuzzy simplicial set**: Define high-dim probabilities using smooth nearest-neighbour distances
3. **Low-dim representation**: Optimise embedding to match the fuzzy simplicial set via cross-entropy

### Cross-Entropy Loss

$$C = \sum_{i \neq j} \left[ p_{ij} \log \frac{p_{ij}}{q_{ij}} + (1-p_{ij}) \log \frac{1-p_{ij}}{1-q_{ij}} \right]$$

where $p_{ij}$ is the high-dimensional affinity and $q_{ij}$ is the low-dimensional affinity (similar to t-SNE but with different kernel).

### Parameters

- **n_neighbors**: Controls local vs global structure (larger = more global)
- **min_dist**: Minimum distance in low-dim space (0 = tight clusters, 1 = spread out)
"#.into(),
        how_it_works: vec![
            EducationStep {
                title: "k-NN Graph".into(),
                description: "Build neighbourhood graph from k nearest neighbours.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Fuzzy Simplicial Set".into(),
                description: "Convert distances to fuzzy membership probabilities.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Optimise".into(),
                description: "SGD with cross-entropy loss to match high-dim and low-dim affinities.".into(),
                visualization_hint: Some("embedding".into()),
            },
        ],
        use_cases: vec![
            "Visualisation (alternative to t-SNE)".into(),
            "Preprocessing for clustering".into(),
            "Feature learning".into(),
        ],
        limitations: vec![
            "Sensitive to n_neighbors and min_dist".into(),
            "Computational cost for large n".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "High-dim affinity".into(),
                latex: r"p_{j|i} \propto \exp(-d_{ij}/\sigma_i)".into(),
                description: "Smooth k-NN distance".into(),
            },
            Formula {
                name: "Cross-Entropy".into(),
                latex: r"C = \sum p \log(p/q) + (1-p)\log((1-p)/(1-q))".into(),
                description: "Loss function".into(),
            },
        ],
        references: vec![
            Reference {
                title: "UMAP: Uniform Manifold Approximation and Projection".into(),
                url: None,
                authors: Some("McInnes, Healy, Melville (2018)".into()),
            },
        ],
        training_tips: vec![
            "n_neighbors 15-50 typical".into(),
            "min_dist 0.1 for tighter clusters".into(),
        ],
    }
}
