//! Education content for Bayesian Regression.

use crate::core::traits::*;

/// Returns education content for Bayesian Linear and Logistic Regression.
pub fn education() -> EducationContent {
    EducationContent {
        title: "Bayesian Regression".into(),
        summary: "Linear and logistic regression with Bayesian inference for uncertainty quantification.".into(),
        theory: r#"
## Bayesian Linear Regression

Uses a **conjugate Normal-Inverse-Gamma prior** on weights and noise variance. The posterior is analytically tractable.

### Prior

$$\mathbf{w} \sim \mathcal{N}(0, \alpha^{-1} I), \quad \sigma^2 \sim \text{InvGamma}(a, b)$$

### Posterior

$$\mathbf{w} | \mathbf{X}, \mathbf{y}, \sigma^2 \sim \mathcal{N}(\boldsymbol{\mu}_n, \boldsymbol{\Sigma}_n)$$

where $\boldsymbol{\Sigma}_n^{-1} = \alpha I + \sigma^{-2} \mathbf{X}^T \mathbf{X}$ and $\boldsymbol{\mu}_n = \boldsymbol{\Sigma}_n \sigma^{-2} \mathbf{X}^T \mathbf{y}$.

### Predictive Distribution

Predictions have a posterior predictive distribution (Student-t) giving uncertainty intervals.

## Bayesian Logistic Regression

Uses **Laplace approximation** to approximate the posterior:

1. Find MAP estimate (weights that maximise posterior)
2. Approximate posterior as Gaussian around MAP with covariance = inverse Hessian.

### Uncertainty

The Hessian diagonal gives per-feature uncertainty; larger values = less uncertainty.
"#.into(),
        how_it_works: vec![
            EducationStep {
                title: "Prior".into(),
                description: "Specify prior on weights (e.g. Gaussian with precision).".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Posterior".into(),
                description: "Update posterior given data (conjugate for linear).".into(),
                visualization_hint: None,
            },
            EducationStep {
                title: "Predict".into(),
                description: "Use posterior mean for point prediction; full posterior for uncertainty.".into(),
                visualization_hint: Some("uncertainty_plot".into()),
            },
        ],
        use_cases: vec![
            "Uncertainty quantification".into(),
            "Small data regimes".into(),
            "Active learning".into(),
        ],
        limitations: vec![
            "Linear/Laplace approximation for logistic".into(),
            "Prior choice affects results".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Posterior".into(),
                latex: r"p(\mathbf{w}|\mathbf{X},\mathbf{y}) \propto p(\mathbf{y}|\mathbf{X},\mathbf{w}) p(\mathbf{w})".into(),
                description: "Bayes rule".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Pattern Recognition and Machine Learning".into(),
                url: None,
                authors: Some("Bishop (2006)".into()),
            },
        ],
        training_tips: vec![
            "prior_precision: larger = stronger regularization".into(),
            "Standardize features for stable inference".into(),
        ],
    }
}
