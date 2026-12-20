//! Education content for Gradient Boosting.

use crate::core::traits::*;

/// Returns education content for Gradient Boosting (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Gradient Boosting".into(),
        summary: "An ensemble that iteratively fits shallow trees on the negative gradient of the loss function.".into(),
        theory: r#"
## Gradient Boosting

Gradient Boosting is an **additive ensemble** that builds trees sequentially, each one correcting the errors of the previous ensemble. Unlike bagging (Random Forest), trees are **dependent** — each new tree fits the residuals (regression) or negative gradient (classification) of the current model.

### Additive Model

The final prediction is:
$$\hat{F}_M(\mathbf{x}) = F_0(\mathbf{x}) + \eta \sum_{m=1}^{M} h_m(\mathbf{x})$$

where $F_0$ is the initial prediction (e.g. mean for regression, log-odds for classification), $\eta$ is the learning rate, and $h_m$ are the weak learners (shallow trees).

### Regression

- Start with $F_0 = \bar{y}$ (mean of targets).
- For each tree $m$: fit $h_m$ to predict the **residual** $y_i - F_{m-1}(x_i)$.
- Update: $F_m = F_{m-1} + \eta \cdot h_m$.

### Classification (Log-Loss)

- Use one-vs-all for multiclass.
- For each class, maintain $F_c(x)$ and fit trees to the negative gradient of the cross-entropy loss.
- The gradient is $y_{onehot} - p$ where $p$ is the softmax probability.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Initialize".into(), description: "Set initial prediction (mean for regression, log-prior for classification).".into(), visualization_hint: Some("initial_prediction".into()) },
            EducationStep { title: "Compute Residuals".into(), description: "Compute negative gradient of the loss (residuals for regression, class probabilities for classification).".into(), visualization_hint: Some("residuals".into()) },
            EducationStep { title: "Fit Tree".into(), description: "Fit a shallow tree (stump or low max_depth) to predict the residual/gradient.".into(), visualization_hint: Some("tree_structure".into()) },
            EducationStep { title: "Update Model".into(), description: "Add the tree prediction scaled by learning_rate to the ensemble.".into(), visualization_hint: Some("additive_update".into()) },
        ],
        use_cases: vec![
            "Winning many ML competitions (XGBoost, LightGBM, CatBoost)".into(),
            "Tabular data with mixed feature types".into(),
            "When interpretability via feature importance is needed".into(),
            "Handling missing values natively (in advanced implementations)".into(),
        ],
        limitations: vec![
            "Sequential training — harder to parallelize than Random Forest".into(),
            "Sensitive to hyperparameters (learning rate, n_estimators)".into(),
            "Can overfit if too many trees or learning rate too high".into(),
            "Slower training than bagging methods".into(),
        ],
        key_formulas: vec![
            Formula { name: "Additive Update".into(), latex: r"F_m(\mathbf{x}) = F_{m-1}(\mathbf{x}) + \eta \cdot h_m(\mathbf{x})".into(), description: "Each tree adds a scaled correction".into() },
            Formula { name: "Regression Residual".into(), latex: r"r_i = y_i - F_{m-1}(\mathbf{x}_i)".into(), description: "Residual to fit at step m".into() },
            Formula { name: "Log-Loss Gradient".into(), latex: r"-\frac{\partial L}{\partial F} = y - p".into(), description: "Negative gradient for classification".into() },
        ],
        references: vec![
            Reference { title: "Greedy Function Approximation: A Gradient Boosting Machine".into(), url: Some("https://www.jstor.org/stable/2699986".into()), authors: Some("Jerome H. Friedman (2001)".into()) },
            Reference { title: "Introduction to Statistical Learning (Ch. 8.2)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Use small learning_rate (0.01–0.1) with more trees to avoid overfitting".into(),
            "Subsample < 1.0 adds randomness and can improve generalization".into(),
            "max_depth=3–6 is typical for shallow trees".into(),
            "Early stopping on validation loss prevents overfitting".into(),
        ],
    }
}
