//! Education content for Isolation Forest.

use crate::core::traits::*;

/// Returns education content for Isolation Forest (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "Isolation Forest".into(),
        summary: "Anomaly detection via random isolation trees. Anomalies have shorter path lengths.".into(),
        theory: r#"
## Isolation Forest

Isolation Forest is an unsupervised anomaly detection algorithm that exploits the fact that anomalies are few and different, so they are easier to isolate.

### How It Works

1. Build multiple **isolation trees** by recursively partitioning the data
2. At each node, randomly select a feature and split value
3. Anomalies require fewer splits to isolate (shorter path length)
4. Average path length across trees gives the **anomaly score**

### Anomaly Score

$$s(x, n) = 2^{-\frac{E(h(x))}{c(n)}}$$

where $E(h(x))$ is the average path length for point $x$ across trees, and $c(n)$ is the expected path length for a random tree of $n$ samples. Scores close to 1 indicate anomalies; scores close to 0 indicate normal points.

### Contamination

The `contamination` parameter sets the expected fraction of outliers. The threshold is chosen so that this fraction of training points is flagged as anomalous.
"#.into(),
        how_it_works: vec![
            EducationStep {
                title: "Build Trees".into(),
                description: "Construct isolation trees by randomly splitting on features until points are isolated.".into(),
                visualization_hint: Some("isolation_tree".into()),
            },
            EducationStep {
                title: "Path Length".into(),
                description: "Compute the path length from root to leaf for each point in each tree.".into(),
                visualization_hint: Some("path_length".into()),
            },
            EducationStep {
                title: "Anomaly Score".into(),
                description: "Average path lengths and convert to anomaly score. Shorter paths = higher score.".into(),
                visualization_hint: Some("anomaly_score".into()),
            },
            EducationStep {
                title: "Threshold".into(),
                description: "Set threshold based on contamination to flag outliers.".into(),
                visualization_hint: None,
            },
        ],
        use_cases: vec![
            "Fraud detection".into(),
            "Network intrusion detection".into(),
            "Manufacturing defect detection".into(),
            "Outlier removal before downstream ML".into(),
        ],
        limitations: vec![
            "Assumes anomalies are few and distinct".into(),
            "May struggle with high-dimensional data".into(),
            "Contamination must be set or estimated".into(),
            "Random splits can introduce variance".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Anomaly Score".into(),
                latex: r"s(x,n) = 2^{-E(h(x))/c(n)}".into(),
                description: "Score based on average path length".into(),
            },
            Formula {
                name: "Path Length Normalisation".into(),
                latex: r"c(n) = 2H(n-1) - 2(n-1)/n".into(),
                description: "Expected path length for random tree".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Isolation Forest".into(),
                url: None,
                authors: Some("Liu, Ting, Zhou (2008)".into()),
            },
        ],
        training_tips: vec![
            "Use more trees (n_estimators) for stable scores".into(),
            "Set contamination based on domain knowledge or validation".into(),
            "Standardize features for consistent behaviour across dimensions".into(),
        ],
    }
}
