//! Education content for Logistic Regression.

use crate::core::traits::*;

/// Returns education content for Logistic Regression (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Logistic Regression".into(),
        summary: "Predicts class probabilities using a sigmoid function over a linear combination of features.".into(),
        theory: r#"
## Logistic Regression

Logistic regression models the probability that an input belongs to a class using the **sigmoid** (logistic) function:

$$P(y=1|\mathbf{x}) = \sigma(\mathbf{w}^T \mathbf{x} + b) = \frac{1}{1 + e^{-(\mathbf{w}^T \mathbf{x} + b)}}$$

### Log-Loss (Cross-Entropy)

The model is trained by minimizing the binary cross-entropy loss:

$$\mathcal{L} = -\frac{1}{n}\sum_{i=1}^{n}\left[y_i\log(\hat{p}_i) + (1-y_i)\log(1-\hat{p}_i)\right]$$

### Multi-Class Extension (One-vs-Rest)

For $K$ classes, we train $K$ binary classifiers and use softmax to produce probabilities:

$$P(y=k|\mathbf{x}) = \frac{e^{\mathbf{w}_k^T\mathbf{x}}}{\sum_{j=1}^{K}e^{\mathbf{w}_j^T\mathbf{x}}}$$
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Data Preparation".into(), description: "Encode class labels. Standardize features for faster convergence.".into(), visualization_hint: Some("scatter_plot_2d".into()) },
            EducationStep { title: "Fit".into(), description: "Optimize weights using gradient descent on the log-loss objective.".into(), visualization_hint: Some("decision_boundary".into()) },
            EducationStep { title: "Predict".into(), description: "Compute P(y=k|x) using sigmoid/softmax, assign to highest probability class.".into(), visualization_hint: None },
            EducationStep { title: "Evaluate".into(), description: "Compute accuracy, precision, recall, F1, and AUC-ROC.".into(), visualization_hint: Some("roc_curve".into()) },
        ],
        use_cases: vec![
            "Spam detection (email classification)".into(),
            "Disease diagnosis (binary: positive/negative)".into(),
            "Customer churn prediction".into(),
            "Multi-class image classification (simple cases)".into(),
        ],
        limitations: vec![
            "Assumes linear decision boundary".into(),
            "Sensitive to feature scaling".into(),
            "Prone to underfitting on complex non-linear patterns".into(),
            "Requires feature engineering for non-linear relationships".into(),
        ],
        key_formulas: vec![
            Formula { name: "Sigmoid".into(), latex: r"\sigma(z) = \frac{1}{1 + e^{-z}}".into(), description: "Maps any real number to [0, 1]".into() },
            Formula { name: "Log-Loss".into(), latex: r"\mathcal{L} = -\frac{1}{n}\sum\left[y\log\hat{p} + (1-y)\log(1-\hat{p})\right]".into(), description: "Binary cross-entropy loss function".into() },
            Formula { name: "Softmax".into(), latex: r"P(y=k|\mathbf{x}) = \frac{e^{z_k}}{\sum_j e^{z_j}}".into(), description: "Multi-class probability normalization".into() },
            Formula { name: "Decision Boundary".into(), latex: r"\mathbf{w}^T\mathbf{x} + b = 0".into(), description: "Linear separator between classes".into() },
        ],
        references: vec![
            Reference { title: "Introduction to Statistical Learning (Ch. 4)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Always standardize features — logistic regression is sensitive to feature scaling".into(),
            "Use class weighting or oversampling when dealing with imbalanced datasets".into(),
            "Add L2 regularization (Ridge) to prevent overfitting, especially with many features".into(),
            "Monitor the AUC-ROC curve rather than accuracy alone for imbalanced problems".into(),
            "If the decision boundary is too simple, consider adding polynomial feature interactions".into(),
        ],
    }
}
