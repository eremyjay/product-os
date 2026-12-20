//! Bundled sample datasets and synthetic data generators.
//!
//! Provides well-known ML datasets (Iris, Wine, Titanic, etc.) embedded
//! directly in the binary, plus configurable synthetic data generators
//! for classification and regression tasks.

use crate::data::dataset::*;

/// Load the Iris flower dataset (150 samples, 4 features, 3 classes).
pub fn load_iris() -> DatasetHandle {
    let sepal_length = vec![
        5.1, 4.9, 4.7, 4.6, 5.0, 5.4, 4.6, 5.0, 4.4, 4.9, 5.4, 4.8, 4.8, 4.3, 5.8, 5.7, 5.4, 5.1,
        5.7, 5.1, 5.4, 5.1, 4.6, 5.1, 4.8, 5.0, 5.0, 5.2, 5.2, 4.7, 4.8, 5.4, 5.2, 5.5, 4.9, 5.0,
        5.5, 4.9, 4.4, 5.1, 5.0, 4.5, 4.4, 5.0, 5.1, 4.8, 5.1, 4.6, 5.3, 5.0, 7.0, 6.4, 6.9, 5.5,
        6.5, 5.7, 6.3, 4.9, 6.6, 5.2, 5.0, 5.9, 6.0, 6.1, 5.6, 6.7, 5.6, 5.8, 6.2, 5.6, 5.9, 6.1,
        6.3, 6.1, 6.4, 6.6, 6.8, 6.7, 6.0, 5.7, 5.5, 5.5, 5.8, 6.0, 5.4, 6.0, 6.7, 6.3, 5.6, 5.5,
        5.5, 6.1, 5.8, 5.0, 5.6, 5.7, 5.7, 6.2, 5.1, 5.7, 6.3, 5.8, 7.1, 6.3, 6.5, 7.6, 4.9, 7.3,
        6.7, 7.2, 6.5, 6.4, 6.8, 5.7, 5.8, 6.4, 6.5, 7.7, 7.7, 6.0, 6.9, 5.6, 7.7, 6.3, 6.7, 7.2,
        6.2, 6.1, 6.4, 7.2, 7.4, 7.9, 6.4, 6.3, 6.1, 7.7, 6.3, 6.4, 6.0, 6.9, 6.7, 6.9, 5.8, 6.8,
        6.7, 6.7, 6.3, 6.5, 6.2, 5.9,
    ];
    let sepal_width = vec![
        3.5, 3.0, 3.2, 3.1, 3.6, 3.9, 3.4, 3.4, 2.9, 3.1, 3.7, 3.4, 3.0, 3.0, 4.0, 4.4, 3.9, 3.5,
        3.8, 3.8, 3.4, 3.7, 3.6, 3.3, 3.4, 3.0, 3.4, 3.5, 3.4, 3.2, 3.1, 3.4, 4.1, 4.2, 3.1, 3.2,
        3.5, 3.6, 3.0, 3.4, 3.5, 2.3, 3.2, 3.5, 3.8, 3.0, 3.8, 3.2, 3.7, 3.3, 3.2, 3.2, 3.1, 2.3,
        2.8, 2.8, 3.3, 2.4, 2.9, 2.7, 2.0, 3.0, 2.2, 2.9, 2.9, 3.1, 3.0, 2.7, 2.2, 2.5, 3.2, 2.8,
        2.5, 2.8, 3.2, 2.9, 2.8, 2.5, 2.8, 2.6, 2.4, 2.4, 2.7, 2.7, 3.0, 3.4, 3.1, 2.3, 3.0, 2.5,
        2.6, 3.0, 2.6, 2.3, 2.7, 3.0, 2.9, 2.9, 2.5, 2.8, 3.3, 2.7, 3.0, 2.9, 3.0, 3.0, 2.5, 2.9,
        2.5, 3.6, 3.2, 2.7, 3.0, 2.5, 2.8, 3.2, 3.0, 3.8, 2.6, 2.2, 3.2, 2.8, 2.8, 2.7, 3.3, 3.2,
        2.8, 3.0, 2.8, 3.0, 2.8, 3.8, 2.8, 2.8, 2.6, 3.0, 3.4, 3.1, 3.0, 3.1, 3.1, 3.1, 2.7, 3.2,
        3.3, 3.0, 2.5, 3.0, 3.4, 3.0,
    ];
    let petal_length = vec![
        1.4, 1.4, 1.3, 1.5, 1.4, 1.7, 1.4, 1.5, 1.4, 1.5, 1.5, 1.6, 1.4, 1.1, 1.2, 1.5, 1.3, 1.4,
        1.7, 1.5, 1.7, 1.5, 1.0, 1.7, 1.9, 1.6, 1.6, 1.5, 1.4, 1.6, 1.6, 1.5, 1.5, 1.4, 1.5, 1.2,
        1.3, 1.4, 1.3, 1.5, 1.3, 1.3, 1.3, 1.6, 1.9, 1.4, 1.6, 1.4, 1.5, 1.4, 4.7, 4.5, 4.9, 4.0,
        4.6, 4.5, 4.7, 3.3, 4.6, 3.9, 3.5, 4.2, 4.0, 4.7, 3.6, 4.4, 4.5, 4.1, 4.5, 3.9, 4.8, 4.0,
        4.9, 4.7, 4.3, 4.4, 4.8, 4.4, 4.5, 3.5, 3.8, 3.7, 3.9, 5.1, 4.5, 4.5, 4.7, 4.4, 4.1, 4.0,
        4.4, 4.6, 4.0, 3.3, 4.2, 4.2, 4.2, 4.3, 3.0, 4.1, 6.0, 5.1, 5.9, 5.6, 5.8, 6.6, 4.5, 6.3,
        5.8, 6.1, 5.1, 5.3, 5.5, 5.0, 5.1, 5.3, 5.5, 6.7, 6.9, 5.0, 5.7, 4.9, 6.7, 4.9, 5.7, 6.0,
        4.8, 4.9, 5.6, 5.8, 6.1, 6.4, 5.6, 5.1, 5.6, 6.1, 5.6, 5.5, 4.8, 5.4, 5.6, 5.1, 5.1, 5.9,
        5.7, 5.2, 5.0, 5.2, 5.4, 5.1,
    ];
    let petal_width = vec![
        0.2, 0.2, 0.2, 0.2, 0.2, 0.4, 0.3, 0.2, 0.2, 0.1, 0.2, 0.2, 0.1, 0.1, 0.2, 0.4, 0.4, 0.3,
        0.3, 0.3, 0.2, 0.4, 0.2, 0.5, 0.2, 0.2, 0.4, 0.2, 0.2, 0.2, 0.2, 0.4, 0.1, 0.2, 0.2, 0.2,
        0.2, 0.1, 0.2, 0.2, 0.3, 0.3, 0.2, 0.6, 0.4, 0.3, 0.2, 0.2, 0.2, 0.2, 1.4, 1.5, 1.5, 1.3,
        1.5, 1.3, 1.6, 1.0, 1.3, 1.4, 1.0, 1.5, 1.0, 1.4, 1.3, 1.4, 1.5, 1.0, 1.5, 1.1, 1.8, 1.3,
        1.5, 1.2, 1.3, 1.4, 1.4, 1.0, 1.5, 1.0, 1.1, 1.0, 1.2, 1.6, 1.5, 1.6, 1.5, 1.3, 1.3, 1.3,
        1.2, 1.4, 1.2, 1.0, 1.3, 1.2, 1.3, 1.3, 1.1, 1.3, 2.5, 1.9, 2.1, 1.8, 2.2, 2.1, 1.7, 1.8,
        1.8, 2.5, 2.0, 1.9, 2.1, 2.0, 2.4, 1.8, 1.8, 2.2, 2.3, 1.5, 2.3, 2.0, 2.0, 1.8, 2.1, 1.8,
        1.8, 1.8, 2.1, 1.6, 1.9, 2.0, 2.2, 1.5, 1.4, 2.3, 2.4, 1.8, 1.8, 2.1, 2.4, 2.3, 1.9, 2.3,
        2.5, 2.3, 1.9, 2.0, 2.3, 1.8,
    ];
    let species: Vec<Option<String>> = (0..50)
        .map(|_| Some("setosa".into()))
        .chain((0..50).map(|_| Some("versicolor".into())))
        .chain((0..50).map(|_| Some("virginica".into())))
        .collect();

    DatasetHandle {
        id: "sample-iris".into(),
        name: "Iris".into(),
        schema: DatasetSchema {
            columns: vec![
                ColumnDef {
                    name: "sepal_length".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: None,
                },
                ColumnDef {
                    name: "sepal_width".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: None,
                },
                ColumnDef {
                    name: "petal_length".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: None,
                },
                ColumnDef {
                    name: "petal_width".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: None,
                },
                ColumnDef {
                    name: "species".into(),
                    column_type: ColumnType::Categorical,
                    nullable: false,
                    unique_count: Some(3),
                },
            ],
        },
        row_count: 150,
        source: DataSource::Sample {
            name: "iris".into(),
        },
        created_at: 0,
        data: Some(vec![
            ColumnData::Float64(sepal_length.into_iter().map(Some).collect()),
            ColumnData::Float64(sepal_width.into_iter().map(Some).collect()),
            ColumnData::Float64(petal_length.into_iter().map(Some).collect()),
            ColumnData::Float64(petal_width.into_iter().map(Some).collect()),
            ColumnData::Str(species),
        ]),
    }
}

/// Load the Wine dataset (178 samples, 13 features, 3 classes).
///
/// For brevity, this returns a synthetic approximation of the Wine dataset
/// with the correct schema and reasonable sample values.
pub fn load_wine() -> DatasetHandle {
    let n = 178;
    let mut rng = SimpleRng::new(12345);

    let class_col: Vec<Option<String>> = (0..n)
        .map(|i| {
            Some(
                if i < 59 {
                    "1"
                } else if i < 130 {
                    "2"
                } else {
                    "3"
                }
                .to_string(),
            )
        })
        .collect();

    let feature_names = [
        "alcohol",
        "malic_acid",
        "ash",
        "alcalinity_of_ash",
        "magnesium",
        "total_phenols",
        "flavanoids",
        "nonflavanoid_phenols",
        "proanthocyanins",
        "color_intensity",
        "hue",
        "od280_od315_of_diluted_wines",
        "proline",
    ];
    let feature_ranges: [(f64, f64); 13] = [
        (11.0, 15.0),
        (0.7, 5.8),
        (1.3, 3.2),
        (10.0, 30.0),
        (70.0, 162.0),
        (0.9, 3.9),
        (0.3, 5.1),
        (0.1, 0.7),
        (0.4, 3.6),
        (1.2, 13.0),
        (0.5, 1.7),
        (1.2, 4.0),
        (278.0, 1680.0),
    ];

    let mut columns: Vec<ColumnData> = Vec::new();
    for &(lo, hi) in &feature_ranges {
        let vals: Vec<Option<f64>> = (0..n)
            .map(|_| Some(lo + rng.next_f64() * (hi - lo)))
            .collect();
        columns.push(ColumnData::Float64(vals));
    }
    columns.push(ColumnData::Str(class_col));

    let mut col_defs: Vec<ColumnDef> = feature_names
        .iter()
        .map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        })
        .collect();
    col_defs.push(ColumnDef {
        name: "class".into(),
        column_type: ColumnType::Categorical,
        nullable: false,
        unique_count: Some(3),
    });

    DatasetHandle {
        id: "sample-wine".into(),
        name: "Wine".into(),
        schema: DatasetSchema { columns: col_defs },
        row_count: n,
        source: DataSource::Sample {
            name: "wine".into(),
        },
        created_at: 0,
        data: Some(columns),
    }
}

/// Load the Boston Housing dataset (506 samples, 13 features, 1 target).
///
/// Returns a synthetic approximation with the correct schema.
pub fn load_boston_housing() -> DatasetHandle {
    let n = 506;
    let mut rng = SimpleRng::new(54321);

    let feature_names = [
        "CRIM", "ZN", "INDUS", "CHAS", "NOX", "RM", "AGE", "DIS", "RAD", "TAX", "PTRATIO", "B",
        "LSTAT",
    ];
    let feature_ranges: [(f64, f64); 13] = [
        (0.006, 89.0),
        (0.0, 100.0),
        (0.4, 28.0),
        (0.0, 1.0),
        (0.38, 0.87),
        (3.5, 8.8),
        (2.9, 100.0),
        (1.1, 12.1),
        (1.0, 24.0),
        (187.0, 711.0),
        (12.6, 22.0),
        (0.3, 397.0),
        (1.7, 38.0),
    ];

    let mut columns: Vec<ColumnData> = Vec::new();
    for &(lo, hi) in &feature_ranges {
        let vals: Vec<Option<f64>> = (0..n)
            .map(|_| Some(lo + rng.next_f64() * (hi - lo)))
            .collect();
        columns.push(ColumnData::Float64(vals));
    }
    // Target: MEDV
    let target: Vec<Option<f64>> = (0..n).map(|_| Some(5.0 + rng.next_f64() * 45.0)).collect();
    columns.push(ColumnData::Float64(target));

    let mut col_defs: Vec<ColumnDef> = feature_names
        .iter()
        .map(|name| ColumnDef {
            name: name.to_string(),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        })
        .collect();
    col_defs.push(ColumnDef {
        name: "MEDV".into(),
        column_type: ColumnType::Float64,
        nullable: false,
        unique_count: None,
    });

    DatasetHandle {
        id: "sample-boston-housing".into(),
        name: "Boston Housing".into(),
        schema: DatasetSchema { columns: col_defs },
        row_count: n,
        source: DataSource::Sample {
            name: "boston_housing".into(),
        },
        created_at: 0,
        data: Some(columns),
    }
}

/// Load the Titanic dataset (891 samples).
///
/// Returns a synthetic approximation with the correct schema.
pub fn load_titanic() -> DatasetHandle {
    let n = 891;
    let mut rng = SimpleRng::new(99999);

    let survived: Vec<Option<String>> = (0..n)
        .map(|_| Some(if rng.next_f64() < 0.384 { "1" } else { "0" }.to_string()))
        .collect();
    let pclass: Vec<Option<String>> = (0..n)
        .map(|_| {
            let r = rng.next_f64();
            Some(
                if r < 0.24 {
                    "1"
                } else if r < 0.51 {
                    "2"
                } else {
                    "3"
                }
                .to_string(),
            )
        })
        .collect();
    let sex: Vec<Option<String>> = (0..n)
        .map(|_| {
            Some(
                if rng.next_f64() < 0.65 {
                    "male"
                } else {
                    "female"
                }
                .to_string(),
            )
        })
        .collect();
    let age: Vec<Option<f64>> = (0..n)
        .map(|_| {
            if rng.next_f64() < 0.2 {
                None // ~20% missing
            } else {
                Some(1.0 + rng.next_f64() * 79.0)
            }
        })
        .collect();
    let fare: Vec<Option<f64>> = (0..n).map(|_| Some(rng.next_f64() * 512.0)).collect();

    DatasetHandle {
        id: "sample-titanic".into(),
        name: "Titanic".into(),
        schema: DatasetSchema {
            columns: vec![
                ColumnDef {
                    name: "survived".into(),
                    column_type: ColumnType::Categorical,
                    nullable: false,
                    unique_count: Some(2),
                },
                ColumnDef {
                    name: "pclass".into(),
                    column_type: ColumnType::Categorical,
                    nullable: false,
                    unique_count: Some(3),
                },
                ColumnDef {
                    name: "sex".into(),
                    column_type: ColumnType::Categorical,
                    nullable: false,
                    unique_count: Some(2),
                },
                ColumnDef {
                    name: "age".into(),
                    column_type: ColumnType::Float64,
                    nullable: true,
                    unique_count: None,
                },
                ColumnDef {
                    name: "fare".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: None,
                },
            ],
        },
        row_count: n,
        source: DataSource::Sample {
            name: "titanic".into(),
        },
        created_at: 0,
        data: Some(vec![
            ColumnData::Str(survived),
            ColumnData::Str(pclass),
            ColumnData::Str(sex),
            ColumnData::Float64(age),
            ColumnData::Float64(fare),
        ]),
    }
}

/// Load a subset of the MNIST dataset (n samples of 28x28 pixel images).
///
/// Returns synthetic approximation with correct dimensionality.
pub fn load_mnist_subset(n: usize) -> DatasetHandle {
    let n = n.min(1000);
    let mut rng = SimpleRng::new(77777);

    // 784 pixel features + 1 label
    let mut columns: Vec<ColumnData> = Vec::new();
    for _pixel in 0..784 {
        let vals: Vec<Option<f64>> = (0..n)
            .map(|_| Some((rng.next_f64() * 255.0).round()))
            .collect();
        columns.push(ColumnData::Float64(vals));
    }

    let labels: Vec<Option<String>> = (0..n)
        .map(|_| Some(((rng.next_f64() * 10.0).floor() as u8).to_string()))
        .collect();
    columns.push(ColumnData::Str(labels));

    let mut col_defs: Vec<ColumnDef> = (0..784)
        .map(|i| ColumnDef {
            name: format!("pixel_{i}"),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        })
        .collect();
    col_defs.push(ColumnDef {
        name: "label".into(),
        column_type: ColumnType::Categorical,
        nullable: false,
        unique_count: Some(10),
    });

    DatasetHandle {
        id: "sample-mnist-subset".into(),
        name: format!("MNIST (subset of {n})"),
        schema: DatasetSchema { columns: col_defs },
        row_count: n,
        source: DataSource::Sample {
            name: "mnist_subset".into(),
        },
        created_at: 0,
        data: Some(columns),
    }
}

/// Generate a synthetic classification dataset.
pub fn generate_synthetic_classification(
    n_samples: usize,
    n_features: usize,
    n_classes: usize,
    seed: u64,
) -> DatasetHandle {
    let mut rng = SimpleRng::new(seed);

    let mut columns: Vec<ColumnData> = Vec::new();
    for _f in 0..n_features {
        let vals: Vec<Option<f64>> = (0..n_samples).map(|_| Some(rng.next_gaussian())).collect();
        columns.push(ColumnData::Float64(vals));
    }

    let labels: Vec<Option<String>> = (0..n_samples)
        .map(|_| {
            let class = (rng.next_f64() * n_classes as f64).floor() as usize;
            Some(format!("class_{class}"))
        })
        .collect();
    columns.push(ColumnData::Str(labels));

    let mut col_defs: Vec<ColumnDef> = (0..n_features)
        .map(|i| ColumnDef {
            name: format!("feature_{i}"),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        })
        .collect();
    col_defs.push(ColumnDef {
        name: "target".into(),
        column_type: ColumnType::Categorical,
        nullable: false,
        unique_count: Some(n_classes),
    });

    DatasetHandle {
        id: generate_id(),
        name: format!("Synthetic Classification ({n_samples}x{n_features}, {n_classes} classes)"),
        schema: DatasetSchema { columns: col_defs },
        row_count: n_samples,
        source: DataSource::InMemory,
        created_at: now_timestamp(),
        data: Some(columns),
    }
}

/// Generate a synthetic regression dataset.
///
/// Target = weighted sum of features + Gaussian noise.
pub fn generate_synthetic_regression(
    n_samples: usize,
    n_features: usize,
    noise: f64,
    seed: u64,
) -> DatasetHandle {
    let mut rng = SimpleRng::new(seed);

    // Generate random weights
    let weights: Vec<f64> = (0..n_features).map(|_| rng.next_gaussian()).collect();

    let mut feature_cols: Vec<Vec<Option<f64>>> = vec![Vec::new(); n_features];
    let mut target_vals: Vec<Option<f64>> = Vec::new();

    for _ in 0..n_samples {
        let mut y = 0.0;
        for f in 0..n_features {
            let x = rng.next_gaussian();
            feature_cols[f].push(Some(x));
            y += weights[f] * x;
        }
        y += noise * rng.next_gaussian();
        target_vals.push(Some(y));
    }

    let mut columns: Vec<ColumnData> = feature_cols
        .into_iter()
        .map(|v| ColumnData::Float64(v))
        .collect();
    columns.push(ColumnData::Float64(target_vals));

    let mut col_defs: Vec<ColumnDef> = (0..n_features)
        .map(|i| ColumnDef {
            name: format!("feature_{i}"),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        })
        .collect();
    col_defs.push(ColumnDef {
        name: "target".into(),
        column_type: ColumnType::Float64,
        nullable: false,
        unique_count: None,
    });

    DatasetHandle {
        id: generate_id(),
        name: format!("Synthetic Regression ({n_samples}x{n_features}, noise={noise})"),
        schema: DatasetSchema { columns: col_defs },
        row_count: n_samples,
        source: DataSource::InMemory,
        created_at: now_timestamp(),
        data: Some(columns),
    }
}

/// List the names of all available sample datasets.
pub fn available_samples() -> Vec<&'static str> {
    vec!["iris", "wine", "boston_housing", "titanic", "mnist_subset"]
}

/// Load a sample dataset by name.
///
/// Accepts both the short name (e.g. `"iris"`) and the prefixed ID form
/// (e.g. `"sample-iris"`) so that IDs returned by the dataset list endpoint
/// can be used directly for training.
pub fn load_sample(name: &str) -> Option<DatasetHandle> {
    let key = name.strip_prefix("sample-").unwrap_or(name);
    match key {
        "iris" => Some(load_iris()),
        "wine" => Some(load_wine()),
        "boston_housing" | "boston-housing" => Some(load_boston_housing()),
        "titanic" => Some(load_titanic()),
        "mnist_subset" | "mnist-subset" => Some(load_mnist_subset(100)),
        _ => None,
    }
}

// ---- Simple PRNG for deterministic data generation (no external dep) ----

struct SimpleRng {
    state: u64,
}

impl SimpleRng {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Box-Muller transform for Gaussian samples.
    fn next_gaussian(&mut self) -> f64 {
        let u1 = self.next_f64().max(1e-15);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_load_iris() {
        let ds = load_iris();
        assert_eq!(ds.row_count, 150);
        assert_eq!(ds.schema.columns.len(), 5);
        assert_eq!(ds.schema.columns[4].name, "species");
        assert_eq!(ds.schema.columns[4].column_type, ColumnType::Categorical);
        let data = ds.data.as_ref().unwrap();
        assert_eq!(data.len(), 5);
        assert_eq!(data[0].len(), 150);
    }

    #[test]
    fn test_load_wine() {
        let ds = load_wine();
        assert_eq!(ds.row_count, 178);
        assert_eq!(ds.schema.columns.len(), 14); // 13 features + 1 class
    }

    #[test]
    fn test_load_boston_housing() {
        let ds = load_boston_housing();
        assert_eq!(ds.row_count, 506);
        assert_eq!(ds.schema.columns.len(), 14); // 13 features + 1 target
    }

    #[test]
    fn test_load_titanic() {
        let ds = load_titanic();
        assert_eq!(ds.row_count, 891);
        assert_eq!(ds.schema.columns.len(), 5);
    }

    #[test]
    fn test_load_mnist_subset() {
        let ds = load_mnist_subset(50);
        assert_eq!(ds.row_count, 50);
        assert_eq!(ds.schema.columns.len(), 785); // 784 pixels + 1 label
    }

    #[test]
    fn test_synthetic_classification() {
        let ds = generate_synthetic_classification(200, 5, 3, 42);
        assert_eq!(ds.row_count, 200);
        assert_eq!(ds.schema.columns.len(), 6); // 5 features + target
        assert_eq!(ds.schema.columns[5].column_type, ColumnType::Categorical);
    }

    #[test]
    fn test_synthetic_regression() {
        let ds = generate_synthetic_regression(200, 5, 0.1, 42);
        assert_eq!(ds.row_count, 200);
        assert_eq!(ds.schema.columns.len(), 6); // 5 features + target
        assert_eq!(ds.schema.columns[5].column_type, ColumnType::Float64);
    }

    #[test]
    fn test_available_samples() {
        let samples = available_samples();
        assert!(samples.contains(&"iris"));
        assert!(samples.contains(&"wine"));
        assert!(samples.contains(&"boston_housing"));
        assert!(samples.contains(&"titanic"));
        assert!(samples.contains(&"mnist_subset"));
    }

    #[test]
    fn test_load_sample() {
        assert!(load_sample("iris").is_some());
        assert!(load_sample("wine").is_some());
        assert!(load_sample("nonexistent").is_none());
    }
}
