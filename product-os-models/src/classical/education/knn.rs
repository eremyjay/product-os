//! Education content for K-Nearest Neighbours.

use crate::core::traits::*;

/// Returns education content for K-Nearest Neighbours (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "K-Nearest Neighbours (KNN)".into(),
        summary: "Non-parametric algorithm that predicts based on the majority vote (or average) of the k closest training examples.".into(),
        theory: r#"
## K-Nearest Neighbours

KNN is a **non-parametric**, **lazy learning** algorithm. It stores the entire training dataset and makes predictions by finding the $k$ most similar training examples.

### Distance Metrics

- **Euclidean**: $d(\mathbf{x}, \mathbf{x'}) = \sqrt{\sum_j (x_j - x'_j)^2}$
- **Manhattan**: $d(\mathbf{x}, \mathbf{x'}) = \sum_j |x_j - x'_j|$
- **Cosine**: $d(\mathbf{x}, \mathbf{x'}) = 1 - \frac{\mathbf{x} \cdot \mathbf{x'}}{\|\mathbf{x}\|\|\mathbf{x'}\|}$

### Classification

Predict the majority class among the $k$ nearest neighbours.

### Regression

Predict the mean (or weighted mean) of the target values of the $k$ nearest neighbours.

### Curse of Dimensionality

In high dimensions, all points tend to be equidistant, making distance-based methods less effective. Feature selection or dimensionality reduction (PCA) helps.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Store Training Data".into(), description: "KNN is a lazy learner: no model is built during training. The entire dataset is stored.".into(), visualization_hint: None },
            EducationStep { title: "Compute Distances".into(), description: "For a new point, compute the distance to every training point.".into(), visualization_hint: Some("distance_visualization".into()) },
            EducationStep { title: "Find K Nearest".into(), description: "Select the k training points with the smallest distances.".into(), visualization_hint: Some("knn_region".into()) },
            EducationStep { title: "Predict".into(), description: "Classification: majority vote. Regression: average of k neighbours' targets.".into(), visualization_hint: Some("knn_decision_boundary".into()) },
        ],
        use_cases: vec![
            "Recommendation systems (collaborative filtering)".into(),
            "Image classification (with good features)".into(),
            "Imputation of missing values".into(),
            "Anomaly detection".into(),
        ],
        limitations: vec![
            "Slow prediction for large datasets (O(n) per query)".into(),
            "Sensitive to feature scaling (distances are affected)".into(),
            "Curse of dimensionality in high-dimensional spaces".into(),
            "Must store entire training set (high memory usage)".into(),
            "Sensitive to noisy data and outliers".into(),
        ],
        key_formulas: vec![
            Formula { name: "Euclidean Distance".into(), latex: r"d(\mathbf{x}, \mathbf{x'}) = \sqrt{\sum_{j=1}^{d} (x_j - x'_j)^2}".into(), description: "L2 distance between two points".into() },
            Formula { name: "KNN Classification".into(), latex: r"\hat{y} = \text{mode}(\{y_i : i \in N_k(\mathbf{x})\})".into(), description: "Majority vote among k nearest neighbours".into() },
            Formula { name: "KNN Regression".into(), latex: r"\hat{y} = \frac{1}{k}\sum_{i \in N_k(\mathbf{x})} y_i".into(), description: "Average of k nearest neighbours' targets".into() },
        ],
        references: vec![
            Reference { title: "Introduction to Statistical Learning (Ch. 2.2.3)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Always standardize features — KNN uses distance metrics that are sensitive to feature scaling".into(),
            "Choose k using cross-validation; small k overfits, large k underfits".into(),
            "For high-dimensional data, apply PCA or feature selection first to mitigate the curse of dimensionality".into(),
            "Use weighted KNN (weight by inverse distance) for better performance with uneven cluster densities".into(),
            "KNN stores the entire training set, so consider dataset size when memory is limited".into(),
        ],
    }
}
