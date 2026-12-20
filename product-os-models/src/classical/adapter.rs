//! Classical ML adapter that maps classical ML algorithms to the unified trait hierarchy.
//!
//! Each classical model kind is represented as a [`ClassicalModelKind`] with an
//! associated [`ClassicalAlgorithm`] variant. The adapter implements [`ModelKind`],
//! [`Trainable`], and [`Educatable`] so that every classical algorithm can be
//! trained, evaluated, and predicted through the same API.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;

// ---------------------------------------------------------------------------
// Algorithm dispatch enum
// ---------------------------------------------------------------------------

/// Identifies which classical algorithm a [`ClassicalModelKind`] wraps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ClassicalAlgorithm {
    /// Ordinary least-squares linear regression.
    LinearRegression,
    /// Logistic regression (binary / multi-class classification).
    LogisticRegression,
    /// Decision tree classifier (Gini / entropy splitting).
    DecisionTreeClassifier,
    /// Decision tree regressor (MSE splitting).
    DecisionTreeRegressor,
    /// Random forest classifier (bagged decision trees).
    RandomForestClassifier,
    /// Random forest regressor (bagged decision trees).
    RandomForestRegressor,
    /// Support vector machine classifier.
    SvmClassifier,
    /// Support vector machine regressor.
    SvmRegressor,
    /// K-Means clustering.
    KMeans,
    /// DBSCAN density-based clustering.
    Dbscan,
    /// Gaussian Naive Bayes classifier.
    GaussianNaiveBayes,
    /// ElasticNet regularised regression (L1 + L2).
    ElasticNet,
    /// K-nearest neighbours classifier.
    KnnClassifier,
    /// K-nearest neighbours regressor.
    KnnRegressor,
    /// Principal Component Analysis (dimensionality reduction).
    Pca,
    /// Gaussian Mixture Model (soft clustering via EM).
    GaussianMixture,
    /// Gradient Boosting Classifier.
    GradientBoostingClassifier,
    /// Gradient Boosting Regressor.
    GradientBoostingRegressor,
    /// AdaBoost Classifier.
    AdaBoostClassifier,
    /// AdaBoost Regressor.
    AdaBoostRegressor,
    /// Isolation Forest for anomaly detection.
    IsolationForest,
    /// Spectral clustering.
    SpectralClustering,
    /// t-SNE dimensionality reduction.
    Tsne,
    /// UMAP dimensionality reduction.
    Umap,
    /// ARIMA time-series forecasting.
    Arima,
    /// Bayesian linear regression.
    BayesianLinearRegression,
    /// Bayesian logistic regression.
    BayesianLogisticRegression,
}

impl ClassicalAlgorithm {
    /// Whether this algorithm is supervised (has a target column).
    pub fn is_supervised(&self) -> bool {
        !matches!(
            self,
            Self::KMeans
                | Self::Dbscan
                | Self::Pca
                | Self::GaussianMixture
                | Self::IsolationForest
                | Self::SpectralClustering
                | Self::Tsne
                | Self::Umap
                | Self::Arima
        )
    }

    /// Whether this algorithm performs classification (vs regression/clustering/reduction).
    pub fn is_classification(&self) -> bool {
        matches!(
            self,
            Self::LogisticRegression
                | Self::DecisionTreeClassifier
                | Self::RandomForestClassifier
                | Self::SvmClassifier
                | Self::GaussianNaiveBayes
                | Self::KnnClassifier
                | Self::GradientBoostingClassifier
                | Self::AdaBoostClassifier
                | Self::BayesianLogisticRegression
        )
    }

    /// Whether this algorithm performs regression.
    pub fn is_regression(&self) -> bool {
        matches!(
            self,
            Self::LinearRegression
                | Self::DecisionTreeRegressor
                | Self::RandomForestRegressor
                | Self::SvmRegressor
                | Self::ElasticNet
                | Self::KnnRegressor
                | Self::GradientBoostingRegressor
                | Self::AdaBoostRegressor
                | Self::BayesianLinearRegression
                | Self::Arima
        )
    }

    /// Whether this algorithm is unsupervised (clustering / reduction).
    pub fn is_unsupervised(&self) -> bool {
        matches!(
            self,
            Self::KMeans
                | Self::Dbscan
                | Self::Pca
                | Self::GaussianMixture
                | Self::IsolationForest
                | Self::SpectralClustering
                | Self::Tsne
                | Self::Umap
        )
    }
}

// ---------------------------------------------------------------------------
// Feature scaling parameters (stored alongside artifacts)
// ---------------------------------------------------------------------------

/// Parameters for reversing/applying feature scaling at inference time.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScalerParams {
    /// Per-feature mean (for Standardize) or min (for Normalize).
    pub center: Vec<f64>,
    /// Per-feature std-dev (for Standardize) or range (for Normalize).
    pub scale: Vec<f64>,
}

impl ScalerParams {
    /// Fit standardisation parameters from training data.
    pub fn fit_standardize(x: &[Vec<f64>]) -> Self {
        let n_features = x.first().map_or(0, |r| r.len());
        let n = x.len() as f64;
        let mut center = vec![0.0; n_features];
        let mut scale = vec![1.0; n_features];
        if x.is_empty() {
            return Self { center, scale };
        }
        for row in x {
            for (j, &v) in row.iter().enumerate() {
                center[j] += v;
            }
        }
        for j in 0..n_features {
            center[j] /= n;
        }
        for row in x {
            for (j, &v) in row.iter().enumerate() {
                scale[j] += (v - center[j]).powi(2);
            }
        }
        for j in 0..n_features {
            scale[j] = (scale[j] / n).sqrt().max(1e-12);
        }
        Self { center, scale }
    }

    /// Fit min-max normalisation parameters from training data.
    pub fn fit_normalize(x: &[Vec<f64>]) -> Self {
        let n_features = x.first().map_or(0, |r| r.len());
        let mut mins = vec![f64::MAX; n_features];
        let mut maxs = vec![f64::MIN; n_features];
        for row in x {
            for (j, &v) in row.iter().enumerate() {
                if v < mins[j] {
                    mins[j] = v;
                }
                if v > maxs[j] {
                    maxs[j] = v;
                }
            }
        }
        let scale: Vec<f64> = mins
            .iter()
            .zip(maxs.iter())
            .map(|(lo, hi)| (hi - lo).max(1e-12))
            .collect();
        Self {
            center: mins,
            scale,
        }
    }

    /// Transform a feature matrix in place.
    pub fn transform(&self, x: &mut [Vec<f64>]) {
        for row in x.iter_mut() {
            for (j, v) in row.iter_mut().enumerate() {
                if j < self.center.len() {
                    *v = (*v - self.center[j]) / self.scale[j];
                }
            }
        }
    }

    /// Transform a single feature vector in place.
    pub fn transform_one(&self, row: &mut [f64]) {
        for (j, v) in row.iter_mut().enumerate() {
            if j < self.center.len() {
                *v = (*v - self.center[j]) / self.scale[j];
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Trained artifact (serialisable model state)
// ---------------------------------------------------------------------------

/// Serialisable model artifact produced after training.
///
/// Each algorithm variant stores the parameters it needs for prediction.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum TrainedArtifact {
    /// y = Xw + b
    LinearRegression {
        /// Learned weight vector (one per feature).
        weights: Vec<f64>,
        /// Bias term.
        intercept: f64,
    },
    /// Multi-class logistic regression weights (one-vs-rest).
    LogisticRegression {
        /// One weight vector per class.
        weights: Vec<Vec<f64>>,
        /// One intercept per class.
        intercepts: Vec<f64>,
        /// Class labels in order.
        classes: Vec<String>,
    },
    /// Decision tree for classification.
    DecisionTreeClassifier {
        /// Root of the decision tree.
        tree: DecisionTreeNode,
        /// Class labels in order.
        classes: Vec<String>,
    },
    /// Decision tree for regression.
    DecisionTreeRegressor {
        /// Root of the decision tree.
        tree: DecisionTreeNode,
    },
    /// Ensemble of decision trees (classification).
    RandomForestClassifier {
        /// One decision tree per ensemble member.
        trees: Vec<DecisionTreeNode>,
        /// Class labels in order.
        classes: Vec<String>,
    },
    /// Ensemble of decision trees (regression).
    RandomForestRegressor {
        /// One decision tree per ensemble member.
        trees: Vec<DecisionTreeNode>,
    },
    /// SVM classifier (linear kernel: w, b).
    SvmClassifier {
        /// One weight vector per class (one-vs-rest).
        weights: Vec<Vec<f64>>,
        /// One intercept per class.
        intercepts: Vec<f64>,
        /// Class labels in order.
        classes: Vec<String>,
    },
    /// SVM regressor (linear kernel: w, b).
    SvmRegressor {
        /// Learned weight vector.
        weights: Vec<f64>,
        /// Bias term.
        intercept: f64,
    },
    /// K-Means centroids.
    KMeans {
        /// Cluster centroids (one vector per cluster).
        centroids: Vec<Vec<f64>>,
    },
    /// DBSCAN fitted labels.
    Dbscan {
        /// Core point coordinates.
        core_points: Vec<Vec<f64>>,
        /// Cluster label for each core point.
        core_labels: Vec<i32>,
        /// Epsilon neighbourhood radius.
        eps: f64,
    },
    /// Gaussian Naive Bayes per-class statistics.
    GaussianNaiveBayes {
        /// Prior probability for each class.
        class_priors: Vec<f64>,
        /// Mean of each feature per class.
        class_means: Vec<Vec<f64>>,
        /// Variance of each feature per class.
        class_variances: Vec<Vec<f64>>,
        /// Class labels in order.
        classes: Vec<String>,
    },
    /// ElasticNet weights.
    ElasticNet {
        /// Learned weight vector.
        weights: Vec<f64>,
        /// Bias term.
        intercept: f64,
    },
    /// KNN stores the training data.
    Knn {
        /// Training feature matrix.
        x_train: Vec<Vec<f64>>,
        /// Training target values (class labels or numeric).
        y_train: Vec<String>,
        /// Number of nearest neighbours.
        k: usize,
    },
    /// PCA components.
    Pca {
        /// Principal component vectors (rows).
        components: Vec<Vec<f64>>,
        /// Feature means (for centering).
        mean: Vec<f64>,
        /// Explained variance per component.
        explained_variance: Vec<f64>,
    },
    /// GMM parameters.
    GaussianMixture {
        /// Mixing weight per component.
        weights: Vec<f64>,
        /// Mean vector per component.
        means: Vec<Vec<f64>>,
        /// Diagonal covariance per component.
        covariances: Vec<Vec<f64>>,
    },
    /// Gradient Boosting Classifier (one-vs-all, trees per class).
    GradientBoostingClassifier {
        /// Initial F0 per class (log-odds).
        initial_f0: Vec<f64>,
        /// Trees per class (class_idx -> sequence of trees).
        trees_per_class: Vec<Vec<DecisionTreeNode>>,
        /// Learning rate.
        learning_rate: f64,
        /// Class labels in order.
        classes: Vec<String>,
    },
    /// Gradient Boosting Regressor.
    GradientBoostingRegressor {
        /// Initial prediction (mean of y).
        initial_mean: f64,
        /// Sequence of trees predicting residuals.
        trees: Vec<DecisionTreeNode>,
        /// Learning rate.
        learning_rate: f64,
    },
    /// AdaBoost Classifier.
    AdaBoostClassifier {
        /// Decision stumps.
        stumps: Vec<DecisionTreeNode>,
        /// Alpha (weight) per stump.
        alphas: Vec<f64>,
        /// Class labels in order.
        classes: Vec<String>,
    },
    /// AdaBoost Regressor.
    AdaBoostRegressor {
        /// Decision stumps.
        stumps: Vec<DecisionTreeNode>,
        /// Weight per stump.
        alphas: Vec<f64>,
    },
    /// Isolation Forest for anomaly detection.
    IsolationForest {
        /// Isolation tree nodes.
        trees: Vec<IsolationTreeNode>,
        /// Contamination fraction.
        contamination: f64,
        /// Anomaly score threshold.
        threshold: f64,
    },
    /// Spectral clustering.
    SpectralClustering {
        /// Cluster centroids in embedding space.
        cluster_centers: Vec<Vec<f64>>,
        /// Training data (for nearest-neighbor prediction).
        x_train: Vec<Vec<f64>>,
        /// Training labels.
        labels: Vec<usize>,
        /// RBF kernel width.
        gamma: f64,
    },
    /// t-SNE embedding.
    Tsne {
        /// Low-dimensional embedding.
        embedding: Vec<Vec<f64>>,
        /// Original training data (for nearest-neighbor projection).
        x_train: Vec<Vec<f64>>,
        /// Number of output components.
        n_components: usize,
    },
    /// UMAP embedding.
    Umap {
        /// Low-dimensional embedding.
        embedding: Vec<Vec<f64>>,
        /// Original training data (for nearest-neighbor projection).
        x_train: Vec<Vec<f64>>,
        /// Number of output components.
        n_components: usize,
    },
    /// ARIMA time-series model.
    Arima {
        /// AR coefficients.
        ar_coeffs: Vec<f64>,
        /// MA coefficients.
        ma_coeffs: Vec<f64>,
        /// Differencing order.
        d: usize,
        /// Last values for forecasting (used when differencing).
        last_values: Vec<f64>,
        /// Series mean.
        mean: f64,
    },
    /// Bayesian linear regression.
    BayesianLinearRegression {
        /// Posterior mean of weights.
        posterior_mean: Vec<f64>,
        /// Posterior precision matrix (diagonal).
        posterior_precision: Vec<f64>,
        /// Noise variance.
        noise_variance: f64,
    },
    /// Bayesian logistic regression.
    BayesianLogisticRegression {
        /// Weight vectors per class.
        weights: Vec<Vec<f64>>,
        /// Intercepts per class.
        intercepts: Vec<f64>,
        /// Class labels.
        classes: Vec<String>,
        /// Diagonal of Hessian (for uncertainty).
        hessian_diag: Vec<Vec<f64>>,
    },
}

impl TrainedArtifact {
    /// Return the number of input features the model expects, if it can be
    /// determined from the serialized parameters.
    pub fn feature_count(&self) -> Option<usize> {
        match self {
            Self::LinearRegression { weights, .. } => Some(weights.len()),
            Self::LogisticRegression { weights, .. } => weights.first().map(|w| w.len()),
            Self::SvmClassifier { weights, .. } => weights.first().map(|w| w.len()),
            Self::SvmRegressor { weights, .. } => Some(weights.len()),
            Self::ElasticNet { weights, .. } => Some(weights.len()),
            Self::KMeans { centroids, .. } => centroids.first().map(|c| c.len()),
            Self::Dbscan { core_points, .. } => core_points.first().map(|p| p.len()),
            Self::GaussianNaiveBayes { class_means, .. } => class_means.first().map(|m| m.len()),
            Self::Knn { x_train, .. } => x_train.first().map(|r| r.len()),
            Self::Pca { mean, .. } => Some(mean.len()),
            Self::GaussianMixture { means, .. } => means.first().map(|m| m.len()),
            Self::DecisionTreeClassifier { .. }
            | Self::DecisionTreeRegressor { .. }
            | Self::RandomForestClassifier { .. }
            | Self::RandomForestRegressor { .. }
            | Self::GradientBoostingClassifier { .. }
            | Self::GradientBoostingRegressor { .. }
            | Self::AdaBoostClassifier { .. }
            | Self::AdaBoostRegressor { .. } => None,
            Self::IsolationForest { .. }
            | Self::SpectralClustering { .. }
            | Self::Tsne { .. }
            | Self::Umap { .. } => None,
            Self::Arima { .. } => Some(1),
            Self::BayesianLinearRegression { posterior_mean, .. } => Some(posterior_mean.len()),
            Self::BayesianLogisticRegression { weights, .. } => weights.first().map(|w| w.len()),
        }
    }
}

/// Wrapper that stores a trained model artifact along with optional
/// preprocessing parameters so they can be applied at inference time.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ArtifactBundle {
    /// The trained model.
    pub artifact: TrainedArtifact,
    /// Feature scaler parameters (None = no scaling).
    pub scaler: Option<ScalerParams>,
    /// Ordered feature column names used during training.
    #[serde(default)]
    pub feature_names: Vec<String>,
    /// Target column name (empty for unsupervised models).
    #[serde(default)]
    pub target_name: String,
    /// Dataset ID used for training.
    #[serde(default)]
    pub dataset_id: String,
}

/// Node in an isolation tree.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum IsolationTreeNode {
    /// Internal split node.
    Split {
        /// Index of the feature to split on.
        feature_idx: usize,
        /// Split threshold.
        threshold: f64,
        /// Left child.
        left: Box<IsolationTreeNode>,
        /// Right child.
        right: Box<IsolationTreeNode>,
    },
    /// Leaf node (external node).
    Leaf {
        /// Size of the subtree (for path length normalisation).
        size: usize,
    },
}

/// Node in a decision tree.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum DecisionTreeNode {
    /// Internal split node.
    Split {
        /// Index of the feature to split on.
        feature_idx: usize,
        /// Split threshold (left if feature <= threshold).
        threshold: f64,
        /// Left child (feature <= threshold).
        left: Box<DecisionTreeNode>,
        /// Right child (feature > threshold).
        right: Box<DecisionTreeNode>,
    },
    /// Leaf node with a prediction value.
    /// For classification: stores the class label.
    /// For regression: stores the predicted value.
    Leaf {
        /// Predicted class label or numeric value.
        value: String,
    },
}

impl DecisionTreeNode {
    /// Predict a single sample through the tree.
    pub fn predict(&self, features: &[f64]) -> String {
        match self {
            DecisionTreeNode::Split {
                feature_idx,
                threshold,
                left,
                right,
            } => {
                if features.get(*feature_idx).copied().unwrap_or(0.0) <= *threshold {
                    left.predict(features)
                } else {
                    right.predict(features)
                }
            }
            DecisionTreeNode::Leaf { value } => value.clone(),
        }
    }
}

// ---------------------------------------------------------------------------
// ClassicalModelKind -- the main adapter struct
// ---------------------------------------------------------------------------

/// Wrapper that adapts classical ML algorithms to the unified trait hierarchy.
///
/// Each instance represents a **model kind** (not a trained model). The
/// [`Trainable::train`] method produces a [`TrainedArtifact`] that is persisted
/// to disk and loaded back for prediction.
pub struct ClassicalModelKind {
    /// Machine-readable ID (e.g., `"classical-linear-regression"`).
    pub(crate) id: String,
    /// Human-readable name (e.g., `"Linear Regression"`).
    pub(crate) name: String,
    /// Which algorithm this kind wraps.
    pub(crate) algorithm: ClassicalAlgorithm,
    /// Educational content for this model kind.
    pub(crate) education: EducationContent,
    /// Hyperparameter schema for UI generation.
    pub(crate) hyperparams: HyperparameterSchema,
    /// Data requirements for training.
    pub(crate) data_reqs: DataRequirements,
    /// Cached trained artifact (loaded for prediction).
    pub(crate) artifact: Arc<Mutex<Option<TrainedArtifact>>>,
}

impl ClassicalModelKind {
    /// Create a new [`ClassicalModelKind`] for the given algorithm.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        algorithm: ClassicalAlgorithm,
        education: EducationContent,
        hyperparams: HyperparameterSchema,
        data_reqs: DataRequirements,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            algorithm,
            education,
            hyperparams,
            data_reqs,
            artifact: Arc::new(Mutex::new(None)),
        }
    }

    /// Get the algorithm variant.
    pub fn algorithm(&self) -> ClassicalAlgorithm {
        self.algorithm
    }

    /// Load a trained artifact from disk (JSON).
    ///
    /// Supports both bare [`TrainedArtifact`] files and [`ArtifactBundle`]
    /// files (as produced by [`train`](Self::train)).
    pub fn load_artifact(&self, path: &str) -> Result<TrainedArtifact, ModelError> {
        let data = std::fs::read_to_string(path).map_err(ModelError::Io)?;
        let artifact: TrainedArtifact = serde_json::from_str::<ArtifactBundle>(&data)
            .map(|b| b.artifact)
            .or_else(|_| serde_json::from_str::<TrainedArtifact>(&data))?;
        let mut guard = self
            .artifact
            .lock()
            .map_err(|e| ModelError::Other(e.to_string()))?;
        *guard = Some(artifact.clone());
        Ok(artifact)
    }

    /// Save a trained artifact to disk (JSON).
    pub fn save_artifact(artifact: &TrainedArtifact, path: &str) -> Result<(), ModelError> {
        if let Some(parent) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(parent)?;
        }
        let data = serde_json::to_string_pretty(artifact)?;
        std::fs::write(path, data)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Trait implementations
// ---------------------------------------------------------------------------

impl ModelKind for ClassicalModelKind {
    fn id(&self) -> &str {
        &self.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn category(&self) -> ModelCategory {
        ModelCategory::Classical
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            trainable: true,
            streamable: false,
            gpu_accelerated: false,
            exportable_onnx: true,
            has_education: true,
            pretrained_available: false,
        }
    }

    fn predict(
        &self,
        input: ModelInput,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    > {
        Box::pin(async move {
            let guard = self
                .artifact
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let artifact = guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained artifact loaded. Train the model first or load an artifact.".into(),
                )
            })?;

            let features = match &input {
                ModelInput::Tabular(v) => v.iter().map(|x| *x as f64).collect::<Vec<f64>>(),
                ModelInput::TabularBatch(rows) => {
                    // For batch, we predict the first row; full batch handled separately.
                    if rows.is_empty() {
                        return Err(ModelError::InvalidInput("Empty batch".into()));
                    }
                    rows[0].iter().map(|x| *x as f64).collect()
                }
                _ => {
                    return Err(ModelError::InvalidInput(
                        "Classical models require Tabular or TabularBatch input".into(),
                    ))
                }
            };

            predict_with_artifact(artifact, &features, &input)
        })
    }
}

impl Trainable for ClassicalModelKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        self.hyperparams.clone()
    }

    fn data_requirements(&self) -> DataRequirements {
        self.data_reqs.clone()
    }

    fn train(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<TrainResult, ModelError>> + Send + '_>,
    > {
        let algorithm = self.algorithm;
        let id = self.id.clone();
        let artifact_cache = Arc::clone(&self.artifact);

        logger.log_message(&format!("Starting training for {}", id));
        logger.log_message(&format!(
            "Config: split={:.0}%, strategy={:?}, preprocessing={:?}, missing={:?}, eval={:?}",
            config.validation_split * 100.0,
            config.split_strategy,
            config.preprocessing,
            config.missing_value_strategy,
            config.evaluation_strategy,
        ));

        let result = self.train_sync(config, logger, algorithm, id.clone(), artifact_cache);

        Box::pin(async move { result })
    }

    fn evaluate(
        &self,
        config: EvalConfig,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<EvalResult, ModelError>> + Send + '_>,
    > {
        let algorithm = self.algorithm;
        let artifact_cache = Arc::clone(&self.artifact);

        Box::pin(async move {
            let artifact = {
                let guard = artifact_cache
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                match guard.as_ref() {
                    Some(a) => a.clone(),
                    None => {
                        let data = std::fs::read_to_string(&config.artifact_path)
                            .map_err(ModelError::Io)?;
                        serde_json::from_str::<TrainedArtifact>(&data)?
                    }
                }
            };

            #[cfg(feature = "data")]
            let dataset = {
                crate::data::samples::load_sample(&config.dataset_id).ok_or_else(|| {
                    ModelError::InvalidInput(format!("Dataset '{}' not found", config.dataset_id))
                })?
            };
            #[cfg(not(feature = "data"))]
            return Err(ModelError::NotSupported(
                "Evaluation requires the 'data' feature to be enabled".into(),
            ));

            #[cfg(feature = "data")]
            {
                let data = dataset.data.as_ref().ok_or_else(|| {
                    ModelError::InvalidInput("Dataset has no in-memory data".into())
                })?;

                let n_cols = data.len();
                let n_rows = dataset.row_count;
                let n_feature_cols = if algorithm.is_supervised() {
                    n_cols - 1
                } else {
                    n_cols
                };

                let mut x_eval: Vec<Vec<f64>> = Vec::with_capacity(n_rows);
                for row_idx in 0..n_rows {
                    let mut row = Vec::with_capacity(n_feature_cols);
                    for col_idx in 0..n_feature_cols {
                        let val = data[col_idx].get_as_f64(row_idx).unwrap_or(0.0);
                        row.push(val);
                    }
                    x_eval.push(row);
                }

                let y_eval: Vec<String> = if algorithm.is_supervised() {
                    (0..n_rows)
                        .map(|i| data[n_cols - 1].get_as_str(i).unwrap_or_default())
                        .collect()
                } else {
                    vec![]
                };

                let metrics =
                    super::kinds::evaluate_algorithm(&artifact, algorithm, &x_eval, &y_eval)?;
                let confusion_matrix = if algorithm.is_classification() {
                    Some(super::kinds::compute_confusion_matrix(
                        &artifact, &x_eval, &y_eval,
                    ))
                } else {
                    None
                };

                Ok(EvalResult {
                    metrics,
                    confusion_matrix,
                    per_class_metrics: None,
                })
            }
        })
    }
}

impl ClassicalModelKind {
    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
        algorithm: ClassicalAlgorithm,
        id: String,
        artifact_cache: Arc<Mutex<Option<TrainedArtifact>>>,
    ) -> Result<TrainResult, ModelError> {
        let start = std::time::Instant::now();
        logger.log_message(&format!("Loading dataset '{}'", config.dataset_id));

        #[cfg(feature = "data")]
        let dataset = {
            crate::data::samples::load_sample(&config.dataset_id).ok_or_else(|| {
                ModelError::InvalidInput(format!(
                    "Dataset '{}' not found. Available: {:?}",
                    config.dataset_id,
                    crate::data::samples::available_samples()
                ))
            })?
        };
        #[cfg(not(feature = "data"))]
        return Err(ModelError::NotSupported(
            "Training requires the 'data' feature to be enabled".into(),
        ));

        #[cfg(feature = "data")]
        {
            use crate::core::traits::{
                ClassWeightStrategy, EvaluationStrategy, MissingValueStrategy, Preprocessing,
                SplitStrategyConfig,
            };

            let data = dataset
                .data
                .as_ref()
                .ok_or_else(|| ModelError::InvalidInput("Dataset has no in-memory data".into()))?;

            let n_cols = data.len();
            if n_cols < 2 && algorithm.is_supervised() {
                return Err(ModelError::InvalidInput(
                    "Dataset must have at least 2 columns (features + target)".into(),
                ));
            }

            let n_rows = dataset.row_count;
            logger.log_message(&format!(
                "Dataset loaded: {} rows, {} columns",
                n_rows, n_cols
            ));

            // -- Resolve target and feature columns --
            let target_col_idx = if algorithm.is_supervised() {
                if let Some(ref tc) = config.target_column {
                    dataset.schema.column_index(tc).ok_or_else(|| {
                        ModelError::InvalidInput(format!("Target column '{}' not found", tc))
                    })?
                } else {
                    n_cols - 1
                }
            } else {
                usize::MAX
            };

            let feature_col_indices: Vec<usize> = if let Some(ref fc) = config.feature_columns {
                fc.iter()
                    .map(|name| {
                        dataset.schema.column_index(name).ok_or_else(|| {
                            ModelError::InvalidInput(format!("Feature column '{}' not found", name))
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?
            } else {
                (0..n_cols)
                    .filter(|&i| !algorithm.is_supervised() || i != target_col_idx)
                    .collect()
            };

            let numeric_feature_indices: Vec<usize> = feature_col_indices
                .iter()
                .copied()
                .filter(|&i| {
                    matches!(
                        dataset.schema.columns[i].column_type,
                        crate::data::dataset::ColumnType::Float64
                            | crate::data::dataset::ColumnType::Int64
                    )
                })
                .collect();

            let n_feature_cols = numeric_feature_indices.len();

            let feature_names: Vec<String> = numeric_feature_indices
                .iter()
                .map(|&i| dataset.schema.columns[i].name.clone())
                .collect();

            // Build feature matrix
            let mut x: Vec<Vec<f64>> = Vec::with_capacity(n_rows);
            for row_idx in 0..n_rows {
                let mut row = Vec::with_capacity(n_feature_cols);
                for &col_idx in &numeric_feature_indices {
                    let val = data[col_idx].get_as_f64(row_idx).unwrap_or(f64::NAN);
                    row.push(val);
                }
                x.push(row);
            }

            // Build target vector
            let y: Vec<String> = if algorithm.is_supervised() {
                (0..n_rows)
                    .map(|i| data[target_col_idx].get_as_str(i).unwrap_or_default())
                    .collect()
            } else {
                vec![]
            };

            // -- Missing value handling --
            let (mut x, y) = match config.missing_value_strategy {
                MissingValueStrategy::DropRows => {
                    let mut x_out = Vec::new();
                    let mut y_out = Vec::new();
                    for (i, row) in x.iter().enumerate() {
                        if row.iter().all(|v| v.is_finite()) {
                            x_out.push(row.clone());
                            if !y.is_empty() {
                                y_out.push(y[i].clone());
                            }
                        }
                    }
                    (x_out, y_out)
                }
                MissingValueStrategy::MeanImputation | MissingValueStrategy::MedianImputation => {
                    let use_median =
                        config.missing_value_strategy == MissingValueStrategy::MedianImputation;
                    let mut fill_vals = vec![0.0_f64; n_feature_cols];
                    for j in 0..n_feature_cols {
                        let finite: Vec<f64> =
                            x.iter().map(|r| r[j]).filter(|v| v.is_finite()).collect();
                        if finite.is_empty() {
                            fill_vals[j] = 0.0;
                        } else if use_median {
                            let mut sorted = finite.clone();
                            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
                            let mid = sorted.len() / 2;
                            fill_vals[j] = if sorted.len() % 2 == 0 {
                                (sorted[mid - 1] + sorted[mid]) / 2.0
                            } else {
                                sorted[mid]
                            };
                        } else {
                            fill_vals[j] = finite.iter().sum::<f64>() / finite.len() as f64;
                        }
                    }
                    for row in x.iter_mut() {
                        for (j, v) in row.iter_mut().enumerate() {
                            if !v.is_finite() {
                                *v = fill_vals[j];
                            }
                        }
                    }
                    (x, y)
                }
            };

            // Validate target compatibility with algorithm type
            if algorithm.is_regression() && !y.is_empty() {
                if let Some(sample) = y.first() {
                    if sample.parse::<f64>().is_err() {
                        let target_col = &dataset.schema.columns[target_col_idx];
                        return Err(ModelError::InvalidInput(format!(
                                "Regression model '{}' requires a numeric target column, but '{}' \
                                 contains non-numeric values (e.g. '{}').  Use a classification model \
                                 instead, or choose a dataset with a numeric target.",
                                id, target_col.name, sample,
                            )));
                    }
                }
            }

            logger.log_message(&format!(
                "Preprocessing: {} samples, {} features (missing value strategy: {:?})",
                x.len(),
                if x.is_empty() { 0 } else { x[0].len() },
                config.missing_value_strategy
            ));

            // -- Feature scaling --
            let scaler = match config.preprocessing {
                Preprocessing::Standardize => {
                    logger.log_message("Applying standardization (z-score scaling)");
                    Some(ScalerParams::fit_standardize(&x))
                }
                Preprocessing::Normalize => {
                    logger.log_message("Applying normalization (min-max scaling)");
                    Some(ScalerParams::fit_normalize(&x))
                }
                Preprocessing::None => None,
            };
            if let Some(ref s) = scaler {
                s.transform(&mut x);
            }

            // -- Compute class weights (for classification) --
            if algorithm.is_classification()
                && config.class_weight == ClassWeightStrategy::Balanced
                && !y.is_empty()
            {
                let mut counts: HashMap<String, usize> = HashMap::new();
                for label in &y {
                    *counts.entry(label.clone()).or_insert(0) += 1;
                }
                let n = y.len() as f64;
                let n_classes = counts.len() as f64;
                let weights: HashMap<String, f64> = counts
                    .iter()
                    .map(|(c, &cnt)| (c.clone(), n / (n_classes * cnt as f64)))
                    .collect();
                tracing::info!(model = %id, ?weights, "Using balanced class weights");
            }

            // -- Build split strategy --
            let target_col_name = if algorithm.is_supervised() {
                dataset.schema.columns[target_col_idx].name.clone()
            } else {
                String::new()
            };

            let split_strategy = match config.split_strategy {
                SplitStrategyConfig::Stratified if algorithm.is_supervised() => {
                    crate::data::splitting::SplitStrategy::Stratified {
                        test_ratio: config.validation_split,
                        target_column: target_col_name.clone(),
                        seed: config.random_seed,
                    }
                }
                SplitStrategyConfig::TimeSeries => {
                    crate::data::splitting::SplitStrategy::TimeSeries {
                        test_ratio: config.validation_split,
                        time_column: String::new(),
                    }
                }
                _ => crate::data::splitting::SplitStrategy::Random {
                    test_ratio: config.validation_split,
                    seed: config.random_seed,
                },
            };

            // -- Train + evaluate (holdout or k-fold) --
            logger.log_message(&format!(
                "Training {:?} with {:?} evaluation",
                algorithm, config.evaluation_strategy
            ));

            let (artifact, final_metrics) = match config.evaluation_strategy {
                EvaluationStrategy::KFold { k } => {
                    logger.log_message(&format!("Running {}-fold cross validation", k));
                    let n = x.len();
                    let fold_indices = {
                        let tmp_ds = crate::data::dataset::DatasetHandle {
                            id: "tmp".into(),
                            name: "tmp".into(),
                            schema: dataset.schema.clone(),
                            row_count: n,
                            source: crate::data::dataset::DataSource::InMemory,
                            created_at: 0,
                            data: None,
                        };
                        crate::data::splitting::kfold_splits(&tmp_ds, k, config.random_seed)?
                    };

                    let mut all_metrics: Vec<HashMap<String, f64>> = Vec::new();
                    let mut last_artifact = None;
                    for (fold_i, fold) in fold_indices.iter().enumerate() {
                        let x_train: Vec<Vec<f64>> =
                            fold.train_indices.iter().map(|&i| x[i].clone()).collect();
                        let y_train: Vec<String> =
                            fold.train_indices.iter().map(|&i| y[i].clone()).collect();
                        let x_val: Vec<Vec<f64>> =
                            fold.test_indices.iter().map(|&i| x[i].clone()).collect();
                        let y_val: Vec<String> =
                            fold.test_indices.iter().map(|&i| y[i].clone()).collect();

                        let art = super::kinds::train_algorithm(
                            algorithm,
                            &x_train,
                            &y_train,
                            &config.hyperparameters,
                        )?;
                        let metrics =
                            super::kinds::evaluate_algorithm(&art, algorithm, &x_val, &y_val)?;
                        logger.log_epoch(fold_i, &metrics);
                        logger.log_message(&format!("Fold {}/{} complete", fold_i + 1, k));
                        all_metrics.push(metrics);
                        last_artifact = Some(art);
                    }

                    let mut avg_metrics: HashMap<String, f64> = HashMap::new();
                    if !all_metrics.is_empty() {
                        for m in &all_metrics {
                            for (key, &val) in m {
                                *avg_metrics.entry(key.clone()).or_insert(0.0) += val;
                            }
                        }
                        let n_folds = all_metrics.len() as f64;
                        for val in avg_metrics.values_mut() {
                            *val /= n_folds;
                        }
                    }
                    avg_metrics.insert("n_folds".into(), k as f64);

                    (last_artifact.unwrap(), avg_metrics)
                }
                EvaluationStrategy::Holdout => {
                    let data_split = crate::data::splitting::split(&dataset, split_strategy)?;

                    let x_train: Vec<Vec<f64>> = data_split
                        .train_indices
                        .iter()
                        .map(|&i| x[i].clone())
                        .collect();
                    let y_train: Vec<String> = if !y.is_empty() {
                        data_split
                            .train_indices
                            .iter()
                            .map(|&i| y[i].clone())
                            .collect()
                    } else {
                        vec![]
                    };
                    let x_val: Vec<Vec<f64>> = data_split
                        .test_indices
                        .iter()
                        .map(|&i| x[i].clone())
                        .collect();
                    let y_val: Vec<String> = if !y.is_empty() {
                        data_split
                            .test_indices
                            .iter()
                            .map(|&i| y[i].clone())
                            .collect()
                    } else {
                        vec![]
                    };

                    logger.log_message(&format!(
                        "Split complete: {} train, {} validation samples",
                        x_train.len(),
                        x_val.len()
                    ));
                    logger.log_message("Training model...");
                    let artifact = super::kinds::train_algorithm(
                        algorithm,
                        &x_train,
                        &y_train,
                        &config.hyperparameters,
                    )?;
                    logger.log_message("Evaluating on validation set...");
                    let metrics =
                        super::kinds::evaluate_algorithm(&artifact, algorithm, &x_val, &y_val)?;
                    logger.log_epoch(0, &metrics);
                    (artifact, metrics)
                }
            };

            // Save artifact bundle (includes scaler for inference)
            let bundle = ArtifactBundle {
                artifact: artifact.clone(),
                scaler,
                feature_names: feature_names.clone(),
                target_name: target_col_name.clone(),
                dataset_id: config.dataset_id.clone(),
            };
            let artifact_path = format!("./data/artifacts/{}/{}.json", id, chrono_lite_timestamp());
            {
                if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let json_data = serde_json::to_string_pretty(&bundle)?;
                std::fs::write(&artifact_path, json_data)?;
            }

            // Cache the artifact
            {
                let mut guard = artifact_cache
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(artifact);
            }

            let elapsed = start.elapsed().as_secs_f64();
            logger.log_message(&format!(
                "Training complete in {:.2}s — artifact saved to {}",
                elapsed, artifact_path
            ));
            for (k, v) in &final_metrics {
                logger.log_metric(k, *v, 0);
            }

            Ok(TrainResult {
                artifact_path,
                final_metrics,
                epochs_completed: 1,
                training_time_secs: elapsed,
            })
        }
    }
}

impl Educatable for ClassicalModelKind {
    fn education_content(&self) -> EducationContent {
        self.education.clone()
    }
}

// ---------------------------------------------------------------------------
// Prediction dispatch
// ---------------------------------------------------------------------------

/// Dispatch prediction to the appropriate algorithm.
pub(crate) fn predict_with_artifact(
    artifact: &TrainedArtifact,
    features: &[f64],
    input: &ModelInput,
) -> Result<ModelOutput, ModelError> {
    match artifact {
        TrainedArtifact::LinearRegression { weights, intercept } => {
            let y = dot(weights, features) + intercept;
            match input {
                ModelInput::TabularBatch(rows) => {
                    let preds: Vec<f64> = rows
                        .iter()
                        .map(|r| {
                            let feats: Vec<f64> = r.iter().map(|x| *x as f64).collect();
                            dot(weights, &feats) + intercept
                        })
                        .collect();
                    Ok(ModelOutput::RegressionBatch(preds))
                }
                _ => Ok(ModelOutput::Regression(y)),
            }
        }
        TrainedArtifact::LogisticRegression {
            weights,
            intercepts,
            classes,
        } => {
            let scores: Vec<f64> = weights
                .iter()
                .zip(intercepts.iter())
                .map(|(w, b)| dot(w, features) + b)
                .collect();
            let probs = softmax(&scores);
            let (max_idx, _) =
                probs
                    .iter()
                    .enumerate()
                    .fold((0, f64::NEG_INFINITY), |(mi, mv), (i, &v)| {
                        if v > mv {
                            (i, v)
                        } else {
                            (mi, mv)
                        }
                    });
            let probabilities: Vec<(String, f64)> = classes
                .iter()
                .zip(probs.iter())
                .map(|(c, &p)| (c.clone(), p))
                .collect();
            Ok(ModelOutput::Classification {
                class: classes[max_idx].clone(),
                probabilities,
            })
        }
        TrainedArtifact::DecisionTreeClassifier { tree, classes: _ } => {
            let pred = tree.predict(features);
            Ok(ModelOutput::Classification {
                class: pred.clone(),
                probabilities: vec![(pred, 1.0)],
            })
        }
        TrainedArtifact::DecisionTreeRegressor { tree } => {
            let pred: f64 = tree.predict(features).parse().unwrap_or(0.0);
            Ok(ModelOutput::Regression(pred))
        }
        TrainedArtifact::RandomForestClassifier { trees, classes } => {
            let mut votes: HashMap<String, usize> = HashMap::new();
            for tree in trees {
                let pred = tree.predict(features);
                *votes.entry(pred).or_insert(0) += 1;
            }
            let total = trees.len() as f64;
            let mut probabilities: Vec<(String, f64)> = classes
                .iter()
                .map(|c| {
                    let count = votes.get(c).copied().unwrap_or(0);
                    (c.clone(), count as f64 / total)
                })
                .collect();
            probabilities
                .sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            let class = probabilities
                .first()
                .map(|(c, _)| c.clone())
                .unwrap_or_default();
            Ok(ModelOutput::Classification {
                class,
                probabilities,
            })
        }
        TrainedArtifact::RandomForestRegressor { trees } => {
            let preds: Vec<f64> = trees
                .iter()
                .map(|t| t.predict(features).parse::<f64>().unwrap_or(0.0))
                .collect();
            let mean = preds.iter().sum::<f64>() / preds.len() as f64;
            Ok(ModelOutput::Regression(mean))
        }
        TrainedArtifact::SvmClassifier {
            weights,
            intercepts,
            classes,
        } => {
            let scores: Vec<f64> = weights
                .iter()
                .zip(intercepts.iter())
                .map(|(w, b)| dot(w, features) + b)
                .collect();
            let probs = softmax(&scores);
            let (max_idx, _) =
                probs
                    .iter()
                    .enumerate()
                    .fold((0, f64::NEG_INFINITY), |(mi, mv), (i, &v)| {
                        if v > mv {
                            (i, v)
                        } else {
                            (mi, mv)
                        }
                    });
            let probabilities: Vec<(String, f64)> = classes
                .iter()
                .zip(probs.iter())
                .map(|(c, &p)| (c.clone(), p))
                .collect();
            Ok(ModelOutput::Classification {
                class: classes[max_idx].clone(),
                probabilities,
            })
        }
        TrainedArtifact::SvmRegressor { weights, intercept } => {
            Ok(ModelOutput::Regression(dot(weights, features) + intercept))
        }
        TrainedArtifact::KMeans { centroids } => {
            let (closest, _) = centroids
                .iter()
                .enumerate()
                .map(|(i, c)| (i, euclidean_distance(features, c)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((0, 0.0));
            Ok(ModelOutput::Cluster(closest))
        }
        TrainedArtifact::Dbscan {
            core_points,
            core_labels,
            eps,
        } => {
            // Assign to nearest core point
            let mut min_dist = f64::MAX;
            let mut label = -1i32;
            for (i, cp) in core_points.iter().enumerate() {
                let d = euclidean_distance(features, cp);
                if d < min_dist && d <= *eps {
                    min_dist = d;
                    label = core_labels[i];
                }
            }
            if label < 0 {
                Ok(ModelOutput::Cluster(usize::MAX)) // noise
            } else {
                Ok(ModelOutput::Cluster(label as usize))
            }
        }
        TrainedArtifact::GaussianNaiveBayes {
            class_priors,
            class_means,
            class_variances,
            classes,
        } => {
            let mut best_class = 0;
            let mut best_score = f64::NEG_INFINITY;
            let mut scores = Vec::new();
            for (c, (prior, (means, vars))) in class_priors
                .iter()
                .zip(class_means.iter().zip(class_variances.iter()))
                .enumerate()
            {
                let mut log_prob = prior.ln();
                for (j, &x) in features.iter().enumerate() {
                    if j < means.len() {
                        let mu = means[j];
                        let var = vars[j].max(1e-9);
                        log_prob +=
                            -0.5 * ((x - mu).powi(2) / var + var.ln() + std::f64::consts::TAU.ln());
                    }
                }
                scores.push(log_prob);
                if log_prob > best_score {
                    best_score = log_prob;
                    best_class = c;
                }
            }
            let probs = softmax(&scores);
            let probabilities: Vec<(String, f64)> = classes
                .iter()
                .zip(probs.iter())
                .map(|(c, &p)| (c.clone(), p))
                .collect();
            Ok(ModelOutput::Classification {
                class: classes[best_class].clone(),
                probabilities,
            })
        }
        TrainedArtifact::ElasticNet { weights, intercept } => {
            Ok(ModelOutput::Regression(dot(weights, features) + intercept))
        }
        TrainedArtifact::Knn {
            x_train,
            y_train,
            k,
        } => {
            let mut dists: Vec<(usize, f64)> = x_train
                .iter()
                .enumerate()
                .map(|(i, x)| (i, euclidean_distance(features, x)))
                .collect();
            dists.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            let k = (*k).min(dists.len());

            // Check if targets are numeric (regression) or categorical (classification)
            let is_numeric = y_train.iter().all(|y| y.parse::<f64>().is_ok());
            if is_numeric {
                let sum: f64 = dists[..k]
                    .iter()
                    .map(|(i, _)| y_train[*i].parse::<f64>().unwrap_or(0.0))
                    .sum();
                Ok(ModelOutput::Regression(sum / k as f64))
            } else {
                let mut votes: HashMap<String, usize> = HashMap::new();
                for (i, _) in &dists[..k] {
                    *votes.entry(y_train[*i].clone()).or_insert(0) += 1;
                }
                let (class, _) = votes
                    .iter()
                    .max_by_key(|(_, &v)| v)
                    .map(|(c, v)| (c.clone(), *v))
                    .unwrap_or_default();
                let total = k as f64;
                let probabilities: Vec<(String, f64)> = votes
                    .iter()
                    .map(|(c, &v)| (c.clone(), v as f64 / total))
                    .collect();
                Ok(ModelOutput::Classification {
                    class,
                    probabilities,
                })
            }
        }
        TrainedArtifact::Pca {
            components, mean, ..
        } => {
            // Project input onto principal components
            let centered: Vec<f64> = features
                .iter()
                .zip(mean.iter())
                .map(|(&x, &m)| x - m)
                .collect();
            let projected: Vec<f32> = components
                .iter()
                .map(|comp| dot(comp, &centered) as f32)
                .collect();
            Ok(ModelOutput::Tensor(ModelTensor::Dense {
                shape: vec![projected.len()],
                data: projected,
            }))
        }
        TrainedArtifact::GradientBoostingClassifier {
            initial_f0,
            trees_per_class,
            learning_rate,
            classes,
        } => {
            let mut scores: Vec<f64> = initial_f0.clone();
            for (c, trees) in trees_per_class.iter().enumerate() {
                if c < scores.len() {
                    for tree in trees {
                        let pred: f64 = tree.predict(features).parse().unwrap_or(0.0);
                        scores[c] += learning_rate * pred;
                    }
                }
            }
            let probs = softmax(&scores);
            let (max_idx, _) =
                probs
                    .iter()
                    .enumerate()
                    .fold((0, f64::NEG_INFINITY), |(mi, mv), (i, &v)| {
                        if v > mv {
                            (i, v)
                        } else {
                            (mi, mv)
                        }
                    });
            let probabilities: Vec<(String, f64)> = classes
                .iter()
                .zip(probs.iter())
                .map(|(c, &p)| (c.clone(), p))
                .collect();
            Ok(ModelOutput::Classification {
                class: classes[max_idx].clone(),
                probabilities,
            })
        }
        TrainedArtifact::GradientBoostingRegressor {
            initial_mean,
            trees,
            learning_rate,
        } => {
            let mut pred = *initial_mean;
            for tree in trees {
                let tree_pred: f64 = tree.predict(features).parse().unwrap_or(0.0);
                pred += learning_rate * tree_pred;
            }
            Ok(ModelOutput::Regression(pred))
        }
        TrainedArtifact::AdaBoostClassifier {
            stumps,
            alphas,
            classes,
        } => {
            let mut scores: Vec<f64> = vec![0.0; classes.len()];
            for (stump, &alpha) in stumps.iter().zip(alphas.iter()) {
                let pred = stump.predict(features);
                if let Some(idx) = classes.iter().position(|c| c == &pred) {
                    scores[idx] += alpha;
                }
            }
            let (max_idx, _) =
                scores
                    .iter()
                    .enumerate()
                    .fold((0, f64::NEG_INFINITY), |(mi, mv), (i, &v)| {
                        if v > mv {
                            (i, v)
                        } else {
                            (mi, mv)
                        }
                    });
            let total: f64 = scores.iter().sum();
            let probabilities: Vec<(String, f64)> = if total > 0.0 {
                classes
                    .iter()
                    .zip(scores.iter())
                    .map(|(c, &s)| (c.clone(), s / total))
                    .collect()
            } else {
                classes
                    .iter()
                    .map(|c| (c.clone(), 1.0 / classes.len() as f64))
                    .collect()
            };
            Ok(ModelOutput::Classification {
                class: classes[max_idx].clone(),
                probabilities,
            })
        }
        TrainedArtifact::AdaBoostRegressor { stumps, alphas } => {
            let mut weighted_sum = 0.0;
            let mut alpha_sum = 0.0;
            for (stump, &alpha) in stumps.iter().zip(alphas.iter()) {
                let pred: f64 = stump.predict(features).parse().unwrap_or(0.0);
                weighted_sum += alpha * pred;
                alpha_sum += alpha;
            }
            let pred = if alpha_sum > 0.0 {
                weighted_sum / alpha_sum
            } else {
                0.0
            };
            Ok(ModelOutput::Regression(pred))
        }
        TrainedArtifact::GaussianMixture {
            weights,
            means,
            covariances,
        } => {
            // Assign to component with highest responsibility
            let k = weights.len();
            let mut responsibilities = Vec::with_capacity(k);
            for i in 0..k {
                let n_features = means[i].len();
                let mut log_prob = weights[i].ln();
                for j in 0..n_features {
                    let mu = means[i][j];
                    let var = covariances[i].get(j).copied().unwrap_or(1.0).max(1e-9);
                    log_prob += -0.5
                        * ((features[j] - mu).powi(2) / var
                            + var.ln()
                            + std::f64::consts::TAU.ln());
                }
                responsibilities.push(log_prob);
            }
            let (max_idx, _) = responsibilities
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((0, &0.0));
            Ok(ModelOutput::Cluster(max_idx))
        }
        TrainedArtifact::IsolationForest {
            trees,
            contamination: _,
            threshold,
        } => {
            let avg_path = isolation_forest_path_length(features, trees);
            let score = 2.0_f64.powf(-avg_path / c_n(features.len()));
            let is_anomaly = score >= *threshold;
            Ok(ModelOutput::AnomalyScore { score, is_anomaly })
        }
        TrainedArtifact::SpectralClustering {
            x_train, labels, ..
        } => {
            // Assign to cluster of nearest training point
            let (nearest_idx, _) = x_train
                .iter()
                .enumerate()
                .map(|(i, x)| (i, euclidean_distance(features, x)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((0, 0.0));
            let cluster = labels.get(nearest_idx).copied().unwrap_or(0);
            Ok(ModelOutput::Cluster(cluster))
        }
        TrainedArtifact::Tsne {
            embedding, x_train, ..
        }
        | TrainedArtifact::Umap {
            embedding, x_train, ..
        } => {
            // Nearest-neighbor projection: return embedding of nearest training point
            let (nearest_idx, _) = x_train
                .iter()
                .enumerate()
                .map(|(i, x)| (i, euclidean_distance(features, x)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((0, 0.0));
            let row = embedding.get(nearest_idx).cloned().unwrap_or_default();
            Ok(ModelOutput::Tensor(ModelTensor::Dense {
                shape: vec![row.len()],
                data: row.iter().map(|&x| x as f32).collect(),
            }))
        }
        TrainedArtifact::Arima {
            ar_coeffs,
            ma_coeffs,
            d,
            last_values,
            mean,
        } => {
            // One-step forecast (simplified: use last value as input)
            let forecast = arima_forecast_one(ar_coeffs, ma_coeffs, *d, last_values, *mean);
            Ok(ModelOutput::Regression(forecast))
        }
        TrainedArtifact::BayesianLinearRegression { posterior_mean, .. } => {
            // Use posterior mean as point estimate (intercept in last position if stored)
            let n = posterior_mean.len();
            let intercept = if n > 0 { posterior_mean[n - 1] } else { 0.0 };
            let weights = if n > 1 { &posterior_mean[..n - 1] } else { &[] };
            let y = dot(weights, features) + intercept;
            Ok(ModelOutput::Regression(y))
        }
        TrainedArtifact::BayesianLogisticRegression {
            weights,
            intercepts,
            classes,
            ..
        } => {
            let scores: Vec<f64> = weights
                .iter()
                .zip(intercepts.iter())
                .map(|(w, b)| dot(w, features) + b)
                .collect();
            let probs = softmax(&scores);
            let (max_idx, _) =
                probs
                    .iter()
                    .enumerate()
                    .fold((0, f64::NEG_INFINITY), |(mi, mv), (i, &v)| {
                        if v > mv {
                            (i, v)
                        } else {
                            (mi, mv)
                        }
                    });
            let probabilities: Vec<(String, f64)> = classes
                .iter()
                .zip(probs.iter())
                .map(|(c, &p)| (c.clone(), p))
                .collect();
            Ok(ModelOutput::Classification {
                class: classes[max_idx].clone(),
                probabilities,
            })
        }
    }
}

/// Path length for a point through isolation forest.
fn isolation_forest_path_length(features: &[f64], trees: &[IsolationTreeNode]) -> f64 {
    let n = trees.len();
    if n == 0 {
        return 0.0;
    }
    let sum: f64 = trees
        .iter()
        .map(|t| path_length_recursive(features, t, 0))
        .sum();
    sum / n as f64
}

fn path_length_recursive(features: &[f64], node: &IsolationTreeNode, depth: usize) -> f64 {
    match node {
        IsolationTreeNode::Split {
            feature_idx,
            threshold,
            left,
            right,
        } => {
            let val = features.get(*feature_idx).copied().unwrap_or(0.0);
            if val <= *threshold {
                path_length_recursive(features, left, depth + 1)
            } else {
                path_length_recursive(features, right, depth + 1)
            }
        }
        IsolationTreeNode::Leaf { size } => {
            let depth = depth as f64;
            let size = *size as f64;
            depth + c_n(size.max(2.0) as usize)
        }
    }
}

fn c_n(n: usize) -> f64 {
    if n <= 1 {
        0.0
    } else {
        2.0 * ((n - 1) as f64).ln() + 0.5772156649 - 2.0 * (n - 1) as f64 / n as f64
    }
}

fn arima_forecast_one(
    ar_coeffs: &[f64],
    ma_coeffs: &[f64],
    d: usize,
    last_values: &[f64],
    mean: f64,
) -> f64 {
    let _ = (ma_coeffs, d, last_values);
    if ar_coeffs.is_empty() {
        return mean;
    }
    let mut pred = mean;
    for (i, &c) in ar_coeffs.iter().enumerate() {
        if i < last_values.len() {
            pred += c * (last_values[i] - mean);
        }
    }
    pred
}

// ---------------------------------------------------------------------------
// Math helpers
// ---------------------------------------------------------------------------

/// Dot product of two vectors.
pub(crate) fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(&x, &y)| x * y).sum()
}

/// Euclidean distance between two vectors.
pub(crate) fn euclidean_distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter()
        .zip(b.iter())
        .map(|(&x, &y)| (x - y).powi(2))
        .sum::<f64>()
        .sqrt()
}

/// Softmax over a vector of scores.
pub(crate) fn softmax(scores: &[f64]) -> Vec<f64> {
    let max = scores.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let exps: Vec<f64> = scores.iter().map(|&s| (s - max).exp()).collect();
    let sum: f64 = exps.iter().sum();
    exps.iter().map(|&e| e / sum).collect()
}

/// Simple timestamp for artifact naming (no chrono dependency).
fn chrono_lite_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{}", ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dot_product() {
        assert!((dot(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]) - 32.0).abs() < 1e-9);
    }

    #[test]
    fn test_euclidean_distance() {
        let d = euclidean_distance(&[0.0, 0.0], &[3.0, 4.0]);
        assert!((d - 5.0).abs() < 1e-9);
    }

    #[test]
    fn test_softmax() {
        let probs = softmax(&[1.0, 2.0, 3.0]);
        let sum: f64 = probs.iter().sum();
        assert!((sum - 1.0).abs() < 1e-9);
        assert!(probs[2] > probs[1]);
        assert!(probs[1] > probs[0]);
    }

    #[test]
    fn test_decision_tree_node_predict() {
        let tree = DecisionTreeNode::Split {
            feature_idx: 0,
            threshold: 5.0,
            left: Box::new(DecisionTreeNode::Leaf { value: "A".into() }),
            right: Box::new(DecisionTreeNode::Leaf { value: "B".into() }),
        };
        assert_eq!(tree.predict(&[3.0, 1.0]), "A");
        assert_eq!(tree.predict(&[7.0, 1.0]), "B");
    }

    #[test]
    fn test_linfa_algorithm_classification() {
        assert!(ClassicalAlgorithm::LogisticRegression.is_classification());
        assert!(!ClassicalAlgorithm::LinearRegression.is_classification());
        assert!(!ClassicalAlgorithm::KMeans.is_classification());
    }

    #[test]
    fn test_linfa_algorithm_regression() {
        assert!(ClassicalAlgorithm::LinearRegression.is_regression());
        assert!(!ClassicalAlgorithm::LogisticRegression.is_regression());
    }

    #[test]
    fn test_linfa_algorithm_unsupervised() {
        assert!(ClassicalAlgorithm::KMeans.is_unsupervised());
        assert!(ClassicalAlgorithm::Pca.is_unsupervised());
        assert!(!ClassicalAlgorithm::LinearRegression.is_unsupervised());
    }
}
