//! Core `Transform` trait for preprocessing operations.
//!
//! Every preprocessing step (scaler, encoder, imputer, feature selector, etc.)
//! implements the [`Transform`] trait, which provides a consistent
//! fit/transform/inverse-transform interface modelled after scikit-learn.
//!
//! # Lifecycle
//!
//! 1. **Create** a transform with its configuration (e.g., `StandardScaler::new()`).
//! 2. **Fit** on training data to learn parameters (e.g., column means).
//! 3. **Transform** new data using the learned parameters.
//! 4. Optionally **inverse-transform** to recover original values.
//! 5. **Serialize** fitted parameters for persistence / pipeline replay.

use crate::core::ModelError;
use crate::data::{DataBatch, DatasetSchema};

/// A data transformation that can be fitted on training data and applied to new data.
///
/// All transforms follow the fit/transform pattern:
///
/// ```rust,ignore
/// use product_os_models::preprocessing::Transform;
///
/// let mut scaler = StandardScaler::new();
/// scaler.fit(&train_data, &schema)?;
/// let transformed = scaler.transform(&test_data)?;
/// ```
///
/// # Thread Safety
///
/// All transforms must be `Send + Sync` so they can be used safely across
/// threads (e.g., in parallel pipeline evaluation).
pub trait Transform: Send + Sync {
    /// Human-readable name of this transform (used in logging and serialization).
    fn name(&self) -> &str;

    /// Fit the transform on training data, learning any necessary parameters.
    ///
    /// For example, a `StandardScaler` learns the per-column mean and standard
    /// deviation during fitting.
    ///
    /// # Errors
    ///
    /// Returns `ModelError::InvalidInput` if the data is incompatible with
    /// this transform, or `ModelError::Other` for unexpected failures.
    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError>;

    /// Apply the fitted transform to new data.
    ///
    /// Must be called after [`fit`](Transform::fit). Returns a new `DataBatch`
    /// with the transformation applied.
    ///
    /// # Errors
    ///
    /// Returns `ModelError::InvalidInput` if the transform has not been fitted,
    /// or if the data has an incompatible schema.
    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError>;

    /// Convenience method: fit on data, then immediately transform it.
    ///
    /// Equivalent to calling `fit()` followed by `transform()`, but may be
    /// optimized for transforms where fitting and transforming share computation.
    fn fit_transform(
        &mut self,
        data: &DataBatch,
        schema: &DatasetSchema,
    ) -> Result<DataBatch, ModelError> {
        self.fit(data, schema)?;
        self.transform(data)
    }

    /// Reverse the transform to recover the original data representation.
    ///
    /// Not all transforms support inversion (e.g., feature selection is
    /// inherently lossy). The default implementation returns
    /// `ModelError::NotSupported`.
    fn inverse_transform(&self, _data: &DataBatch) -> Result<DataBatch, ModelError> {
        Err(ModelError::NotSupported(format!(
            "{} does not support inverse transform",
            self.name()
        )))
    }

    /// Whether this transform has been fitted (i.e., parameters have been learned).
    fn is_fitted(&self) -> bool;

    /// Serialize the fitted parameters to a JSON value for persistence.
    ///
    /// The returned JSON includes enough information to reconstruct the fitted
    /// transform via [`from_json`](Transform::from_json).
    fn to_json(&self) -> Result<serde_json::Value, ModelError>;

    /// Deserialize a fitted transform from a JSON value.
    ///
    /// This is the inverse of [`to_json`](Transform::to_json).
    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError>
    where
        Self: Sized;
}

/// Helper: assert that a transform is fitted before transforming.
///
/// Returns `ModelError::InvalidInput` if `is_fitted()` returns `false`.
pub(crate) fn assert_fitted(t: &dyn Transform) -> Result<(), ModelError> {
    if !t.is_fitted() {
        return Err(ModelError::InvalidInput(format!(
            "Transform '{}' has not been fitted. Call fit() first.",
            t.name()
        )));
    }
    Ok(())
}

/// Helper: extract `f64` column data from a `DataBatch` by column index.
///
/// Converts `Int64` columns to `f64` automatically.
/// Returns `ModelError::InvalidInput` for non-numeric columns.
pub(crate) fn extract_f64_column(
    data: &DataBatch,
    col_idx: usize,
) -> Result<Vec<Option<f64>>, ModelError> {
    let col = data.columns.get(col_idx).ok_or_else(|| {
        ModelError::InvalidInput(format!("Column index {} out of range", col_idx))
    })?;
    match col {
        crate::data::ColumnData::Float64(v) => Ok(v.clone()),
        crate::data::ColumnData::Int64(v) => Ok(v.iter().map(|x| x.map(|i| i as f64)).collect()),
        _ => Err(ModelError::InvalidInput(format!(
            "Column {} is not numeric (expected Float64 or Int64)",
            col_idx
        ))),
    }
}

/// Helper: extract string column data from a `DataBatch` by column index.
pub(crate) fn extract_str_column(
    data: &DataBatch,
    col_idx: usize,
) -> Result<Vec<Option<String>>, ModelError> {
    let col = data.columns.get(col_idx).ok_or_else(|| {
        ModelError::InvalidInput(format!("Column index {} out of range", col_idx))
    })?;
    match col {
        crate::data::ColumnData::Str(v) => Ok(v.clone()),
        _ => Err(ModelError::InvalidInput(format!(
            "Column {} is not a string column",
            col_idx
        ))),
    }
}

/// Helper: find indices of numeric columns in a schema.
pub(crate) fn numeric_column_indices(schema: &DatasetSchema) -> Vec<usize> {
    schema
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            matches!(
                c.column_type,
                crate::data::ColumnType::Float64 | crate::data::ColumnType::Int64
            )
        })
        .map(|(i, _)| i)
        .collect()
}
