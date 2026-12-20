//! Education content for K-Means.

use crate::core::traits::*;

/// Returns education content for K-Means (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "K-Means Clustering".into(),
        summary: "Partitions data into k clusters by iteratively assigning points to the nearest centroid and updating centroids.".into(),
        theory: r#"
## K-Means Clustering

K-Means is an unsupervised algorithm that partitions $n$ observations into $k$ clusters. Each observation belongs to the cluster with the nearest centroid.

### Lloyd's Algorithm

1. **Initialize** $k$ centroids (randomly or via k-means++)
2. **Assign** each point to the nearest centroid
3. **Update** each centroid to the mean of its assigned points
4. **Repeat** until convergence (centroids stop moving)

### Objective Function (Inertia)

$$J = \sum_{i=1}^{n} \min_{k} \|\mathbf{x}_i - \boldsymbol{\mu}_k\|^2$$

K-Means minimizes the total within-cluster sum of squares (WCSS / inertia).

### K-Means++ Initialization

Rather than random initialization, k-means++ selects initial centroids spread apart:
1. Choose first centroid uniformly at random
2. For each subsequent centroid, choose with probability proportional to $D(\mathbf{x})^2$ (squared distance to nearest existing centroid)

### Elbow Method

Plot inertia vs. $k$. The optimal $k$ is at the "elbow" where adding more clusters gives diminishing returns.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Initialize".into(), description: "Place k initial centroids using k-means++ for better convergence.".into(), visualization_hint: Some("initial_centroids".into()) },
            EducationStep { title: "Assign".into(), description: "Assign each point to the nearest centroid using Euclidean distance.".into(), visualization_hint: Some("voronoi_diagram".into()) },
            EducationStep { title: "Update".into(), description: "Move each centroid to the mean of its assigned points.".into(), visualization_hint: Some("centroid_movement".into()) },
            EducationStep { title: "Converge".into(), description: "Repeat assign-update until centroids stabilize.".into(), visualization_hint: Some("convergence_animation".into()) },
        ],
        use_cases: vec![
            "Customer segmentation".into(),
            "Image color quantization".into(),
            "Document clustering".into(),
            "Feature learning and data compression".into(),
        ],
        limitations: vec![
            "Must specify k in advance".into(),
            "Assumes spherical, equally-sized clusters".into(),
            "Sensitive to initialization (use k-means++ and multiple runs)".into(),
            "Not suitable for non-convex cluster shapes".into(),
            "Sensitive to outliers".into(),
        ],
        key_formulas: vec![
            Formula { name: "Inertia (WCSS)".into(), latex: r"J = \sum_{i=1}^{n}\|\mathbf{x}_i - \boldsymbol{\mu}_{c_i}\|^2".into(), description: "Within-cluster sum of squares objective".into() },
            Formula { name: "Centroid Update".into(), latex: r"\boldsymbol{\mu}_k = \frac{1}{|C_k|}\sum_{\mathbf{x}_i \in C_k}\mathbf{x}_i".into(), description: "Mean of all points in cluster k".into() },
            Formula { name: "Silhouette Score".into(), latex: r"s(i) = \frac{b(i) - a(i)}{\max(a(i), b(i))}".into(), description: "Cluster quality measure in [-1, 1]".into() },
        ],
        references: vec![
            Reference { title: "k-means++: The Advantages of Careful Seeding".into(), url: None, authors: Some("Arthur, Vassilvitskii (2007)".into()) },
        ],
        training_tips: vec![
            "Standardize features before clustering — K-Means uses Euclidean distance and is scale-sensitive".into(),
            "Run multiple times with different random seeds and pick the result with lowest inertia".into(),
            "Use the elbow method or silhouette score to choose k when the number of clusters is unknown".into(),
            "K-Means++ initialization (the default) greatly reduces the chance of poor convergence".into(),
            "Remove outliers before training since they can pull centroids away from dense regions".into(),
        ],
    }
}
