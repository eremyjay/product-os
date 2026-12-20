//! Education content for all classical ML model kinds.
//!
//! Each sub-module provides an `education()` function returning a
//! [`EducationContent`](crate::core::traits::EducationContent) struct
//! with theory, formulas, how-it-works steps, use cases, limitations,
//! and references.

pub mod adaboost;
pub mod arima;
pub mod bayesian_regression;
pub mod dbscan;
pub mod decision_tree;
pub mod elasticnet;
pub mod gaussian_mixture;
pub mod gradient_boosting;
pub mod isolation_forest;
pub mod kmeans;
pub mod knn;
pub mod linear_regression;
pub mod logistic_regression;
pub mod naive_bayes;
pub mod pca;
pub mod random_forest;
pub mod spectral_clustering;
pub mod svm;
pub mod tsne;
pub mod umap;
