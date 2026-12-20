//! RNN model architectures: Vanilla RNN, LSTM, and GRU.
//!
//! Each model processes 3D input tensors `[batch_size, seq_len, feature_dim]`
//! and produces 2D output tensors `[batch_size, output_dim]`.

pub mod gru;
pub mod lstm;
pub mod vanilla_rnn;

/// The kind of task this RNN is being trained for.
/// Determines the output layer shape and loss function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum SequenceTask {
    /// Classify entire sequences into one of `n_classes` classes.
    Classification {
        /// Number of target classes.
        n_classes: usize,
    },
    /// Predict a continuous value from a sequence.
    Regression,
    /// Map an input sequence to an output sequence (encoder-decoder).
    SequenceToSequence,
    /// Predict the next values in a time series.
    TimeSeriesForecasting {
        /// Number of future steps to predict.
        horizon: usize,
    },
}

impl SequenceTask {
    /// Whether this task is a classification task.
    pub fn is_classification(&self) -> bool {
        matches!(self, SequenceTask::Classification { .. })
    }

    /// Get the output dimension for the given task.
    ///
    /// For `SequenceToSequence` this returns 0 since the output dimension
    /// depends on the decoder configuration.
    pub fn output_dim(&self) -> usize {
        match self {
            SequenceTask::Classification { n_classes } => *n_classes,
            SequenceTask::Regression => 1,
            SequenceTask::SequenceToSequence => 0,
            SequenceTask::TimeSeriesForecasting { horizon } => *horizon,
        }
    }
}
