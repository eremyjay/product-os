//! Deep learning: core training loop, MLP, CNN, RNN, Transformer, and more.
//!
//! This module provides the deep learning infrastructure backed by the
//! [Burn](https://burn.dev) framework. Sub-modules are gated behind
//! individual feature flags:
//!
//! | Feature | Module | Description |
//! |---------|--------|-------------|
//! | `dl-core` | [`core`] | Backend config, training loop, data bridge, checkpointing, schedulers |
//! | `dl-mlp` | `mlp` | Multi-Layer Perceptron model kind |
//! | `dl-cnn` | `cnn` | Convolutional Neural Network model kinds (Simple, VGG, ResNet) |
//! | `dl-rnn` | `rnn` | Recurrent Neural Network model kinds (Vanilla RNN, LSTM, GRU) |
//! | `dl-transformer` | `transformer` | Transformer model kinds (Text Classifier, ViT) |
//! | `dl-autoencoder` | `autoencoder` | Autoencoder and Variational Autoencoder (VAE) |
//! | `dl-embedding` | `embedding` | Text and image embedding models |
//! | `dl-gan` | `gan` | DCGAN generative adversarial network |
//! | `dl-segmentation` | `segmentation` | U-Net semantic segmentation |
//! | `dl-seq2seq` | `seq2seq` | Encoder-Decoder Transformer (Seq2Seq) |
//!
//! # Architecture
//!
//! All deep learning model kinds share the generic training loop and data
//! bridge from `dl::core`. Each architecture defines its own Burn
//! [`Module`](burn::module::Module) and wraps it in a
//! [`ModelKind`](crate::core::traits::ModelKind) implementation.

pub mod core;

#[allow(unused_imports)]
use crate::core::traits::Educatable;

#[cfg(feature = "dl-mlp")]
pub mod mlp;

#[cfg(feature = "dl-cnn")]
pub mod cnn;

#[cfg(feature = "dl-rnn")]
pub mod rnn;

#[cfg(feature = "dl-transformer")]
pub mod transformer;

#[cfg(feature = "dl-autoencoder")]
pub mod autoencoder;

#[cfg(feature = "dl-embedding")]
pub mod embedding;

#[cfg(feature = "dl-gan")]
pub mod gan;

#[cfg(feature = "dl-segmentation")]
pub mod segmentation;

#[cfg(feature = "dl-seq2seq")]
pub mod seq2seq;

#[cfg(feature = "dl-detection")]
pub mod detection;

#[cfg(feature = "dl-gnn")]
pub mod gnn;

#[cfg(feature = "dl-diffusion")]
pub mod diffusion;

#[cfg(feature = "dl-forecasting")]
pub mod forecasting;

#[cfg(feature = "dl-multi-task")]
pub mod multi_task;

use crate::core::traits::{EducationContent, ModelKind, Trainable};

/// Register all deep learning model kinds (as `ModelKind` trait objects).
///
/// Returns a `Vec` of all DL model kinds that are enabled by feature flags.
pub fn register_dl_kinds() -> Vec<Box<dyn ModelKind>> {
    #[allow(unused_mut)]
    let mut kinds: Vec<Box<dyn ModelKind>> = Vec::new();

    #[cfg(feature = "dl-mlp")]
    {
        kinds.push(Box::new(mlp::kind::MlpKind::new()));
    }

    #[cfg(feature = "dl-cnn")]
    {
        kinds.push(Box::new(cnn::kind::CnnKind::simple()));
        kinds.push(Box::new(cnn::kind::CnnKind::vgg(11)));
        kinds.push(Box::new(cnn::kind::CnnKind::resnet(18)));
    }

    #[cfg(feature = "dl-rnn")]
    {
        kinds.push(Box::new(rnn::kind::RnnKind::vanilla_rnn()));
        kinds.push(Box::new(rnn::kind::RnnKind::lstm()));
        kinds.push(Box::new(rnn::kind::RnnKind::gru()));
    }

    #[cfg(feature = "dl-transformer")]
    {
        kinds.push(Box::new(
            transformer::kind::TransformerKind::text_classifier(),
        ));
        kinds.push(Box::new(transformer::kind::TransformerKind::vit()));
    }

    #[cfg(feature = "dl-autoencoder")]
    {
        kinds.push(Box::new(autoencoder::kind::AutoencoderKind::autoencoder()));
        kinds.push(Box::new(autoencoder::kind::AutoencoderKind::vae()));
    }

    #[cfg(feature = "dl-embedding")]
    {
        kinds.push(Box::new(embedding::kind::EmbeddingKind::text()));
        kinds.push(Box::new(embedding::kind::EmbeddingKind::image()));
    }

    #[cfg(feature = "dl-gan")]
    {
        kinds.push(Box::new(gan::kind::GanKind::new()));
    }

    #[cfg(feature = "dl-segmentation")]
    {
        kinds.push(Box::new(segmentation::kind::UNetKind::new()));
    }

    #[cfg(feature = "dl-seq2seq")]
    {
        kinds.push(Box::new(seq2seq::kind::Seq2SeqKind::new()));
    }

    #[cfg(feature = "dl-detection")]
    {
        kinds.push(Box::new(detection::kind::YoloKind::v3()));
        kinds.push(Box::new(detection::kind::YoloKind::v5()));
    }

    #[cfg(feature = "dl-gnn")]
    {
        kinds.push(Box::new(gnn::kind::GnnKind::gcn()));
        kinds.push(Box::new(gnn::kind::GnnKind::gat()));
    }

    #[cfg(feature = "dl-diffusion")]
    {
        kinds.push(Box::new(diffusion::kind::DiffusionKind::new()));
    }

    #[cfg(feature = "dl-forecasting")]
    {
        kinds.push(Box::new(forecasting::kind::TftKind::new()));
    }

    #[cfg(feature = "dl-multi-task")]
    {
        kinds.push(Box::new(multi_task::kind::MultiTaskKind::new()));
    }

    kinds
}

/// Register all deep learning model kinds as `Trainable` trait objects.
pub fn register_dl_trainable_kinds() -> Vec<Box<dyn Trainable>> {
    #[allow(unused_mut)]
    let mut kinds: Vec<Box<dyn Trainable>> = Vec::new();

    #[cfg(feature = "dl-mlp")]
    {
        kinds.push(Box::new(mlp::kind::MlpKind::new()));
    }

    #[cfg(feature = "dl-cnn")]
    {
        kinds.push(Box::new(cnn::kind::CnnKind::simple()));
        kinds.push(Box::new(cnn::kind::CnnKind::vgg(11)));
        kinds.push(Box::new(cnn::kind::CnnKind::resnet(18)));
    }

    #[cfg(feature = "dl-rnn")]
    {
        kinds.push(Box::new(rnn::kind::RnnKind::vanilla_rnn()));
        kinds.push(Box::new(rnn::kind::RnnKind::lstm()));
        kinds.push(Box::new(rnn::kind::RnnKind::gru()));
    }

    #[cfg(feature = "dl-transformer")]
    {
        kinds.push(Box::new(
            transformer::kind::TransformerKind::text_classifier(),
        ));
        kinds.push(Box::new(transformer::kind::TransformerKind::vit()));
    }

    #[cfg(feature = "dl-autoencoder")]
    {
        kinds.push(Box::new(autoencoder::kind::AutoencoderKind::autoencoder()));
        kinds.push(Box::new(autoencoder::kind::AutoencoderKind::vae()));
    }

    #[cfg(feature = "dl-embedding")]
    {
        kinds.push(Box::new(embedding::kind::EmbeddingKind::text()));
        kinds.push(Box::new(embedding::kind::EmbeddingKind::image()));
    }

    #[cfg(feature = "dl-gan")]
    {
        kinds.push(Box::new(gan::kind::GanKind::new()));
    }

    #[cfg(feature = "dl-segmentation")]
    {
        kinds.push(Box::new(segmentation::kind::UNetKind::new()));
    }

    #[cfg(feature = "dl-seq2seq")]
    {
        kinds.push(Box::new(seq2seq::kind::Seq2SeqKind::new()));
    }

    #[cfg(feature = "dl-detection")]
    {
        kinds.push(Box::new(detection::kind::YoloKind::v3()));
        kinds.push(Box::new(detection::kind::YoloKind::v5()));
    }

    #[cfg(feature = "dl-gnn")]
    {
        kinds.push(Box::new(gnn::kind::GnnKind::gcn()));
        kinds.push(Box::new(gnn::kind::GnnKind::gat()));
    }

    #[cfg(feature = "dl-diffusion")]
    {
        kinds.push(Box::new(diffusion::kind::DiffusionKind::new()));
    }

    #[cfg(feature = "dl-forecasting")]
    {
        kinds.push(Box::new(forecasting::kind::TftKind::new()));
    }

    #[cfg(feature = "dl-multi-task")]
    {
        kinds.push(Box::new(multi_task::kind::MultiTaskKind::new()));
    }

    kinds
}

/// Find a deep learning model kind by its ID (returns as `Trainable`).
pub fn find_dl_kind_by_id(id: &str) -> Option<Box<dyn Trainable>> {
    register_dl_trainable_kinds()
        .into_iter()
        .find(|k| k.id() == id)
}

/// Find a DL model kind by ID that implements both Trainable and Educatable.
/// Returns the trait object and its education content for use in model detail endpoints.
pub fn find_dl_educatable_by_id(
    #[allow(unused_variables)] id: &str,
) -> Option<(Box<dyn Trainable>, EducationContent)> {
    #[cfg(feature = "dl-mlp")]
    {
        let kind = mlp::kind::MlpKind::new();
        if kind.id() == id {
            let edu = kind.education_content();
            return Some((Box::new(kind), edu));
        }
    }

    #[cfg(feature = "dl-cnn")]
    {
        let kinds = [
            cnn::kind::CnnKind::simple(),
            cnn::kind::CnnKind::vgg(11),
            cnn::kind::CnnKind::resnet(18),
        ];
        for kind in kinds {
            if kind.id() == id {
                let edu = kind.education_content();
                return Some((Box::new(kind), edu));
            }
        }
    }

    #[cfg(feature = "dl-rnn")]
    {
        let kinds = [
            rnn::kind::RnnKind::vanilla_rnn(),
            rnn::kind::RnnKind::lstm(),
            rnn::kind::RnnKind::gru(),
        ];
        for kind in kinds {
            if kind.id() == id {
                let edu = kind.education_content();
                return Some((Box::new(kind), edu));
            }
        }
    }

    #[cfg(feature = "dl-transformer")]
    {
        let kinds = [
            transformer::kind::TransformerKind::text_classifier(),
            transformer::kind::TransformerKind::vit(),
        ];
        for kind in kinds {
            if kind.id() == id {
                let edu = kind.education_content();
                return Some((Box::new(kind), edu));
            }
        }
    }

    #[cfg(feature = "dl-autoencoder")]
    {
        let kinds = [
            autoencoder::kind::AutoencoderKind::autoencoder(),
            autoencoder::kind::AutoencoderKind::vae(),
        ];
        for kind in kinds {
            if kind.id() == id {
                let edu = kind.education_content();
                return Some((Box::new(kind), edu));
            }
        }
    }

    #[cfg(feature = "dl-embedding")]
    {
        let kinds = [
            embedding::kind::EmbeddingKind::text(),
            embedding::kind::EmbeddingKind::image(),
        ];
        for kind in kinds {
            if kind.id() == id {
                let edu = kind.education_content();
                return Some((Box::new(kind), edu));
            }
        }
    }

    #[cfg(feature = "dl-gan")]
    {
        let kind = gan::kind::GanKind::new();
        if kind.id() == id {
            let edu = kind.education_content();
            return Some((Box::new(kind), edu));
        }
    }

    #[cfg(feature = "dl-segmentation")]
    {
        let kind = segmentation::kind::UNetKind::new();
        if kind.id() == id {
            let edu = kind.education_content();
            return Some((Box::new(kind), edu));
        }
    }

    #[cfg(feature = "dl-seq2seq")]
    {
        let kind = seq2seq::kind::Seq2SeqKind::new();
        if kind.id() == id {
            let edu = kind.education_content();
            return Some((Box::new(kind), edu));
        }
    }

    #[cfg(feature = "dl-detection")]
    {
        for kind in [
            detection::kind::YoloKind::v3(),
            detection::kind::YoloKind::v5(),
        ] {
            if kind.id() == id {
                let edu = kind.education_content();
                return Some((Box::new(kind), edu));
            }
        }
    }

    #[cfg(feature = "dl-gnn")]
    {
        for kind in [gnn::kind::GnnKind::gcn(), gnn::kind::GnnKind::gat()] {
            if kind.id() == id {
                let edu = kind.education_content();
                return Some((Box::new(kind), edu));
            }
        }
    }

    #[cfg(feature = "dl-diffusion")]
    {
        let kind = diffusion::kind::DiffusionKind::new();
        if kind.id() == id {
            let edu = kind.education_content();
            return Some((Box::new(kind), edu));
        }
    }

    #[cfg(feature = "dl-forecasting")]
    {
        let kind = forecasting::kind::TftKind::new();
        if kind.id() == id {
            let edu = kind.education_content();
            return Some((Box::new(kind), edu));
        }
    }

    #[cfg(feature = "dl-multi-task")]
    {
        let kind = multi_task::kind::MultiTaskKind::new();
        if kind.id() == id {
            let edu = kind.education_content();
            return Some((Box::new(kind), edu));
        }
    }

    None
}
