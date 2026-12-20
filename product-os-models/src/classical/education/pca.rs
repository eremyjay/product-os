//! Education content for PCA.

use crate::core::traits::*;

/// Returns education content for PCA (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Principal Component Analysis (PCA)".into(),
        summary: "Linear dimensionality reduction that projects data onto the directions of maximum variance.".into(),
        theory: r#"
## Principal Component Analysis

PCA finds a set of orthogonal axes (principal components) that capture the maximum variance in the data. It projects the data from $d$ dimensions to $k < d$ dimensions while preserving as much information as possible.

### Algorithm

1. Center the data (subtract the mean)
2. Compute the covariance matrix $\Sigma = \frac{1}{n-1}\mathbf{X}^T\mathbf{X}$
3. Compute the eigendecomposition: $\Sigma = \mathbf{V}\Lambda\mathbf{V}^T$
4. Select the top $k$ eigenvectors (those with largest eigenvalues)
5. Project: $\mathbf{Z} = \mathbf{X}\mathbf{V}_k$

### Explained Variance

The proportion of variance explained by component $j$ is:

$$\frac{\lambda_j}{\sum_{i=1}^{d}\lambda_i}$$

### Scree Plot

Plot explained variance ratio vs. number of components. Choose $k$ where the curve levels off ("elbow").

### Connection to SVD

PCA can also be computed via Singular Value Decomposition (SVD) of the centered data matrix, which is numerically more stable.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Center Data".into(), description: "Subtract the mean of each feature to center the data at the origin.".into(), visualization_hint: Some("centered_scatter".into()) },
            EducationStep { title: "Covariance Matrix".into(), description: "Compute the d x d covariance matrix of the centered data.".into(), visualization_hint: Some("covariance_heatmap".into()) },
            EducationStep { title: "Eigendecomposition".into(), description: "Find eigenvectors (directions) and eigenvalues (variances) of the covariance matrix.".into(), visualization_hint: Some("eigenvector_arrows".into()) },
            EducationStep { title: "Project".into(), description: "Project data onto the top k eigenvectors to get a lower-dimensional representation.".into(), visualization_hint: Some("projection_2d".into()) },
        ],
        use_cases: vec![
            "Dimensionality reduction before training ML models".into(),
            "Data visualization (project to 2D/3D)".into(),
            "Noise reduction".into(),
            "Feature extraction and compression".into(),
        ],
        limitations: vec![
            "Only captures linear relationships".into(),
            "Sensitive to feature scaling (standardize first)".into(),
            "Components are hard to interpret in terms of original features".into(),
            "Not suitable for categorical data".into(),
        ],
        key_formulas: vec![
            Formula { name: "Covariance Matrix".into(), latex: r"\Sigma = \frac{1}{n-1}\mathbf{X}^T\mathbf{X}".into(), description: "Matrix of feature covariances".into() },
            Formula { name: "Eigendecomposition".into(), latex: r"\Sigma\mathbf{v} = \lambda\mathbf{v}".into(), description: "Eigenvector equation".into() },
            Formula { name: "Projection".into(), latex: r"\mathbf{z}_i = \mathbf{V}_k^T(\mathbf{x}_i - \boldsymbol{\mu})".into(), description: "Project centered data onto top k components".into() },
            Formula { name: "Explained Variance Ratio".into(), latex: r"\frac{\lambda_j}{\sum_i \lambda_i}".into(), description: "Proportion of variance captured by component j".into() },
        ],
        references: vec![
            Reference { title: "Introduction to Statistical Learning (Ch. 12.2)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Always standardize features before PCA — otherwise high-variance features dominate the components".into(),
            "Use the explained variance ratio to decide how many components to keep (e.g. 95% total variance)".into(),
            "The scree plot (eigenvalue vs. component number) helps identify the elbow point for choosing k".into(),
            "Fit PCA only on training data, then apply the same transformation to test data to avoid data leakage".into(),
            "PCA is unsupervised — if you need class-discriminative dimensions, consider LDA instead".into(),
        ],
    }
}
