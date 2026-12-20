//! Encoder-Decoder Transformer (Seq2Seq) model kinds.
//!
//! Provides:
//! - [`model::Seq2SeqModel`] -- The Burn encoder-decoder Transformer module
//! - [`kind::Seq2SeqKind`] -- The unified trait implementation
//! - [`education::seq2seq_education`] -- Educational content

pub mod education;
pub mod kind;
pub mod model;
