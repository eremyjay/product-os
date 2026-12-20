//! Education content for Gaussian Mixture Models.

use crate::core::traits::*;

/// Returns education content for Gaussian Mixture Models (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Gaussian Mixture Model (GMM)".into(),
        summary: "A probabilistic model that represents data as a mixture of multiple Gaussian distributions, enabling soft clustering.".into(),
        theory: r#"
## Gaussian Mixture Models

A GMM assumes the data is generated from a mixture of $K$ Gaussian distributions:

$$p(\mathbf{x}) = \sum_{k=1}^{K} \pi_k \mathcal{N}(\mathbf{x}|\boldsymbol{\mu}_k, \Sigma_k)$$

where $\pi_k$ are mixing weights ($\sum_k \pi_k = 1$), $\boldsymbol{\mu}_k$ are means, and $\Sigma_k$ are covariance matrices.

### Expectation-Maximization (EM) Algorithm

Since we don't know which Gaussian generated each point, we use EM:

**E-Step**: Compute the responsibility (posterior probability) that component $k$ generated point $i$:

$$r_{ik} = \frac{\pi_k \mathcal{N}(\mathbf{x}_i|\boldsymbol{\mu}_k, \Sigma_k)}{\sum_j \pi_j \mathcal{N}(\mathbf{x}_i|\boldsymbol{\mu}_j, \Sigma_j)}$$

**M-Step**: Update parameters using the responsibilities:

$$\boldsymbol{\mu}_k = \frac{\sum_i r_{ik}\mathbf{x}_i}{\sum_i r_{ik}}, \quad \pi_k = \frac{\sum_i r_{ik}}{n}$$

### Model Selection

Use BIC (Bayesian Information Criterion) or AIC (Akaike Information Criterion) to choose the number of components:

$$\text{BIC} = k\ln(n) - 2\ln(\hat{L}), \quad \text{AIC} = 2k - 2\ln(\hat{L})$$

Lower BIC/AIC indicates a better model (balancing fit and complexity).
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Initialize".into(), description: "Set initial means, covariances, and mixing weights (e.g., from K-Means).".into(), visualization_hint: Some("initial_gaussians".into()) },
            EducationStep { title: "E-Step".into(), description: "Compute responsibility of each Gaussian for each data point (soft assignment).".into(), visualization_hint: Some("responsibility_plot".into()) },
            EducationStep { title: "M-Step".into(), description: "Update means, covariances, and weights using weighted statistics.".into(), visualization_hint: Some("updated_gaussians".into()) },
            EducationStep { title: "Converge".into(), description: "Repeat E-M steps until the log-likelihood converges.".into(), visualization_hint: Some("log_likelihood_plot".into()) },
        ],
        use_cases: vec![
            "Soft clustering (probabilistic membership)".into(),
            "Density estimation".into(),
            "Anomaly detection (low-probability regions)".into(),
            "Speaker recognition and audio segmentation".into(),
        ],
        limitations: vec![
            "Sensitive to initialization".into(),
            "Can converge to local optima".into(),
            "Number of components must be specified or selected via BIC/AIC".into(),
            "Full covariance matrices require O(d^2) parameters per component".into(),
            "EM can be slow for large datasets".into(),
        ],
        key_formulas: vec![
            Formula { name: "Mixture Density".into(), latex: r"p(\mathbf{x}) = \sum_{k=1}^{K}\pi_k\mathcal{N}(\mathbf{x}|\boldsymbol{\mu}_k, \Sigma_k)".into(), description: "Weighted sum of Gaussian components".into() },
            Formula { name: "Responsibility".into(), latex: r"r_{ik} = \frac{\pi_k\mathcal{N}(\mathbf{x}_i|\boldsymbol{\mu}_k,\Sigma_k)}{\sum_j\pi_j\mathcal{N}(\mathbf{x}_i|\boldsymbol{\mu}_j,\Sigma_j)}".into(), description: "Posterior probability of component k for point i".into() },
            Formula { name: "BIC".into(), latex: r"\text{BIC} = k\ln(n) - 2\ln(\hat{L})".into(), description: "Bayesian Information Criterion for model selection".into() },
        ],
        references: vec![
            Reference { title: "Pattern Recognition and Machine Learning (Ch. 9)".into(), url: None, authors: Some("Christopher Bishop".into()) },
        ],
        training_tips: vec![
            "Initialize with K-Means to speed up EM convergence and avoid poor local optima".into(),
            "Standardize features before fitting — GMM uses Mahalanobis distance which is scale-dependent".into(),
            "Use BIC to select the number of components; lower BIC indicates a better complexity-fit trade-off".into(),
            "Try 'diagonal' covariance type first if you have many features (fewer parameters, less overfitting)".into(),
            "Run EM multiple times with different random seeds and keep the result with the highest log-likelihood".into(),
        ],
    }
}
