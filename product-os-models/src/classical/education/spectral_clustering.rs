//! Education content for Spectral Clustering.

use crate::core::traits::*;

/// Returns education content for Spectral Clustering (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Spectral Clustering".into(),
        summary: "Clustering via the spectrum of a similarity graph. Captures non-convex cluster shapes.".into(),
        theory: r#"
## Spectral Clustering

Spectral clustering treats clustering as a graph partitioning problem. It uses the eigenvectors of the graph Laplacian to embed data in a space where clusters are more separable.

### Algorithm

1. **Similarity matrix**: Build $W$ using RBF kernel $W_{ij} = \exp(-\gamma \|x_i - x_j\|^2)$
2. **Graph Laplacian**: Compute $L = D - W$ (unnormalised) or normalised Laplacian
3. **Eigenvectors**: Extract the $k$ smallest eigenvectors of $L$
4. **K-Means**: Run K-Means on the rows of the eigenvector matrix

### Why It Works

The eigenvectors of the Laplacian encode the structure of the similarity graph. Points in the same cluster have similar eigenvector coordinates, so K-Means in this space finds the clusters.

### RBF Kernel

$$\kappa(x_i, x_j) = \exp\left(-\gamma \|x_i - x_j\|^2\right)$$

Larger $\gamma$ gives a more local neighbourhood; smaller $\gamma$ gives a more global view.
"#.into(),
        how_it_works: vec![
            EducationStep {
                title: "Similarity Graph".into(),
                description: "Build affinity matrix using RBF kernel between all pairs of points.".into(),
                visualization_hint: Some("affinity_matrix".into()),
            },
            EducationStep {
                title: "Laplacian".into(),
                description: "Compute graph Laplacian from the affinity matrix.".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Eigenvectors".into(),
                description: "Extract top-k eigenvectors via power iteration.".into(),
                visualization_hint: Some("eigenvector_embedding".into()),
            },
            EducationStep {
                title: "K-Means".into(),
                description: "Cluster the embedded points using K-Means.".into(),
                visualization_hint: Some("clusters".into()),
            },
        ],
        use_cases: vec![
            "Image segmentation".into(),
            "Community detection in networks".into(),
            "Non-convex cluster shapes".into(),
            "Manifold-structured data".into(),
        ],
        limitations: vec![
            "Computational cost O(n²) or O(n³) for large n".into(),
            "Sensitive to kernel width (gamma)".into(),
            "Requires specifying number of clusters".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "RBF Kernel".into(),
                latex: r"W_{ij} = \exp(-\gamma \|x_i - x_j\|^2)".into(),
                description: "Gaussian similarity".into(),
            },
            Formula {
                name: "Graph Laplacian".into(),
                latex: r"L = D - W".into(),
                description: "D is degree matrix".into(),
            },
        ],
        references: vec![
            Reference {
                title: "On Spectral Clustering: Analysis and an algorithm".into(),
                url: None,
                authors: Some("Ng, Jordan, Weiss (2002)".into()),
            },
        ],
        training_tips: vec![
            "Tune gamma: small gamma = global structure, large gamma = local structure".into(),
            "Standardize features before clustering".into(),
        ],
    }
}
