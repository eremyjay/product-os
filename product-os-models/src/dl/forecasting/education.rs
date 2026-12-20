//! Educational content for Temporal Fusion Transformer.
//!
//! Covers variable selection, interpretable attention, and multi-horizon forecasting.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the TFT model kind.
pub fn tft_education() -> EducationContent {
    EducationContent {
        title: "Temporal Fusion Transformer (TFT)".into(),
        summary: "A state-of-the-art architecture for multi-horizon time-series forecasting \
                  with interpretable attention and variable selection networks."
            .into(),
        theory: r#"## Temporal Fusion Transformer

The Temporal Fusion Transformer (TFT) is designed for multi-horizon time-series forecasting.
It combines variable selection networks, LSTM encoders, and multi-head attention to capture
both short-term and long-term temporal patterns.

### Architecture

1. **Variable Selection**: Learns which input features matter most at each time step.
2. **LSTM Encoder**: Captures temporal dependencies in the historical sequence.
3. **Multi-Head Attention**: Attends over the encoded sequence for interpretability.
4. **Output Projection**: Maps the representation to forecast horizon steps.

### Key Concepts

- **Known future inputs**: Covariates that are known in advance (e.g., day of week).
- **Static covariates**: Features that don't change over time (e.g., store ID).
- **Temporal self-attention**: Allows the model to focus on relevant past time steps.
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Variable Selection".into(),
                description: "TFT learns to weight input features adaptively, \
                              identifying which variables matter most at each time step."
                    .into(),
                visualization_hint: Some("variable_selection".into()),
            },
            EducationStep {
                title: "LSTM Encoding".into(),
                description: "An LSTM processes the historical sequence to capture \
                              temporal dependencies and long-range patterns."
                    .into(),
                visualization_hint: Some("lstm_encoder".into()),
            },
            EducationStep {
                title: "Interpretable Attention".into(),
                description: "Multi-head attention provides interpretable weights \
                              showing which past time steps influenced each forecast."
                    .into(),
                visualization_hint: Some("attention_weights".into()),
            },
            EducationStep {
                title: "Multi-Horizon Output".into(),
                description: "The model outputs forecasts for multiple future steps \
                              in a single forward pass."
                    .into(),
                visualization_hint: Some("forecast_horizon".into()),
            },
        ],
        use_cases: vec![
            "Demand forecasting (retail, supply chain)".into(),
            "Energy load prediction".into(),
            "Financial time-series (stock, crypto)".into(),
            "Traffic and mobility forecasting".into(),
            "Sensor and IoT data prediction".into(),
        ],
        limitations: vec![
            "Requires sufficient historical data for training".into(),
            "Computational cost scales with sequence length".into(),
            "Hyperparameter tuning can be complex".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Variable Selection Weights".into(),
                latex: r"w_i = \text{softmax}(\mathbf{W}_v \mathbf{x}_i)".into(),
                description: "Learned weights for each input variable.".into(),
            },
            Formula {
                name: "Attention".into(),
                latex: r"\text{Attention}(Q,K,V) = \text{softmax}\left(\frac{QK^T}{\sqrt{d_k}}\right)V".into(),
                description: "Scaled dot-product attention over encoder outputs.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Temporal Fusion Transformers for Interpretable Multi-horizon Time Series Forecasting".into(),
                url: Some("https://arxiv.org/abs/1912.09363".into()),
                authors: Some("Lim et al.".to_string()),
            },
        ],
        training_tips: vec![
            "Normalise or standardise time-series inputs.".into(),
            "Use appropriate sequence length (e.g., 60–90 days for daily data).".into(),
            "Include known future covariates when available.".into(),
        ],
    }
}
