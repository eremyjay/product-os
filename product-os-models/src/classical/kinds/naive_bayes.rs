//! Gaussian Naive Bayes classifier.

use std::collections::HashMap;

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Gaussian Naive Bayes model kind.
pub fn naive_bayes_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-naive-bayes",
        "Gaussian Naive Bayes",
        ClassicalAlgorithm::GaussianNaiveBayes,
        super::super::education::naive_bayes::education(),
        HyperparameterSchema {
            parameters: vec![HyperparameterDef {
                name: "var_smoothing".into(),
                description:
                    "Portion of the largest variance added to all variances for stability.".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(1e-9),
                constraints: Some(ParamConstraints {
                    min: Some(0.0),
                    max: Some(1.0),
                    step: Some(1e-10),
                }),
            }],
        },
        DataRequirements {
            min_samples: 5,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Train Gaussian Naive Bayes.
pub fn train(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let var_smoothing = hyperparams
        .get("var_smoothing")
        .and_then(|v| v.as_f64())
        .unwrap_or(1e-9);

    let n = x_train.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }
    let d = x_train[0].len();

    // Group by class
    let mut class_data: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, label) in y_train.iter().enumerate() {
        class_data.entry(label.clone()).or_default().push(i);
    }

    let mut classes: Vec<String> = class_data.keys().cloned().collect();
    classes.sort();

    let mut class_priors = Vec::new();
    let mut class_means = Vec::new();
    let mut class_variances = Vec::new();

    // Find max variance for smoothing
    let mut max_var = 0.0f64;
    for indices in class_data.values() {
        for j in 0..d {
            let vals: Vec<f64> = indices.iter().map(|&i| x_train[i][j]).collect();
            let mean = vals.iter().sum::<f64>() / vals.len() as f64;
            let var = vals.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64;
            max_var = max_var.max(var);
        }
    }
    let smoothing = var_smoothing * max_var;

    for class in &classes {
        let indices = &class_data[class];
        class_priors.push(indices.len() as f64 / n as f64);

        let mut means = Vec::with_capacity(d);
        let mut variances = Vec::with_capacity(d);

        for j in 0..d {
            let vals: Vec<f64> = indices.iter().map(|&i| x_train[i][j]).collect();
            let mean = vals.iter().sum::<f64>() / vals.len() as f64;
            let var = vals.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64
                + smoothing;
            means.push(mean);
            variances.push(var);
        }

        class_means.push(means);
        class_variances.push(variances);
    }

    Ok(TrainedArtifact::GaussianNaiveBayes {
        class_priors,
        class_means,
        class_variances,
        classes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_naive_bayes_train() {
        let x = vec![
            vec![1.0, 1.0],
            vec![1.1, 1.1],
            vec![0.9, 0.9],
            vec![5.0, 5.0],
            vec![5.1, 5.1],
            vec![4.9, 4.9],
        ];
        let y: Vec<String> = vec!["A", "A", "A", "B", "B", "B"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train(&x, &y, &serde_json::json!({})).unwrap();
        if let TrainedArtifact::GaussianNaiveBayes {
            classes,
            class_priors,
            ..
        } = &artifact
        {
            assert_eq!(classes.len(), 2);
            assert!((class_priors[0] - 0.5).abs() < 1e-9);
        } else {
            unreachable!("Expected GaussianNaiveBayes artifact");
        }
    }
}
