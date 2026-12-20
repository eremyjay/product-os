//! Recurrent Neural Networks (RNN, LSTM, GRU) for sequence processing.
//!
//! Provides:
//! - [`sequence_batcher`] -- Variable-length sequence padding, batching, and tensor conversion
//! - [`models`] -- RNN architectures (Vanilla RNN, LSTM, GRU)
//! - [`kind`] -- Unified trait implementation ([`RnnKind`](kind::RnnKind))
//! - [`education`] -- Educational content about RNNs, gating, and BPTT

pub mod education;
pub mod kind;
pub mod models;
pub mod sequence_batcher;
