//! Image data loading, batching, and Burn tensor conversion.
//!
//! Provides [`ImageDataConfig`] for describing image properties,
//! [`ImageDataset`] for holding loaded image data with class labels,
//! [`ImageBatcher`] for converting image data to 4D Burn tensors,
//! and [`ImageBatch`] as the output type for training.

use burn::tensor::{backend::Backend, Tensor};

use super::augmentation::ImageAugmentation;

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for image data loading and normalization.
///
/// Describes the expected image dimensions, number of channels,
/// and per-channel normalization statistics.
///
/// # Examples
///
/// ```rust
/// use product_os_models::dl::cnn::image_batcher::ImageDataConfig;
///
/// let config = ImageDataConfig::mnist();
/// assert_eq!(config.image_size, (28, 28));
/// assert_eq!(config.channels, 1);
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImageDataConfig {
    /// Image size as `(height, width)`.
    pub image_size: (usize, usize),
    /// Number of channels: 1 for greyscale, 3 for RGB.
    pub channels: usize,
    /// Per-channel mean for normalization.
    pub normalize_mean: Vec<f32>,
    /// Per-channel standard deviation for normalization.
    pub normalize_std: Vec<f32>,
}

impl ImageDataConfig {
    /// Configuration for MNIST-style images (28x28 greyscale).
    pub fn mnist() -> Self {
        Self {
            image_size: (28, 28),
            channels: 1,
            normalize_mean: vec![0.1307],
            normalize_std: vec![0.3081],
        }
    }

    /// Configuration for CIFAR-10-style images (32x32 RGB).
    pub fn cifar10() -> Self {
        Self {
            image_size: (32, 32),
            channels: 3,
            normalize_mean: vec![0.4914, 0.4822, 0.4465],
            normalize_std: vec![0.2470, 0.2435, 0.2616],
        }
    }

    /// Configuration for ImageNet-style images (224x224 RGB).
    pub fn imagenet(size: usize) -> Self {
        Self {
            image_size: (size, size),
            channels: 3,
            normalize_mean: vec![0.485, 0.456, 0.406],
            normalize_std: vec![0.229, 0.224, 0.225],
        }
    }

    /// Total number of pixels per image (C * H * W).
    pub fn total_pixels(&self) -> usize {
        self.channels * self.image_size.0 * self.image_size.1
    }

    /// Normalize a single pixel value (0–255) to a float in the normalized range.
    pub fn normalize_pixel(&self, value: f32, channel: usize) -> f32 {
        let scaled = value / 255.0;
        (scaled - self.normalize_mean[channel]) / self.normalize_std[channel]
    }
}

impl Default for ImageDataConfig {
    fn default() -> Self {
        Self::mnist()
    }
}

// ---------------------------------------------------------------------------
// Dataset
// ---------------------------------------------------------------------------

/// An in-memory image dataset with class labels.
///
/// Each image is stored as a flat `Vec<f32>` in CHW order (channels-first),
/// with pixel values in the range `[0, 255]`. Normalization is applied
/// during batching.
#[derive(Debug, Clone)]
pub struct ImageDataset {
    /// Image pixel data: one `Vec<f32>` per image, in CHW order, values 0–255.
    pub images: Vec<Vec<f32>>,
    /// Class label index for each image.
    pub labels: Vec<usize>,
    /// Human-readable class names.
    pub classes: Vec<String>,
    /// Image configuration (dimensions, normalization).
    pub config: ImageDataConfig,
}

impl ImageDataset {
    /// Number of images in the dataset.
    pub fn len(&self) -> usize {
        self.images.len()
    }

    /// Whether the dataset is empty.
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Number of classes.
    pub fn n_classes(&self) -> usize {
        self.classes.len()
    }

    /// Load from the platform's tabular MNIST subset format.
    ///
    /// The tabular format has 784 pixel columns (pixel_0..pixel_783) and
    /// a `label` column. This converts to CHW image tensors (1x28x28).
    #[cfg(feature = "data")]
    pub fn from_mnist_tabular(
        dataset: &crate::data::dataset::DatasetHandle,
    ) -> Result<Self, String> {
        use crate::data::dataset::ColumnData;

        let data = dataset.data.as_ref().ok_or("Dataset has no data")?;
        let n_cols = data.len();
        let n_pixels = n_cols - 1; // last column is the label

        // Validate: should have 784 pixel columns + 1 label
        if n_pixels != 784 {
            return Err(format!(
                "Expected 784 pixel columns for MNIST, got {}",
                n_pixels
            ));
        }

        let n_rows = dataset.row_count;

        // Extract labels
        let label_col = &data[n_cols - 1];
        let label_strings: Vec<String> = match label_col {
            ColumnData::Str(vals) => vals
                .iter()
                .map(|v| v.as_deref().unwrap_or("0").to_string())
                .collect(),
            _ => return Err("Label column must be string/categorical".into()),
        };

        // Determine unique classes (sorted)
        let mut classes: Vec<String> = label_strings.iter().cloned().collect();
        classes.sort();
        classes.dedup();

        // Map labels to indices
        let labels: Vec<usize> = label_strings
            .iter()
            .map(|l| classes.iter().position(|c| c == l).unwrap_or(0))
            .collect();

        // Extract pixel data row by row, already in CHW order (1 channel)
        let mut images = Vec::with_capacity(n_rows);
        for row in 0..n_rows {
            let mut pixels = Vec::with_capacity(n_pixels);
            for col in 0..n_pixels {
                let val = match &data[col] {
                    ColumnData::Float64(vals) => vals[row].unwrap_or(0.0) as f32,
                    ColumnData::Int64(vals) => vals[row].unwrap_or(0) as f32,
                    _ => 0.0,
                };
                pixels.push(val);
            }
            images.push(pixels);
        }

        Ok(Self {
            images,
            labels,
            classes,
            config: ImageDataConfig::mnist(),
        })
    }
}

// ---------------------------------------------------------------------------
// Batcher
// ---------------------------------------------------------------------------

/// A batch of images as Burn tensors, ready for CNN forward pass.
///
/// - `images`: shape `[batch_size, channels, height, width]`
/// - `labels`: shape `[batch_size]` containing class indices
pub struct ImageBatch<B: Backend> {
    /// Image tensor of shape `[B, C, H, W]`.
    pub images: Tensor<B, 4>,
    /// Label tensor of shape `[B]` (class indices as integers).
    pub labels: Tensor<B, 1, burn::tensor::Int>,
    /// One-hot encoded labels of shape `[B, n_classes]`.
    pub targets_onehot: Tensor<B, 2>,
}

/// Bridges an [`ImageDataset`] to Burn 4D tensors for CNN training.
///
/// Handles normalization and optional data augmentation.
pub struct ImageBatcher {
    /// Image configuration.
    config: ImageDataConfig,
    /// Optional augmentation pipeline.
    augmentation: Option<ImageAugmentation>,
    /// Number of classes (for one-hot encoding).
    n_classes: usize,
}

impl ImageBatcher {
    /// Create a new image batcher.
    pub fn new(
        config: ImageDataConfig,
        augmentation: Option<ImageAugmentation>,
        n_classes: usize,
    ) -> Self {
        Self {
            config,
            augmentation,
            n_classes,
        }
    }

    /// Create a batch of images and labels as Burn tensors.
    ///
    /// # Arguments
    ///
    /// * `images` - Slice of raw pixel data (CHW, 0–255 range)
    /// * `labels` - Corresponding class indices
    /// * `device` - Burn device to place tensors on
    /// * `apply_augmentation` - Whether to apply augmentation (true for training)
    pub fn batch<B: Backend>(
        &self,
        images: &[Vec<f32>],
        labels: &[usize],
        device: &B::Device,
        apply_augmentation: bool,
    ) -> ImageBatch<B> {
        let batch_size = images.len();
        let (h, w) = self.config.image_size;
        let c = self.config.channels;
        let pixels_per_image = c * h * w;

        // Normalize and optionally augment each image, then flatten into one big vec
        let mut flat_data = Vec::with_capacity(batch_size * pixels_per_image);

        for img in images {
            let mut normalized = self.normalize_image(img);

            // Apply augmentation on the normalized [C, H, W] image
            if apply_augmentation {
                if let Some(ref aug) = self.augmentation {
                    normalized = aug.apply_chw(&normalized, c, h, w);
                }
            }

            flat_data.extend_from_slice(&normalized);
        }

        let images_tensor =
            Tensor::<B, 1>::from_floats(&flat_data[..], device).reshape([batch_size, c, h, w]);

        // Labels as integer tensor
        let label_data: Vec<i64> = labels.iter().map(|&l| l as i64).collect();
        // Build Int tensor using from_data
        let labels_tensor = Tensor::<B, 1, burn::tensor::Int>::from_data(
            burn::tensor::TensorData::new(label_data, [batch_size]),
            device,
        );

        // One-hot encode labels
        let mut onehot_data = vec![0.0f32; batch_size * self.n_classes];
        for (i, &label) in labels.iter().enumerate() {
            if label < self.n_classes {
                onehot_data[i * self.n_classes + label] = 1.0;
            }
        }
        let targets_onehot = Tensor::<B, 1>::from_floats(&onehot_data[..], device)
            .reshape([batch_size, self.n_classes]);

        ImageBatch {
            images: images_tensor,
            labels: labels_tensor,
            targets_onehot,
        }
    }

    /// Normalize an image from 0–255 range to normalized values.
    fn normalize_image(&self, raw_pixels: &[f32]) -> Vec<f32> {
        let (h, w) = self.config.image_size;
        let c = self.config.channels;
        let spatial = h * w;

        let mut normalized = Vec::with_capacity(c * spatial);
        for ch in 0..c {
            for px in 0..spatial {
                let idx = ch * spatial + px;
                let val = if idx < raw_pixels.len() {
                    raw_pixels[idx]
                } else {
                    0.0
                };
                normalized.push(self.config.normalize_pixel(val, ch));
            }
        }
        normalized
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_image_data_config_mnist() {
        let config = ImageDataConfig::mnist();
        assert_eq!(config.image_size, (28, 28));
        assert_eq!(config.channels, 1);
        assert_eq!(config.total_pixels(), 784);
    }

    #[test]
    fn test_image_data_config_cifar10() {
        let config = ImageDataConfig::cifar10();
        assert_eq!(config.image_size, (32, 32));
        assert_eq!(config.channels, 3);
        assert_eq!(config.total_pixels(), 3072);
    }

    #[test]
    fn test_image_data_config_normalization() {
        let config = ImageDataConfig::mnist();
        // 0 should map to (0/255 - 0.1307) / 0.3081
        let norm = config.normalize_pixel(0.0, 0);
        assert!((norm - (-0.1307 / 0.3081)).abs() < 1e-4);

        // 255 should map to (1.0 - 0.1307) / 0.3081
        let norm = config.normalize_pixel(255.0, 0);
        assert!((norm - ((1.0 - 0.1307) / 0.3081)).abs() < 1e-4);
    }

    #[test]
    fn test_image_data_config_serialization() {
        let config = ImageDataConfig::mnist();
        let json = serde_json::to_string(&config).unwrap();
        let de: ImageDataConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.image_size, (28, 28));
        assert_eq!(de.channels, 1);
    }

    #[test]
    fn test_image_dataset_basic() {
        let dataset = ImageDataset {
            images: vec![vec![128.0; 784]; 10],
            labels: vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
            classes: (0..10).map(|i| i.to_string()).collect(),
            config: ImageDataConfig::mnist(),
        };
        assert_eq!(dataset.len(), 10);
        assert!(!dataset.is_empty());
        assert_eq!(dataset.n_classes(), 10);
    }

    #[test]
    fn test_image_batcher_creates_correct_shapes() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = ImageDataConfig::mnist();
        let batcher = ImageBatcher::new(config, None, 10);

        let images = vec![vec![128.0f32; 784]; 4]; // 4 images, 1x28x28
        let labels = vec![0, 3, 5, 9];

        let batch = batcher.batch::<B>(&images, &labels, &device, false);

        // Check image tensor shape: [4, 1, 28, 28]
        assert_eq!(batch.images.dims(), [4, 1, 28, 28]);

        // Check label tensor shape: [4]
        assert_eq!(batch.labels.dims(), [4]);

        // Check one-hot shape: [4, 10]
        assert_eq!(batch.targets_onehot.dims(), [4, 10]);
    }

    #[test]
    fn test_image_batcher_normalization() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = ImageDataConfig::mnist();
        let _batcher = ImageBatcher::new(config.clone(), None, 10);

        // Single pixel image (1x1x1) of value 128
        let small_config = ImageDataConfig {
            image_size: (1, 1),
            channels: 1,
            ..config
        };
        let batcher_small = ImageBatcher::new(small_config.clone(), None, 2);
        let images = vec![vec![128.0f32]];
        let labels = vec![0];

        let batch = batcher_small.batch::<B>(&images, &labels, &device, false);
        let data = batch.images.into_data().to_vec::<f32>().unwrap();

        let expected = small_config.normalize_pixel(128.0, 0);
        assert!((data[0] - expected).abs() < 1e-4);
    }

    #[cfg(feature = "data")]
    #[test]
    fn test_image_dataset_from_mnist_tabular() {
        let dataset = crate::data::samples::load_mnist_subset(50);
        let img_dataset = ImageDataset::from_mnist_tabular(&dataset).unwrap();
        assert_eq!(img_dataset.len(), 50);
        assert_eq!(img_dataset.images[0].len(), 784);
        assert!(img_dataset.n_classes() <= 10);
    }
}
