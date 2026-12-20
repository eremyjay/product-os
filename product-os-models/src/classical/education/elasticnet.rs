//! Education content for ElasticNet.

use crate::core::traits::*;

/// Returns education content for ElasticNet (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "ElasticNet".into(),
        summary: "Linear regression with combined L1 (Lasso) and L2 (Ridge) regularization, solved via coordinate descent.".into(),
        theory: r#"
## ElasticNet Regression

ElasticNet combines L1 (Lasso) and L2 (Ridge) regularization penalties:

$$\min_{\mathbf{w}} \frac{1}{2n}\sum_{i=1}^{n}(y_i - \mathbf{w}^T\mathbf{x}_i)^2 + \alpha\left[\rho\|\mathbf{w}\|_1 + \frac{1-\rho}{2}\|\mathbf{w}\|_2^2\right]$$

where:
- $\alpha$ controls overall regularization strength
- $\rho$ (`l1_ratio`) controls the mix between L1 and L2

### L1 (Lasso) Effect
- Produces **sparse** models (drives some weights to exactly zero)
- Automatic feature selection

### L2 (Ridge) Effect
- Shrinks all weights towards zero but rarely to exactly zero
- Handles multicollinearity well

### Coordinate Descent

ElasticNet is typically solved using coordinate descent: optimize one weight at a time while holding others fixed. The update rule uses the **soft-thresholding operator**.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Center Data".into(), description: "Subtract the mean from each feature and the target.".into(), visualization_hint: None },
            EducationStep { title: "Coordinate Descent".into(), description: "For each feature, compute the optimal weight using the soft-thresholding operator.".into(), visualization_hint: Some("regularization_path".into()) },
            EducationStep { title: "Iterate".into(), description: "Cycle through all features until convergence.".into(), visualization_hint: Some("convergence_plot".into()) },
            EducationStep { title: "Evaluate".into(), description: "Compute MSE, R-squared, and count non-zero coefficients.".into(), visualization_hint: Some("coefficient_plot".into()) },
        ],
        use_cases: vec![
            "High-dimensional regression with many features".into(),
            "Feature selection (sparse models)".into(),
            "When features are correlated (multicollinearity)".into(),
            "Genomics, NLP, and other wide-data applications".into(),
        ],
        limitations: vec![
            "Assumes linear relationship".into(),
            "Requires tuning alpha and l1_ratio via cross-validation".into(),
            "Coordinate descent can be slow for very large datasets".into(),
        ],
        key_formulas: vec![
            Formula { name: "ElasticNet Objective".into(), latex: r"\frac{1}{2n}\|\mathbf{y} - \mathbf{Xw}\|_2^2 + \alpha\rho\|\mathbf{w}\|_1 + \frac{\alpha(1-\rho)}{2}\|\mathbf{w}\|_2^2".into(), description: "Combined L1 + L2 penalized regression".into() },
            Formula { name: "Soft-Thresholding".into(), latex: r"S(\rho, \lambda) = \text{sign}(\rho)\max(|\rho| - \lambda, 0)".into(), description: "Proximal operator for L1 penalty".into() },
        ],
        references: vec![
            Reference { title: "Regularization and Variable Selection via the Elastic Net".into(), url: None, authors: Some("Zou, Hastie (2005)".into()) },
        ],
        training_tips: vec![
            "Standardize features before training — regularization penalizes large weights, so scale matters".into(),
            "Use cross-validation to tune both alpha (strength) and l1_ratio (L1 vs L2 mix)".into(),
            "Set l1_ratio close to 1.0 for feature selection (Lasso-like) or close to 0.0 for Ridge-like regularization".into(),
            "Start with a regularization path (varying alpha) to understand which features survive at different strengths".into(),
            "ElasticNet is especially useful when features are correlated, where pure Lasso tends to select only one from a group".into(),
        ],
    }
}
