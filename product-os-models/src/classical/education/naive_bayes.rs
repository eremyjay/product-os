//! Education content for Gaussian Naive Bayes.

use crate::core::traits::*;

/// Returns education content for Gaussian Naive Bayes (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Gaussian Naive Bayes".into(),
        summary: "A probabilistic classifier that applies Bayes' theorem with Gaussian likelihood and conditional independence assumption.".into(),
        theory: r#"
## Gaussian Naive Bayes

Naive Bayes applies **Bayes' theorem** with a strong assumption: all features are conditionally independent given the class label.

### Bayes' Theorem

$$P(y|\mathbf{x}) = \frac{P(\mathbf{x}|y) \cdot P(y)}{P(\mathbf{x})}$$

### Naive (Conditional Independence) Assumption

$$P(\mathbf{x}|y) = \prod_{j=1}^{d} P(x_j|y)$$

### Gaussian Likelihood

For continuous features, each $P(x_j|y=k)$ is modelled as a Gaussian:

$$P(x_j|y=k) = \frac{1}{\sqrt{2\pi\sigma_{kj}^2}} \exp\left(-\frac{(x_j - \mu_{kj})^2}{2\sigma_{kj}^2}\right)$$

### Decision Rule

Predict the class with the highest posterior probability:

$$\hat{y} = \arg\max_k P(y=k) \prod_{j=1}^{d} P(x_j|y=k)$$
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Estimate Priors".into(), description: "Compute class prior probabilities P(y=k) from the training data.".into(), visualization_hint: Some("class_distribution".into()) },
            EducationStep { title: "Estimate Likelihoods".into(), description: "For each class and feature, estimate mean and variance of the Gaussian.".into(), visualization_hint: Some("gaussian_curves".into()) },
            EducationStep { title: "Predict".into(), description: "For a new sample, compute posterior for each class using Bayes' theorem. Predict the class with highest posterior.".into(), visualization_hint: None },
            EducationStep { title: "Evaluate".into(), description: "Compute accuracy, precision, recall, F1 on test data.".into(), visualization_hint: Some("confusion_matrix".into()) },
        ],
        use_cases: vec![
            "Text classification (spam detection) with Multinomial NB".into(),
            "Fast baseline classifier".into(),
            "Real-time prediction (very fast inference)".into(),
            "Medical diagnosis with independent symptoms".into(),
        ],
        limitations: vec![
            "Conditional independence assumption rarely holds in practice".into(),
            "Cannot capture feature interactions".into(),
            "Gaussian assumption may not fit the actual distribution".into(),
            "Poor probability calibration".into(),
        ],
        key_formulas: vec![
            Formula { name: "Bayes' Theorem".into(), latex: r"P(y|\mathbf{x}) \propto P(y)\prod_j P(x_j|y)".into(), description: "Posterior proportional to prior times likelihood".into() },
            Formula { name: "Gaussian Likelihood".into(), latex: r"P(x_j|y=k) = \frac{1}{\sqrt{2\pi\sigma_{kj}^2}}\exp\left(-\frac{(x_j-\mu_{kj})^2}{2\sigma_{kj}^2}\right)".into(), description: "Probability of feature value given class".into() },
        ],
        references: vec![
            Reference { title: "Pattern Recognition and Machine Learning (Ch. 4.2)".into(), url: None, authors: Some("Christopher Bishop".into()) },
        ],
        training_tips: vec![
            "Gaussian Naive Bayes works best when features are roughly normally distributed".into(),
            "Feature scaling is not required since each feature's distribution is estimated independently".into(),
            "Use this as a fast baseline classifier before trying more complex models".into(),
            "For text data, use Multinomial Naive Bayes with TF-IDF or count features instead".into(),
            "Check for highly correlated features — the independence assumption degrades with correlated inputs".into(),
        ],
    }
}
