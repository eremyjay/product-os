//! Classical ML models via Classical ML implementations.
//!
//! This module provides 16 classical ML model kinds covering regression,
//! classification, clustering, and dimensionality reduction. Each model kind
//! implements [`ModelKind`](crate::core::traits::ModelKind),
//! [`Trainable`](crate::core::traits::Trainable), and
//! [`Educatable`](crate::core::traits::Educatable).
//!
//! # Supported Algorithms
//!
//! | Category | Algorithm | ID |
//! |----------|-----------|-----|
//! | Regression | Linear Regression | `classical-linear-regression` |
//! | Regression | ElasticNet | `classical-elasticnet` |
//! | Regression | Decision Tree Regressor | `classical-decision-tree-regressor` |
//! | Regression | Random Forest Regressor | `classical-random-forest-regressor` |
//! | Regression | SVM Regressor | `classical-svm-regressor` |
//! | Regression | KNN Regressor | `classical-knn-regressor` |
//! | Classification | Logistic Regression | `classical-logistic-regression` |
//! | Classification | Decision Tree Classifier | `classical-decision-tree-classifier` |
//! | Classification | Random Forest Classifier | `classical-random-forest-classifier` |
//! | Classification | SVM Classifier | `classical-svm-classifier` |
//! | Classification | Gaussian Naive Bayes | `classical-naive-bayes` |
//! | Classification | KNN Classifier | `classical-knn-classifier` |
//! | Clustering | K-Means | `classical-kmeans` |
//! | Clustering | DBSCAN | `classical-dbscan` |
//! | Clustering | Gaussian Mixture | `classical-gaussian-mixture` |
//! | Reduction | PCA | `classical-pca` |
//!
//! # Usage
//!
//! ```rust,ignore
//! use product_os_models::classical::register_classical_kinds;
//!
//! let kinds = register_classical_kinds();
//! println!("Registered {} classical model kinds", kinds.len());
//! for kind in &kinds {
//!     println!("  {} -- {}", kind.id(), kind.name());
//! }
//! ```

pub mod adapter;
pub mod education;
pub mod kinds;

use crate::core::traits::ModelKind;
use adapter::ClassicalModelKind;

/// Register all classical model kinds.
///
/// Returns a `Vec` of 27 [`ClassicalModelKind`] instances, each implementing
/// [`ModelKind`], [`Trainable`](crate::core::traits::Trainable), and
/// [`Educatable`](crate::core::traits::Educatable).
///
/// # Examples
///
/// ```rust
/// use product_os_models::classical::register_classical_kinds;
/// use product_os_models::core::traits::ModelKind;
///
/// let kinds = register_classical_kinds();
/// assert_eq!(kinds.len(), 27);
///
/// for kind in &kinds {
///     println!("{}: {:?}", kind.id(), kind.category());
/// }
/// ```
pub fn register_classical_kinds() -> Vec<Box<dyn ModelKind>> {
    vec![
        Box::new(kinds::linear_regression_kind()),
        Box::new(kinds::logistic_regression_kind()),
        Box::new(kinds::decision_tree_classifier_kind()),
        Box::new(kinds::decision_tree_regressor_kind()),
        Box::new(kinds::random_forest_classifier_kind()),
        Box::new(kinds::random_forest_regressor_kind()),
        Box::new(kinds::gradient_boosting_classifier_kind()),
        Box::new(kinds::gradient_boosting_regressor_kind()),
        Box::new(kinds::adaboost_classifier_kind()),
        Box::new(kinds::adaboost_regressor_kind()),
        Box::new(kinds::svm_classifier_kind()),
        Box::new(kinds::svm_regressor_kind()),
        Box::new(kinds::kmeans_kind()),
        Box::new(kinds::dbscan_kind()),
        Box::new(kinds::naive_bayes_kind()),
        Box::new(kinds::elasticnet_kind()),
        Box::new(kinds::knn_classifier_kind()),
        Box::new(kinds::knn_regressor_kind()),
        Box::new(kinds::pca_kind()),
        Box::new(kinds::gaussian_mixture_kind()),
        Box::new(kinds::isolation_forest_kind()),
        Box::new(kinds::spectral_clustering_kind()),
        Box::new(kinds::tsne_kind()),
        Box::new(kinds::umap_kind()),
        Box::new(kinds::arima_kind()),
        Box::new(kinds::bayesian_linear_regression_kind()),
        Box::new(kinds::bayesian_logistic_regression_kind()),
    ]
}

/// Register all classical model kinds as concrete types.
///
/// Like [`register_classical_kinds`] but returns the concrete
/// [`ClassicalModelKind`] type for direct access to classical-specific
/// methods.
pub fn register_classical_kinds_concrete() -> Vec<ClassicalModelKind> {
    vec![
        kinds::linear_regression_kind(),
        kinds::logistic_regression_kind(),
        kinds::decision_tree_classifier_kind(),
        kinds::decision_tree_regressor_kind(),
        kinds::random_forest_classifier_kind(),
        kinds::random_forest_regressor_kind(),
        kinds::gradient_boosting_classifier_kind(),
        kinds::gradient_boosting_regressor_kind(),
        kinds::adaboost_classifier_kind(),
        kinds::adaboost_regressor_kind(),
        kinds::svm_classifier_kind(),
        kinds::svm_regressor_kind(),
        kinds::kmeans_kind(),
        kinds::dbscan_kind(),
        kinds::naive_bayes_kind(),
        kinds::elasticnet_kind(),
        kinds::knn_classifier_kind(),
        kinds::knn_regressor_kind(),
        kinds::pca_kind(),
        kinds::gaussian_mixture_kind(),
        kinds::isolation_forest_kind(),
        kinds::spectral_clustering_kind(),
        kinds::tsne_kind(),
        kinds::umap_kind(),
        kinds::arima_kind(),
        kinds::bayesian_linear_regression_kind(),
        kinds::bayesian_logistic_regression_kind(),
    ]
}

/// Find a classical model kind by its ID.
pub fn find_kind_by_id(id: &str) -> Option<ClassicalModelKind> {
    register_classical_kinds_concrete()
        .into_iter()
        .find(|k| k.id() == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::traits::{Educatable, ModelCategory, Trainable};

    #[test]
    fn test_register_classical_kinds_count() {
        let kinds = register_classical_kinds();
        assert_eq!(kinds.len(), 27, "Expected 27 classical model kinds");
    }

    #[test]
    fn test_all_kinds_are_classical() {
        let kinds = register_classical_kinds();
        for kind in &kinds {
            assert_eq!(
                kind.category(),
                ModelCategory::Classical,
                "Kind '{}' should be Classical",
                kind.id()
            );
        }
    }

    #[test]
    fn test_all_kinds_have_unique_ids() {
        let kinds = register_classical_kinds();
        let mut ids: Vec<&str> = kinds.iter().map(|k| k.id()).collect();
        let original_len = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), original_len, "All model kind IDs must be unique");
    }

    #[test]
    fn test_all_kinds_have_education() {
        let kinds = register_classical_kinds_concrete();
        for kind in &kinds {
            let edu = kind.education_content();
            assert!(
                !edu.title.is_empty(),
                "Kind '{}' has empty education title",
                kind.id()
            );
            assert!(
                !edu.summary.is_empty(),
                "Kind '{}' has empty summary",
                kind.id()
            );
            assert!(
                !edu.theory.is_empty(),
                "Kind '{}' has empty theory",
                kind.id()
            );
            assert!(
                !edu.how_it_works.is_empty(),
                "Kind '{}' has no how_it_works steps",
                kind.id()
            );
            assert!(
                !edu.use_cases.is_empty(),
                "Kind '{}' has no use_cases",
                kind.id()
            );
            assert!(
                !edu.limitations.is_empty(),
                "Kind '{}' has no limitations",
                kind.id()
            );
            assert!(
                !edu.key_formulas.is_empty(),
                "Kind '{}' has no key_formulas",
                kind.id()
            );
            assert!(
                !edu.references.is_empty(),
                "Kind '{}' has no references",
                kind.id()
            );
        }
    }

    #[test]
    fn test_all_kinds_have_hyperparams() {
        let kinds = register_classical_kinds_concrete();
        for kind in &kinds {
            let schema = kind.hyperparameter_schema();
            assert!(
                !schema.parameters.is_empty(),
                "Kind '{}' has no hyperparameters",
                kind.id()
            );
        }
    }

    #[test]
    fn test_all_kinds_have_data_requirements() {
        let kinds = register_classical_kinds_concrete();
        for kind in &kinds {
            let reqs = kind.data_requirements();
            assert!(
                reqs.min_samples > 0,
                "Kind '{}' has min_samples=0",
                kind.id()
            );
            assert!(
                !reqs.input_types.is_empty(),
                "Kind '{}' has no input_types",
                kind.id()
            );
        }
    }

    #[test]
    fn test_all_kinds_capabilities() {
        let kinds = register_classical_kinds();
        for kind in &kinds {
            let caps = kind.capabilities();
            assert!(caps.trainable, "Kind '{}' should be trainable", kind.id());
            assert!(
                caps.has_education,
                "Kind '{}' should have education",
                kind.id()
            );
            assert!(
                !caps.streamable,
                "Kind '{}' should not be streamable",
                kind.id()
            );
            assert!(
                !caps.gpu_accelerated,
                "Kind '{}' should not be GPU-accelerated",
                kind.id()
            );
        }
    }

    #[test]
    fn test_find_kind_by_id() {
        assert!(find_kind_by_id("classical-linear-regression").is_some());
        assert!(find_kind_by_id("nonexistent").is_none());
    }
}
