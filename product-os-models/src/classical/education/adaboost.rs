//! Education content for AdaBoost.

use crate::core::traits::*;

/// Returns education content for AdaBoost (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "AdaBoost".into(),
        summary: "An ensemble that combines weak learners (e.g. decision stumps) by reweighting misclassified samples.".into(),
        theory: r#"
## AdaBoost

AdaBoost (Adaptive Boosting) is an **ensemble method** that builds a strong classifier from many weak classifiers. It works by **reweighting** the training data: samples that are misclassified get higher weight so the next weak learner focuses on them.

### Algorithm (Classification)

1. Initialize weights $w_i = 1/n$ for all samples.
2. For $t = 1, \ldots, T$:
   - Train weak learner $h_t$ on weighted data.
   - Compute weighted error $\epsilon_t$.
   - Set $\alpha_t = \frac{1}{2} \ln((1-\epsilon_t)/\epsilon_t)$.
   - Update weights: $w_i \leftarrow w_i \cdot e^{-\alpha_t y_i h_t(x_i)}$ (for binary $\pm 1$).
   - Renormalize weights.
3. Final classifier: $H(x) = \text{sign}\left(\sum_t \alpha_t h_t(x)\right)$.

### Decision Stumps

A **decision stump** is a tree with a single split — it chooses the best feature and threshold to minimize (weighted) error. It is the canonical weak learner for AdaBoost.

### AdaBoost.R2 (Regression)

For regression, AdaBoost.R2 uses a similar reweighting scheme based on the error of each weak learner. The final prediction is a weighted median of the stump predictions.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Initialize Weights".into(), description: "Assign equal weight to all training samples.".into(), visualization_hint: Some("initial_weights".into()) },
            EducationStep { title: "Train Stump".into(), description: "Fit a decision stump that minimizes weighted error.".into(), visualization_hint: Some("stump_split".into()) },
            EducationStep { title: "Compute Alpha".into(), description: "Compute the stump weight alpha from its error rate.".into(), visualization_hint: Some("alpha_formula".into()) },
            EducationStep { title: "Update Weights".into(), description: "Increase weights of misclassified samples for the next iteration.".into(), visualization_hint: Some("weight_update".into()) },
        ],
        use_cases: vec![
            "Binary and multiclass classification".into(),
            "When weak learners (e.g. stumps) are fast to train".into(),
            "Interpretable ensembles (few stumps can be inspected)".into(),
            "Robust to noisy data when combined with early stopping".into(),
        ],
        limitations: vec![
            "Sensitive to outliers and noise (can overfit)".into(),
            "Requires weak learners better than random (error < 0.5)".into(),
            "Sequential — cannot parallelize across estimators".into(),
            "May need many stumps for complex decision boundaries".into(),
        ],
        key_formulas: vec![
            Formula { name: "Weighted Error".into(), latex: r"\epsilon_t = \sum_{i: h_t(x_i) \neq y_i} w_i".into(), description: "Sum of weights of misclassified samples".into() },
            Formula { name: "Stump Weight".into(), latex: r"\alpha_t = \frac{1}{2} \ln \frac{1-\epsilon_t}{\epsilon_t}".into(), description: "Alpha from error rate".into() },
            Formula { name: "Final Classifier".into(), latex: r"H(x) = \text{sign}\left(\sum_t \alpha_t h_t(x)\right)".into(), description: "Weighted vote of all stumps".into() },
        ],
        references: vec![
            Reference { title: "A Decision-Theoretic Generalization of On-Line Learning".into(), url: Some("https://cseweb.ucsd.edu/~yfreund/papers/boosting.pdf".into()), authors: Some("Freund & Schapire (1997)".into()) },
            Reference { title: "Introduction to Statistical Learning (Ch. 8.2)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Use decision stumps (max_depth=1) as the canonical weak learner".into(),
            "n_estimators=50–200 is typical; more can overfit".into(),
            "learning_rate < 1.0 (e.g. 0.5–1.0) can regularize".into(),
            "For imbalanced data, consider SMOTE or class weights before boosting".into(),
        ],
    }
}
