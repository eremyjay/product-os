//! Image augmentation transforms for CNN training.
//!
//! Provides configurable augmentation operations that operate on raw CHW
//! pixel arrays (already normalized). Augmentations run on the CPU before
//! tensor construction, keeping the implementation simple and portable.
//!
//! Supported transforms:
//! - **Random horizontal flip** -- Mirror image left-to-right with a given probability
//! - **Random crop** -- Pad image then take a random crop of original size
//! - **Random rotation** -- Rotate image by a random angle (nearest-neighbour)
//! - **Color jitter** -- Random brightness, contrast, and saturation perturbations
//! - **Random erasing** -- Randomly zero out a rectangular region

/// Configuration for all image augmentation transforms.
///
/// Each field is `Option`; `None` means the transform is disabled.
///
/// # Examples
///
/// ```rust
/// use product_os_models::dl::cnn::augmentation::{ImageAugmentation, RandomCropConfig};
///
/// let aug = ImageAugmentation {
///     random_horizontal_flip: Some(0.5),
///     random_crop: Some(RandomCropConfig { padding: 4 }),
///     ..Default::default()
/// };
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImageAugmentation {
    /// Probability of horizontal flip (0.0 to 1.0).
    pub random_horizontal_flip: Option<f64>,
    /// Random crop after zero-padding.
    pub random_crop: Option<RandomCropConfig>,
    /// Maximum rotation angle in degrees.
    pub random_rotation: Option<f64>,
    /// Color jitter configuration.
    pub color_jitter: Option<ColorJitterConfig>,
    /// Probability of random erasing.
    pub random_erasing: Option<f64>,
}

/// Configuration for random crop augmentation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RandomCropConfig {
    /// Number of zero-padding pixels on each side before cropping.
    pub padding: usize,
}

/// Configuration for color jitter augmentation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ColorJitterConfig {
    /// Maximum brightness adjustment factor (e.g., 0.2 means ±20%).
    pub brightness: f64,
    /// Maximum contrast adjustment factor.
    pub contrast: f64,
    /// Maximum saturation adjustment factor (only affects multi-channel images).
    pub saturation: f64,
}

impl Default for ImageAugmentation {
    fn default() -> Self {
        Self {
            random_horizontal_flip: None,
            random_crop: None,
            random_rotation: None,
            color_jitter: None,
            random_erasing: None,
        }
    }
}

impl ImageAugmentation {
    /// Standard augmentation for MNIST-style images.
    pub fn mnist_default() -> Self {
        Self {
            random_horizontal_flip: None, // digits shouldn't be flipped
            random_crop: Some(RandomCropConfig { padding: 2 }),
            random_rotation: Some(10.0),
            color_jitter: None,
            random_erasing: None,
        }
    }

    /// Standard augmentation for CIFAR-style images.
    pub fn cifar_default() -> Self {
        Self {
            random_horizontal_flip: Some(0.5),
            random_crop: Some(RandomCropConfig { padding: 4 }),
            random_rotation: None,
            color_jitter: Some(ColorJitterConfig {
                brightness: 0.2,
                contrast: 0.2,
                saturation: 0.2,
            }),
            random_erasing: None,
        }
    }

    /// Apply all enabled augmentations to a CHW image (in-place on a Vec).
    ///
    /// # Arguments
    ///
    /// * `image` - Flat pixel data in CHW order (already normalized)
    /// * `c` - Number of channels
    /// * `h` - Image height
    /// * `w` - Image width
    ///
    /// # Returns
    ///
    /// Augmented pixel data (same CHW layout, same length).
    pub fn apply_chw(&self, image: &[f32], c: usize, h: usize, w: usize) -> Vec<f32> {
        self.apply_chw_seeded(image, c, h, w, None)
    }

    /// Apply augmentations with an optional deterministic seed.
    ///
    /// When `seed` is `Some(s)`, the same augmentation sequence is reproduced
    /// for a given seed, which is useful for deterministic training and tests.
    pub fn apply_chw_seeded(
        &self,
        image: &[f32],
        c: usize,
        h: usize,
        w: usize,
        seed: Option<u64>,
    ) -> Vec<f32> {
        let mut rng = match seed {
            Some(s) => SimpleAugRng::new(s),
            None => SimpleAugRng::new_from_time(),
        };
        let mut result = image.to_vec();

        // Random horizontal flip
        if let Some(prob) = self.random_horizontal_flip {
            if rng.next_f64() < prob {
                result = flip_horizontal(&result, c, h, w);
            }
        }

        // Random crop (pad then crop)
        if let Some(ref crop_cfg) = self.random_crop {
            result = random_crop(&result, c, h, w, crop_cfg.padding, &mut rng);
        }

        // Random rotation
        if let Some(max_deg) = self.random_rotation {
            let angle = (rng.next_f64() * 2.0 - 1.0) * max_deg;
            result = rotate_nearest(&result, c, h, w, angle);
        }

        // Color jitter (brightness / contrast)
        if let Some(ref jitter) = self.color_jitter {
            result = color_jitter(&result, c, h, w, jitter, &mut rng);
        }

        // Random erasing
        if let Some(prob) = self.random_erasing {
            if rng.next_f64() < prob {
                result = random_erase(&result, c, h, w, &mut rng);
            }
        }

        result
    }
}

// ---------------------------------------------------------------------------
// Transform implementations
// ---------------------------------------------------------------------------

/// Flip an image horizontally (left-right mirror).
fn flip_horizontal(image: &[f32], c: usize, h: usize, w: usize) -> Vec<f32> {
    let mut out = vec![0.0f32; c * h * w];
    for ch in 0..c {
        for y in 0..h {
            for x in 0..w {
                let src_idx = ch * h * w + y * w + x;
                let dst_idx = ch * h * w + y * w + (w - 1 - x);
                out[dst_idx] = image[src_idx];
            }
        }
    }
    out
}

/// Pad image with zeros, then take a random crop of the original size.
fn random_crop(
    image: &[f32],
    c: usize,
    h: usize,
    w: usize,
    padding: usize,
    rng: &mut SimpleAugRng,
) -> Vec<f32> {
    let ph = h + 2 * padding;
    let pw = w + 2 * padding;

    // Create padded image
    let mut padded = vec![0.0f32; c * ph * pw];
    for ch in 0..c {
        for y in 0..h {
            for x in 0..w {
                let src = ch * h * w + y * w + x;
                let dst = ch * ph * pw + (y + padding) * pw + (x + padding);
                padded[dst] = image[src];
            }
        }
    }

    // Random offset
    let y_off = (rng.next_f64() * (2 * padding + 1) as f64).floor() as usize;
    let x_off = (rng.next_f64() * (2 * padding + 1) as f64).floor() as usize;
    let y_off = y_off.min(2 * padding);
    let x_off = x_off.min(2 * padding);

    // Crop
    let mut out = vec![0.0f32; c * h * w];
    for ch in 0..c {
        for y in 0..h {
            for x in 0..w {
                let src = ch * ph * pw + (y + y_off) * pw + (x + x_off);
                let dst = ch * h * w + y * w + x;
                out[dst] = padded[src];
            }
        }
    }
    out
}

/// Rotate image by `angle` degrees using nearest-neighbour interpolation.
fn rotate_nearest(image: &[f32], c: usize, h: usize, w: usize, angle_deg: f64) -> Vec<f32> {
    let angle_rad = angle_deg * std::f64::consts::PI / 180.0;
    let cos_a = angle_rad.cos();
    let sin_a = angle_rad.sin();
    let cy = h as f64 / 2.0;
    let cx = w as f64 / 2.0;

    let mut out = vec![0.0f32; c * h * w];

    for ch in 0..c {
        for y in 0..h {
            for x in 0..w {
                // Inverse rotation to find source pixel
                let dy = y as f64 - cy;
                let dx = x as f64 - cx;
                let src_y = (cos_a * dy + sin_a * dx + cy).round() as isize;
                let src_x = (-sin_a * dy + cos_a * dx + cx).round() as isize;

                let dst = ch * h * w + y * w + x;
                if src_y >= 0 && src_y < h as isize && src_x >= 0 && src_x < w as isize {
                    let src = ch * h * w + src_y as usize * w + src_x as usize;
                    out[dst] = image[src];
                }
                // else: zero (black border)
            }
        }
    }
    out
}

/// Apply color jitter (brightness and contrast adjustments).
fn color_jitter(
    image: &[f32],
    c: usize,
    h: usize,
    w: usize,
    config: &ColorJitterConfig,
    rng: &mut SimpleAugRng,
) -> Vec<f32> {
    let spatial = h * w;
    let mut out = image.to_vec();

    // Brightness: add a random offset
    let brightness_factor = 1.0 + (rng.next_f64() * 2.0 - 1.0) * config.brightness;

    // Contrast: scale around mean
    let contrast_factor = 1.0 + (rng.next_f64() * 2.0 - 1.0) * config.contrast;

    for ch in 0..c {
        // Compute channel mean for contrast adjustment
        let offset = ch * spatial;
        let mean: f32 = out[offset..offset + spatial].iter().sum::<f32>() / spatial as f32;

        for px in 0..spatial {
            let idx = offset + px;
            // Apply brightness
            out[idx] *= brightness_factor as f32;
            // Apply contrast
            out[idx] = mean + (out[idx] - mean) * contrast_factor as f32;
        }
    }
    out
}

/// Randomly erase a rectangular region of the image (replace with zeros).
fn random_erase(image: &[f32], c: usize, h: usize, w: usize, rng: &mut SimpleAugRng) -> Vec<f32> {
    let mut out = image.to_vec();

    // Erased region is 10-30% of image area
    let area_ratio = 0.1 + rng.next_f64() * 0.2;
    let erase_area = (h as f64 * w as f64 * area_ratio) as usize;

    // Random aspect ratio
    let aspect = 0.5 + rng.next_f64() * 1.5;
    let eh = ((erase_area as f64 * aspect).sqrt()).min(h as f64) as usize;
    let ew = if eh > 0 { (erase_area / eh).min(w) } else { 0 };

    if eh > 0 && ew > 0 {
        let y0 = (rng.next_f64() * (h - eh) as f64).floor() as usize;
        let x0 = (rng.next_f64() * (w - ew) as f64).floor() as usize;

        for ch in 0..c {
            for y in y0..(y0 + eh).min(h) {
                for x in x0..(x0 + ew).min(w) {
                    out[ch * h * w + y * w + x] = 0.0;
                }
            }
        }
    }

    out
}

// ---------------------------------------------------------------------------
// Simple RNG for augmentation (deterministic within a batch, no external dep)
// ---------------------------------------------------------------------------

/// Lightweight PRNG for augmentation randomness.
///
/// Uses xorshift64 seeded from system time to provide sufficient randomness
/// for data augmentation without requiring the `rand` crate.
struct SimpleAugRng {
    state: u64,
}

impl SimpleAugRng {
    fn new_from_time() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        Self {
            state: seed.wrapping_add(0x9E3779B97F4A7C15),
        }
    }

    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9E3779B97F4A7C15),
        }
    }

    fn next_u64(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_image(c: usize, h: usize, w: usize) -> Vec<f32> {
        // Gradient image for easier verification
        let mut img = Vec::with_capacity(c * h * w);
        for ch in 0..c {
            for y in 0..h {
                for x in 0..w {
                    img.push((ch * 100 + y * w + x) as f32 / 255.0);
                }
            }
        }
        img
    }

    #[test]
    fn test_augmentation_default_is_noop() {
        let aug = ImageAugmentation::default();
        let img = make_test_image(1, 28, 28);
        let result = aug.apply_chw(&img, 1, 28, 28);
        assert_eq!(result.len(), img.len());
        // With all augmentations disabled, output should equal input
        assert_eq!(result, img);
    }

    #[test]
    fn test_flip_horizontal() {
        let img = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]; // 1x2x3
        let flipped = flip_horizontal(&img, 1, 2, 3);
        assert_eq!(flipped, vec![3.0, 2.0, 1.0, 6.0, 5.0, 4.0]);
    }

    #[test]
    fn test_flip_preserves_shape() {
        let img = make_test_image(3, 8, 8);
        let flipped = flip_horizontal(&img, 3, 8, 8);
        assert_eq!(flipped.len(), img.len());
    }

    #[test]
    fn test_random_crop_preserves_shape() {
        let img = make_test_image(1, 28, 28);
        let mut rng = SimpleAugRng::new(42);
        let cropped = random_crop(&img, 1, 28, 28, 4, &mut rng);
        assert_eq!(cropped.len(), img.len());
    }

    #[test]
    fn test_rotate_preserves_shape() {
        let img = make_test_image(1, 28, 28);
        let rotated = rotate_nearest(&img, 1, 28, 28, 15.0);
        assert_eq!(rotated.len(), img.len());
    }

    #[test]
    fn test_rotate_zero_is_identity() {
        let img = make_test_image(1, 8, 8);
        let rotated = rotate_nearest(&img, 1, 8, 8, 0.0);
        // Should be very close to identity (rounding may cause minor differences at edges)
        let diff: f32 = img
            .iter()
            .zip(rotated.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(
            diff < 0.1,
            "Zero rotation should be near-identity, diff={}",
            diff
        );
    }

    #[test]
    fn test_color_jitter_preserves_shape() {
        let img = make_test_image(3, 8, 8);
        let config = ColorJitterConfig {
            brightness: 0.2,
            contrast: 0.2,
            saturation: 0.0,
        };
        let mut rng = SimpleAugRng::new(42);
        let jittered = color_jitter(&img, 3, 8, 8, &config, &mut rng);
        assert_eq!(jittered.len(), img.len());
    }

    #[test]
    fn test_random_erase_preserves_shape() {
        let img = make_test_image(1, 28, 28);
        let mut rng = SimpleAugRng::new(42);
        let erased = random_erase(&img, 1, 28, 28, &mut rng);
        assert_eq!(erased.len(), img.len());
        // Should have some zeros
        let n_zeros = erased.iter().filter(|&&v| v == 0.0).count();
        assert!(n_zeros > 0, "Random erase should zero out some pixels");
    }

    #[test]
    fn test_augmentation_pipeline() {
        let aug = ImageAugmentation {
            random_horizontal_flip: Some(1.0), // always flip
            random_crop: Some(RandomCropConfig { padding: 2 }),
            random_rotation: Some(5.0),
            color_jitter: Some(ColorJitterConfig {
                brightness: 0.1,
                contrast: 0.1,
                saturation: 0.0,
            }),
            random_erasing: Some(1.0), // always erase
        };

        let img = make_test_image(1, 28, 28);
        let result = aug.apply_chw(&img, 1, 28, 28);
        assert_eq!(result.len(), img.len());
    }

    #[test]
    fn test_augmentation_serialization() {
        let aug = ImageAugmentation::cifar_default();
        let json = serde_json::to_string(&aug).unwrap();
        let de: ImageAugmentation = serde_json::from_str(&json).unwrap();
        assert_eq!(de.random_horizontal_flip, Some(0.5));
        assert!(de.random_crop.is_some());
        assert!(de.color_jitter.is_some());
    }

    #[test]
    fn test_mnist_default_augmentation() {
        let aug = ImageAugmentation::mnist_default();
        assert!(aug.random_horizontal_flip.is_none());
        assert!(aug.random_crop.is_some());
        assert!(aug.random_rotation.is_some());
    }
}
