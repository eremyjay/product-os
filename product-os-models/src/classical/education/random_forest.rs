//! Education content for Random Forest.

use crate::core::traits::*;

/// Returns education content for Random Forest (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Random Forest".into(),
        summary: "An ensemble of decision trees trained on bootstrap samples with random feature subsets.".into(),
        theory: r#"
## Random Forest

Random Forest is an **ensemble method** that builds many decision trees and aggregates their predictions. It combines **bagging** (bootstrap aggregation) with **feature randomness** to produce a powerful, low-variance predictor.

### Bagging

Each tree is trained on a bootstrap sample (random sample with replacement) of the training data. This reduces variance compared to a single tree.

### Feature Randomness

At each split, only a random subset of $m$ features (out of $p$ total) is considered. Typical choices:
- Classification: $m = \sqrt{p}$
- Regression: $m = p/3$

### Aggregation

- **Classification**: Majority vote across all trees.
- **Regression**: Average prediction across all trees.

### Out-of-Bag Error

Each tree is trained on ~63% of the data. The remaining ~37% (out-of-bag samples) can be used for unbiased error estimation without a separate validation set.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Bootstrap".into(), description: "For each tree, draw a bootstrap sample of size n from the training data.".into(), visualization_hint: Some("bootstrap_samples".into()) },
            EducationStep { title: "Grow Tree".into(), description: "Build a decision tree, at each split considering only a random subset of features.".into(), visualization_hint: Some("tree_structure".into()) },
            EducationStep { title: "Repeat".into(), description: "Build n_estimators trees independently (can be parallelized).".into(), visualization_hint: Some("ensemble_grid".into()) },
            EducationStep { title: "Aggregate".into(), description: "For prediction, aggregate results across all trees (vote or average).".into(), visualization_hint: Some("ensemble_prediction".into()) },
        ],
        use_cases: vec![
            "General-purpose classification and regression".into(),
            "Feature importance estimation".into(),
            "Handling high-dimensional data".into(),
            "Robust to outliers and noisy features".into(),
        ],
        limitations: vec![
            "Less interpretable than a single decision tree".into(),
            "Can be slow for very large datasets with many trees".into(),
            "Memory-intensive (stores all trees)".into(),
            "May not perform well on very high-dimensional sparse data".into(),
        ],
        key_formulas: vec![
            Formula { name: "Classification".into(), latex: r"\hat{y} = \text{mode}(h_1(\mathbf{x}), ..., h_B(\mathbf{x}))".into(), description: "Majority vote of B trees".into() },
            Formula { name: "Regression".into(), latex: r"\hat{y} = \frac{1}{B}\sum_{b=1}^{B} h_b(\mathbf{x})".into(), description: "Average prediction of B trees".into() },
            Formula { name: "OOB Error".into(), latex: r"\text{OOB} = \frac{1}{n}\sum_{i=1}^{n} L(y_i, \hat{y}_i^{OOB})".into(), description: "Out-of-bag error estimate".into() },
        ],
        references: vec![
            Reference { title: "Random Forests".into(), url: Some("https://link.springer.com/article/10.1023/A:1010933404324".into()), authors: Some("Leo Breiman (2001)".into()) },
            Reference { title: "Introduction to Statistical Learning (Ch. 8.2)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Start with 100-500 trees (n_estimators) — more trees reduce variance but increase training time".into(),
            "Feature scaling is not required since each tree uses axis-aligned splits".into(),
            "Use the out-of-bag (OOB) error estimate to evaluate without a separate validation set".into(),
            "Tune max_features (sqrt for classification, n/3 for regression) to control tree correlation".into(),
            "For imbalanced classes, use class_weight='balanced' to adjust for class frequency".into(),
        ],
    }
}
