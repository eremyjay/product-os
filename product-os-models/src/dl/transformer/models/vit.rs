//! Vision Transformer (ViT) for image classification.
//!
//! Architecture (Dosovitskiy et al., "An Image is Worth 16x16 Words"):
//!
//! ```text
//! image -> patch_embedding (conv2d) -> flatten to sequence
//!       -> prepend [CLS] token -> + position_embedding
//!       -> [encoder_block] × N
//!       -> CLS token output -> linear -> class_logits
//! ```
//!
//! The image is split into fixed-size patches, each linearly projected
//! to `d_model` dimensions. A learnable CLS token is prepended, and
//! learnable position embeddings are added. The CLS token's final
//! representation is used for classification.

use burn::module::Param;
use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use crate::dl::transformer::encoder_block::{
    TransformerEncoderBlock, TransformerEncoderBlockConfig,
};

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for the Vision Transformer.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ViTConfig {
    /// Input image height/width (assumed square).
    pub image_size: usize,
    /// Patch height/width (must evenly divide image_size).
    pub patch_size: usize,
    /// Number of input channels (e.g., 3 for RGB, 1 for grayscale).
    pub channels: usize,
    /// Model dimension.
    pub d_model: usize,
    /// Number of attention heads.
    pub n_heads: usize,
    /// Number of encoder layers.
    pub n_layers: usize,
    /// Feed-forward inner dimension.
    pub d_ff: usize,
    /// Number of output classes.
    pub n_classes: usize,
    /// Dropout probability.
    pub dropout: f64,
}

impl Default for ViTConfig {
    fn default() -> Self {
        Self {
            image_size: 32,
            patch_size: 4,
            channels: 3,
            d_model: 64,
            n_heads: 4,
            n_layers: 2,
            d_ff: 256,
            n_classes: 10,
            dropout: 0.1,
        }
    }
}

impl ViTConfig {
    /// Number of patches: (image_size / patch_size)^2.
    pub fn n_patches(&self) -> usize {
        let grid = self.image_size / self.patch_size;
        grid * grid
    }
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// Vision Transformer (ViT) model.
///
/// Converts images into patch sequences and processes them through
/// Transformer encoder blocks for classification.
pub struct ViTModel<B: Backend> {
    /// Patch embedding via Conv2d (kernel = patch_size, stride = patch_size).
    pub patch_embedding: nn::conv::Conv2d<B>,
    /// Learnable CLS token: `[1, d_model]`.
    pub cls_token: Param<Tensor<B, 2>>,
    /// Learnable position embedding: `[n_patches + 1, d_model]`.
    pub pos_embedding: Param<Tensor<B, 2>>,
    /// Stack of Transformer encoder blocks.
    pub encoder_blocks: Vec<TransformerEncoderBlock<B>>,
    /// Classification head: d_model -> n_classes.
    pub classifier_head: nn::Linear<B>,
    /// Dropout for embeddings.
    dropout: nn::Dropout,
    /// Model configuration.
    pub config: ViTConfig,
}

impl<B: Backend> ViTModel<B> {
    /// Create a new Vision Transformer model.
    ///
    /// # Panics
    ///
    /// Panics if `image_size` is not divisible by `patch_size`.
    pub fn new(device: &B::Device, config: &ViTConfig) -> Self {
        assert!(
            config.image_size % config.patch_size == 0,
            "image_size ({}) must be divisible by patch_size ({})",
            config.image_size,
            config.patch_size,
        );

        let n_patches = config.n_patches();
        let ps = config.patch_size;

        // Patch embedding: Conv2d with kernel=patch_size, stride=patch_size
        // Input: [B, C, H, W] -> Output: [B, d_model, H/ps, W/ps]
        let patch_embedding =
            nn::conv::Conv2dConfig::new([config.channels, config.d_model], [ps, ps])
                .with_stride([ps, ps])
                .with_padding(nn::PaddingConfig2d::Explicit(0, 0))
                .init(device);

        // Learnable CLS token
        let cls_token = Param::from_tensor(Tensor::<B, 2>::zeros([1, config.d_model], device));

        // Learnable position embedding for CLS + all patches
        let pos_embedding = Param::from_tensor(Tensor::<B, 2>::zeros(
            [n_patches + 1, config.d_model],
            device,
        ));

        // Encoder blocks
        let encoder_blocks: Vec<_> = (0..config.n_layers)
            .map(|_| {
                TransformerEncoderBlock::new(
                    device,
                    &TransformerEncoderBlockConfig {
                        d_model: config.d_model,
                        n_heads: config.n_heads,
                        d_ff: config.d_ff,
                        dropout: config.dropout,
                    },
                )
            })
            .collect();

        let classifier_head = nn::LinearConfig::new(config.d_model, config.n_classes).init(device);

        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            patch_embedding,
            cls_token,
            pos_embedding,
            encoder_blocks,
            classifier_head,
            dropout,
            config: config.clone(),
        }
    }

    /// Forward pass for image classification.
    ///
    /// # Arguments
    ///
    /// * `images` - Input images: `[batch, channels, height, width]`
    ///
    /// # Returns
    ///
    /// Class logits: `[batch, n_classes]`
    /// Forward pass. When `training` is false, dropout is skipped (for inference).
    pub fn forward(&self, images: Tensor<B, 4>, training: bool) -> Tensor<B, 2> {
        let [batch_size, _c, _h, _w] = images.dims();
        let n_patches = self.config.n_patches();
        let d_model = self.config.d_model;

        // 1. Patch embedding: [B, C, H, W] -> [B, d_model, H/ps, W/ps]
        let patches = self.patch_embedding.forward(images);
        // Reshape to sequence: [B, d_model, n_patches] -> [B, n_patches, d_model]
        let patches = patches
            .reshape([batch_size, d_model, n_patches])
            .swap_dims(1, 2); // [B, n_patches, d_model]

        // 2. Prepend CLS token
        // Expand CLS token to batch: [1, d_model] -> [B, 1, d_model]
        let cls = self.cls_token.val().clone().unsqueeze::<3>(); // [1, 1, d_model]
        let cls = cls.repeat_dim(0, batch_size); // [B, 1, d_model]

        let x = Tensor::cat(vec![cls, patches], 1); // [B, n_patches+1, d_model]

        // 3. Add position embedding
        let pe = self.pos_embedding.val().clone().unsqueeze::<3>(); // [1, n_patches+1, d_model]
        let x = x + pe;

        // 4. Dropout
        let [b, s, f] = x.dims();
        let x = if training {
            self.dropout
                .forward(x.reshape([b * s, f]))
                .reshape([b, s, f])
        } else {
            x
        };

        // 5. Pass through encoder blocks
        let mut x = x;
        for block in &self.encoder_blocks {
            x = block.forward(x, None, training);
        }

        // 6. CLS token output -> classification head
        // Extract CLS token (first position): [B, d_model]
        let cls_output = x.slice([0..batch_size, 0..1, 0..d_model]);
        let cls_output = cls_output.reshape([batch_size, d_model]);

        self.classifier_head.forward(cls_output)
    }

    /// Count the total number of parameters.
    pub fn num_params(&self) -> usize {
        let n_patches = self.config.n_patches();
        let d_model = self.config.d_model;

        // Patch embedding (conv): channels * d_model * patch_size^2 + d_model (bias)
        let patch_params =
            self.config.channels * d_model * self.config.patch_size * self.config.patch_size
                + d_model;
        // CLS token
        let cls_params = d_model;
        // Position embedding
        let pos_params = (n_patches + 1) * d_model;
        // Encoder blocks
        let encoder_params: usize = self.encoder_blocks.iter().map(|b| b.num_params()).sum();
        // Classification head
        let head_params = (d_model + 1) * self.config.n_classes;

        patch_params + cls_params + pos_params + encoder_params + head_params
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;

    type B = CpuBackend;

    #[test]
    fn test_vit_config_default() {
        let config = ViTConfig::default();
        assert_eq!(config.image_size, 32);
        assert_eq!(config.patch_size, 4);
        assert_eq!(config.n_patches(), 64); // (32/4)^2
    }

    #[test]
    fn test_vit_forward_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = ViTConfig {
            image_size: 32,
            patch_size: 4,
            channels: 3,
            d_model: 64,
            n_heads: 4,
            n_layers: 2,
            d_ff: 256,
            n_classes: 10,
            dropout: 0.0,
        };

        let model = ViTModel::<B>::new(&device, &config);

        // [1, 3, 32, 32] image -> [1, 10] class logits
        let image = Tensor::<B, 4>::zeros([1, 3, 32, 32], &device);
        let output = model.forward(image, true);

        assert_eq!(output.dims(), [1, 10]);
    }

    #[test]
    fn test_vit_batch_processing() {
        let device = <<B as Backend>::Device>::default();
        let config = ViTConfig {
            image_size: 16,
            patch_size: 4,
            channels: 1,
            d_model: 32,
            n_heads: 4,
            n_layers: 1,
            d_ff: 128,
            n_classes: 5,
            dropout: 0.0,
        };

        let model = ViTModel::<B>::new(&device, &config);
        let images = Tensor::<B, 4>::zeros([4, 1, 16, 16], &device);
        let output = model.forward(images, true);

        assert_eq!(output.dims(), [4, 5]);
    }

    #[test]
    fn test_vit_n_patches() {
        let config = ViTConfig {
            image_size: 224,
            patch_size: 16,
            ..ViTConfig::default()
        };
        assert_eq!(config.n_patches(), 196); // (224/16)^2
    }

    #[test]
    fn test_vit_num_params() {
        let device = <<B as Backend>::Device>::default();
        let config = ViTConfig {
            image_size: 32,
            patch_size: 4,
            channels: 3,
            d_model: 64,
            n_heads: 4,
            n_layers: 2,
            d_ff: 256,
            n_classes: 10,
            dropout: 0.0,
        };

        let model = ViTModel::<B>::new(&device, &config);
        let params = model.num_params();
        assert!(params > 0);
    }

    #[test]
    #[should_panic(expected = "image_size")]
    fn test_vit_invalid_config() {
        let device = <<B as Backend>::Device>::default();
        let config = ViTConfig {
            image_size: 33, // not divisible by patch_size
            patch_size: 4,
            ..ViTConfig::default()
        };
        ViTModel::<B>::new(&device, &config);
    }

    #[test]
    fn test_vit_config_serialization() {
        let config = ViTConfig::default();
        let json = serde_json::to_string(&config).unwrap();
        let de: ViTConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.image_size, config.image_size);
        assert_eq!(de.patch_size, config.patch_size);
        assert_eq!(de.n_classes, config.n_classes);
    }

    #[test]
    fn test_vit_grayscale() {
        // Single-channel (grayscale) images should work
        let device = <<B as Backend>::Device>::default();
        let config = ViTConfig {
            image_size: 16,
            patch_size: 4,
            channels: 1,
            d_model: 32,
            n_heads: 4,
            n_layers: 1,
            d_ff: 128,
            n_classes: 10,
            dropout: 0.0,
        };

        let model = ViTModel::<B>::new(&device, &config);
        let image = Tensor::<B, 4>::zeros([1, 1, 16, 16], &device);
        let output = model.forward(image, true);
        assert_eq!(output.dims(), [1, 10]);
    }
}
