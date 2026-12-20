//! Education content for Decision Trees.

use crate::core::traits::*;

/// Returns education content for Decision Trees (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Decision Tree".into(),
        summary: "Recursively partitions the feature space using axis-aligned splits for classification or regression.".into(),
        theory: r#"
## Decision Trees

A decision tree learns a hierarchy of if-then-else rules that partition the feature space into rectangular regions. Each internal node tests a feature against a threshold, and each leaf node contains a prediction.

### Splitting Criteria

**Classification:**
- **Gini Impurity**: $G = 1 - \sum_{k=1}^{K} p_k^2$
- **Entropy**: $H = -\sum_{k=1}^{K} p_k \log_2 p_k$

**Regression:**
- **MSE**: $\text{MSE} = \frac{1}{n}\sum(y_i - \bar{y})^2$

### Information Gain

The best split maximizes the reduction in impurity:

$$\text{Gain} = I(\text{parent}) - \sum_{c \in \{L,R\}} \frac{n_c}{n} I(c)$$

### Pruning

Trees can overfit by growing too deep. **Pre-pruning** (max_depth, min_samples_split) and **post-pruning** (cost-complexity pruning) help control model complexity.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Root Node".into(), description: "Start with all training samples at the root.".into(), visualization_hint: Some("tree_structure".into()) },
            EducationStep { title: "Find Best Split".into(), description: "For each feature, find the threshold that maximizes information gain.".into(), visualization_hint: Some("feature_split".into()) },
            EducationStep { title: "Recurse".into(), description: "Split data into left and right children. Repeat until stopping criteria are met.".into(), visualization_hint: Some("tree_growth".into()) },
            EducationStep { title: "Predict".into(), description: "Traverse the tree from root to leaf following the split rules. Leaf value is the prediction.".into(), visualization_hint: None },
        ],
        use_cases: vec![
            "Medical diagnosis with interpretable rules".into(),
            "Credit scoring with explainable decisions".into(),
            "Feature importance ranking".into(),
            "Baseline model before ensemble methods".into(),
        ],
        limitations: vec![
            "Prone to overfitting (especially deep trees)".into(),
            "Unstable: small data changes can produce very different trees".into(),
            "Axis-aligned splits can't capture diagonal decision boundaries efficiently".into(),
            "Biased towards features with more levels".into(),
        ],
        key_formulas: vec![
            Formula { name: "Gini Impurity".into(), latex: r"G = 1 - \sum_{k=1}^{K} p_k^2".into(), description: "Probability of misclassification".into() },
            Formula { name: "Entropy".into(), latex: r"H = -\sum_{k=1}^{K} p_k \log_2 p_k".into(), description: "Information content of a node".into() },
            Formula { name: "Information Gain".into(), latex: r"\text{Gain} = I_{parent} - \frac{n_L}{n}I_L - \frac{n_R}{n}I_R".into(), description: "Reduction in impurity after a split".into() },
        ],
        references: vec![
            Reference { title: "Classification and Regression Trees".into(), url: None, authors: Some("Breiman, Friedman, Olshen, Stone".into()) },
            Reference { title: "Introduction to Statistical Learning (Ch. 8)".into(), url: Some("https://www.statlearning.com/".into()), authors: Some("James, Witten, Hastie, Tibshirani".into()) },
        ],
        training_tips: vec![
            "Set max_depth to prevent overfitting — start with 3-6 and increase if underfitting".into(),
            "Use min_samples_split and min_samples_leaf to require a minimum number of samples at each node".into(),
            "Feature scaling is not needed — trees are invariant to monotonic transformations of features".into(),
            "If the tree is too large, try post-pruning with cost-complexity (ccp_alpha) to find the right balance".into(),
            "Use this model first to understand feature importance before moving to ensembles".into(),
        ],
    }
}
