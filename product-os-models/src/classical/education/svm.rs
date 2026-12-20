//! Education content for Support Vector Machines.

use crate::core::traits::*;

/// Returns education content for SVM (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Support Vector Machine (SVM)".into(),
        summary: "Finds the maximum-margin hyperplane that separates classes, with optional kernel trick for non-linear boundaries.".into(),
        theory: r#"
## Support Vector Machines

SVM finds the hyperplane $\mathbf{w}^T\mathbf{x} + b = 0$ that maximizes the **margin** between classes. The margin is the distance between the decision boundary and the nearest training points (support vectors).

### Hard-Margin SVM

$$\min_{\mathbf{w},b} \frac{1}{2}\|\mathbf{w}\|^2 \quad \text{s.t.} \quad y_i(\mathbf{w}^T\mathbf{x}_i + b) \geq 1 \;\forall i$$

### Soft-Margin SVM (with slack variables)

$$\min_{\mathbf{w},b,\xi} \frac{1}{2}\|\mathbf{w}\|^2 + C\sum_{i=1}^{n}\xi_i$$

The parameter $C$ controls the trade-off between maximizing the margin and minimizing classification errors.

### Kernel Trick

For non-linear boundaries, SVM maps data to a higher-dimensional space using a kernel function:
- **Linear**: $K(\mathbf{x},\mathbf{x'}) = \mathbf{x}^T\mathbf{x'}$
- **RBF**: $K(\mathbf{x},\mathbf{x'}) = \exp(-\gamma\|\mathbf{x}-\mathbf{x'}\|^2)$
- **Polynomial**: $K(\mathbf{x},\mathbf{x'}) = (\gamma\mathbf{x}^T\mathbf{x'} + r)^d$

### SVR (Support Vector Regression)

For regression, SVM uses an $\epsilon$-insensitive loss: no penalty for predictions within $\epsilon$ of the true value.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Margin Setup".into(), description: "Define the optimization problem: maximize the margin between classes.".into(), visualization_hint: Some("margin_visualization".into()) },
            EducationStep { title: "Optimize".into(), description: "Solve the dual problem (QP) or use SGD with hinge loss.".into(), visualization_hint: Some("optimization_landscape".into()) },
            EducationStep { title: "Identify Support Vectors".into(), description: "Points on the margin boundary are support vectors that define the decision surface.".into(), visualization_hint: Some("support_vectors".into()) },
            EducationStep { title: "Predict".into(), description: "Classify new points based on which side of the hyperplane they fall on.".into(), visualization_hint: Some("decision_boundary".into()) },
        ],
        use_cases: vec![
            "Text classification (with TF-IDF features)".into(),
            "Image classification (with kernel methods)".into(),
            "Bioinformatics (gene expression classification)".into(),
            "Anomaly detection (one-class SVM)".into(),
        ],
        limitations: vec![
            "Slow training for large datasets (O(n^2) to O(n^3))".into(),
            "Sensitive to feature scaling".into(),
            "Not directly probabilistic (requires Platt scaling)".into(),
            "Kernel selection and hyperparameter tuning can be challenging".into(),
        ],
        key_formulas: vec![
            Formula { name: "Margin".into(), latex: r"\text{margin} = \frac{2}{\|\mathbf{w}\|}".into(), description: "Distance between decision boundary and support vectors".into() },
            Formula { name: "Hinge Loss".into(), latex: r"\max(0, 1 - y_i(\mathbf{w}^T\mathbf{x}_i + b))".into(), description: "Loss function for SVM classification".into() },
            Formula { name: "RBF Kernel".into(), latex: r"K(\mathbf{x},\mathbf{x'}) = \exp(-\gamma\|\mathbf{x}-\mathbf{x'}\|^2)".into(), description: "Gaussian radial basis function kernel".into() },
            Formula { name: "SVR Loss".into(), latex: r"\max(0, |y - \hat{y}| - \epsilon)".into(), description: "Epsilon-insensitive loss for regression".into() },
        ],
        references: vec![
            Reference { title: "A Tutorial on Support Vector Machines".into(), url: None, authors: Some("Burges (1998)".into()) },
            Reference { title: "Introduction to Statistical Learning (Ch. 9)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Always standardize features — SVM is very sensitive to feature scaling since it relies on distances".into(),
            "Start with the RBF kernel; try linear only if the dataset is very large or high-dimensional".into(),
            "Tune C (regularization) and gamma (RBF bandwidth) together using grid search or random search".into(),
            "For large datasets, consider using SGD with hinge loss as a faster alternative to the full QP solver".into(),
            "Use Platt scaling if you need probability estimates from SVM predictions".into(),
        ],
    }
}
