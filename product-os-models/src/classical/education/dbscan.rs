//! Education content for DBSCAN.

use crate::core::traits::*;

/// Returns education content for DBSCAN (theory, formulas, use cases).
pub fn education() -> EducationContent {
    EducationContent {
        title: "DBSCAN".into(),
        summary: "Density-based clustering that discovers clusters of arbitrary shape and identifies noise points.".into(),
        theory: r#"
## DBSCAN (Density-Based Spatial Clustering of Applications with Noise)

DBSCAN groups together points that are closely packed and marks points in low-density regions as noise. Unlike K-Means, it does not require specifying the number of clusters in advance.

### Key Concepts

- **Core Point**: Has at least `min_samples` neighbours within distance `eps`.
- **Border Point**: Within `eps` of a core point but not a core point itself.
- **Noise Point**: Neither core nor border -- not assigned to any cluster.

### Algorithm

1. For each unvisited point, find its `eps`-neighbourhood
2. If it has >= `min_samples` neighbours, start a new cluster
3. Recursively add all density-reachable points to the cluster
4. Points that cannot be reached from any core point are noise

### Density Reachability

Point $q$ is **directly density-reachable** from $p$ if:
- $p$ is a core point
- $q$ is in the `eps`-neighbourhood of $p$

**Density-reachable**: transitive closure of directly density-reachable.
"#.into(),
        how_it_works: vec![
            EducationStep { title: "Parameters".into(), description: "Set eps (neighbourhood radius) and min_samples (density threshold).".into(), visualization_hint: Some("parameter_selection".into()) },
            EducationStep { title: "Core Points".into(), description: "Identify all core points (>= min_samples neighbours within eps).".into(), visualization_hint: Some("core_points".into()) },
            EducationStep { title: "Cluster Expansion".into(), description: "For each unvisited core point, expand the cluster by following density-reachable points.".into(), visualization_hint: Some("cluster_expansion".into()) },
            EducationStep { title: "Noise Labelling".into(), description: "Points not reachable from any core point are labelled as noise.".into(), visualization_hint: Some("noise_points".into()) },
        ],
        use_cases: vec![
            "Spatial data analysis (geographic clustering)".into(),
            "Anomaly detection (noise points = anomalies)".into(),
            "Discovering clusters of arbitrary shape".into(),
            "Data with unknown number of clusters".into(),
        ],
        limitations: vec![
            "Sensitive to eps and min_samples parameters".into(),
            "Struggles with clusters of varying density".into(),
            "Not suitable for very high-dimensional data without preprocessing".into(),
            "O(n^2) time complexity (can be improved with spatial indices)".into(),
        ],
        key_formulas: vec![
            Formula { name: "Neighbourhood".into(), latex: r"N_\epsilon(p) = \{q \in D \mid d(p, q) \leq \epsilon\}".into(), description: "Set of points within eps distance".into() },
            Formula { name: "Core Point".into(), latex: r"|N_\epsilon(p)| \geq \text{minPts}".into(), description: "A point with sufficient neighbours".into() },
        ],
        references: vec![
            Reference { title: "A Density-Based Algorithm for Discovering Clusters".into(), url: None, authors: Some("Ester, Kriegel, Sander, Xu (1996)".into()) },
        ],
        training_tips: vec![
            "Standardize features — DBSCAN uses distance-based neighbourhood queries".into(),
            "Use a k-distance plot to find a good eps value: plot sorted distances to the k-th nearest neighbour and look for an elbow".into(),
            "Set min_samples to at least the number of dimensions + 1 as a starting point".into(),
            "DBSCAN does not require specifying the number of clusters, but results are very sensitive to eps".into(),
            "Consider HDBSCAN if your data has clusters with varying densities".into(),
        ],
    }
}
