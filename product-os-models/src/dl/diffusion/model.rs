//! DDPM diffusion Burn model definitions.
//!
//! Defines [`DiffusionModel`] with U-Net style noise predictor.
//! Predicts the noise to subtract at each denoising step.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// Diffusion model configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DiffusionConfig {
    /// Number of image channels (e.g., 3 for RGB).
    pub image_channels: usize,
    /// Image size (height/width, assumed square).
    pub image_size: usize,
    /// Number of diffusion timesteps.
    pub timesteps: usize,
    /// Beta schedule start value.
    pub beta_start: f64,
    /// Beta schedule end value.
    pub beta_end: f64,
    /// Hidden dimension for the U-Net.
    pub hidden_dim: usize,
}

impl Default for DiffusionConfig {
    fn default() -> Self {
        Self {
            image_channels: 3,
            image_size: 64,
            timesteps: 1000,
            beta_start: 1e-4,
            beta_end: 0.02,
            hidden_dim: 128,
        }
    }
}

/// Sinusoidal timestep embedding dimension.
const TIME_EMB_DIM: usize = 128;

/// Diffusion model: U-Net noise predictor with conv layers and skip connections.
///
/// Architecture:
/// - Timestep embedding (sinusoidal -> linear projection)
/// - Encoder: two Conv2d down-blocks with ReLU
/// - Bottleneck: Linear layer on flattened features
/// - Decoder: two ConvTranspose-like up-blocks with skip connections
/// - Output: predicted noise [B, C, H, W]
pub struct DiffusionModel<B: Backend> {
    /// Timestep embedding projection.
    pub(crate) time_proj: nn::Linear<B>,
    /// Encoder conv block 1: image_channels -> hidden_dim
    pub(crate) enc_conv1: nn::conv::Conv2d<B>,
    /// Encoder conv block 2: hidden_dim -> hidden_dim*2 (with stride-2 downsampling)
    pub(crate) enc_conv2: nn::conv::Conv2d<B>,
    /// Bottleneck linear.
    pub(crate) bottleneck: nn::Linear<B>,
    /// Decoder linear (upproject).
    pub(crate) dec_linear: nn::Linear<B>,
    /// Decoder conv block 1: hidden_dim*2 + hidden_dim*2 (skip) -> hidden_dim
    pub(crate) dec_conv1: nn::conv::Conv2d<B>,
    /// Output conv: hidden_dim + hidden_dim (skip) -> image_channels
    pub(crate) out_conv: nn::conv::Conv2d<B>,
    image_channels: usize,
    image_size: usize,
    hidden_dim: usize,
}

impl<B: Backend> DiffusionModel<B> {
    /// Create a new diffusion model.
    pub fn new(device: &B::Device, config: &DiffusionConfig) -> Self {
        let hd = config.hidden_dim;

        let time_proj = nn::LinearConfig::new(TIME_EMB_DIM, hd).init(device);

        let enc_conv1 = nn::conv::Conv2dConfig::new([config.image_channels, hd], [3, 3])
            .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
            .init(device);

        let enc_conv2 = nn::conv::Conv2dConfig::new([hd, hd * 2], [3, 3])
            .with_stride([2, 2])
            .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
            .init(device);

        let ds = (config.image_size + 1) / 2; // spatial size after stride-2
        let bottleneck_dim = hd * 2 * ds * ds;
        let bottleneck = nn::LinearConfig::new(bottleneck_dim + hd, bottleneck_dim).init(device);
        let dec_linear = nn::LinearConfig::new(bottleneck_dim, hd * 2 * ds * ds).init(device);

        // Skip from enc_conv2 doubles input channels
        let dec_conv1 = nn::conv::Conv2dConfig::new([hd * 2 * 2, hd], [3, 3])
            .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
            .init(device);

        // Skip from enc_conv1 doubles input channels
        let out_conv = nn::conv::Conv2dConfig::new([hd * 2, config.image_channels], [3, 3])
            .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
            .init(device);

        Self {
            time_proj,
            enc_conv1,
            enc_conv2,
            bottleneck,
            dec_linear,
            dec_conv1,
            out_conv,
            image_channels: config.image_channels,
            image_size: config.image_size,
            hidden_dim: hd,
        }
    }

    /// Forward pass: (noisy_image [B,C,H,W], timestep [B]) -> predicted noise [B,C,H,W].
    pub fn forward(&self, x: Tensor<B, 4>, t: Tensor<B, 1>) -> Tensor<B, 4> {
        let [b, _c, _h, _w] = x.dims();
        let device = x.device();
        let hd = self.hidden_dim;

        // Sinusoidal timestep embedding
        let t_emb = self.sinusoidal_embedding(t, &device); // [B, TIME_EMB_DIM]
        let t_proj = act::relu(self.time_proj.forward(t_emb)); // [B, hd]

        // Encoder
        let e1 = act::relu(self.enc_conv1.forward(x)); // [B, hd, H, W]
        let e2 = act::relu(self.enc_conv2.forward(e1.clone())); // [B, hd*2, H/2, W/2]
        let [_, c2, h2, w2] = e2.dims();

        // Flatten + concat time embedding
        let flat = e2.clone().reshape([b, c2 * h2 * w2]);
        let flat_with_t = Tensor::cat(vec![flat, t_proj], 1);

        // Bottleneck
        let bn = act::relu(self.bottleneck.forward(flat_with_t));
        let up = act::relu(self.dec_linear.forward(bn));

        // Reshape back to spatial
        let up_spatial = up.reshape([b, hd * 2, h2, w2]);

        // Skip connection from enc_conv2
        let d1_in = Tensor::cat(vec![up_spatial, e2], 1); // [B, hd*4, h2, w2]
        let d1 = act::relu(self.dec_conv1.forward(d1_in)); // [B, hd, h2, w2]

        // Upsample to original resolution via interpolation (nearest-neighbour via reshape trick)
        let [_, cd1, hd1, wd1] = d1.dims();
        let d1_up = d1
            .reshape([b, cd1, hd1, 1, wd1, 1])
            .repeat_dim(3, 2)
            .repeat_dim(5, 2)
            .reshape([b, cd1, hd1 * 2, wd1 * 2]);
        // Trim to match original spatial dimensions
        let d1_up = d1_up
            .narrow(2, 0, self.image_size)
            .narrow(3, 0, self.image_size);

        // Skip connection from enc_conv1
        let out_in = Tensor::cat(vec![d1_up, e1], 1); // [B, hd*2, H, W]
        self.out_conv.forward(out_in) // [B, C, H, W]
    }

    fn sinusoidal_embedding(&self, t: Tensor<B, 1>, device: &B::Device) -> Tensor<B, 2> {
        let [b] = t.dims();
        let half = TIME_EMB_DIM / 2;
        let mut emb_data = vec![0.0f32; b * TIME_EMB_DIM];

        let t_data = t.to_data();
        let t_vec: Vec<f32> = t_data.to_vec().unwrap_or_else(|_| vec![0.0; b]);

        for i in 0..b {
            let tv = t_vec[i] as f64;
            for j in 0..half {
                let freq = (-(j as f64) / half as f64 * (10000.0f64).ln()).exp();
                emb_data[i * TIME_EMB_DIM + j] = (tv * freq).sin() as f32;
                emb_data[i * TIME_EMB_DIM + half + j] = (tv * freq).cos() as f32;
            }
        }

        let data =
            burn::tensor::TensorData::new(emb_data, burn::tensor::Shape::new([b, TIME_EMB_DIM]));
        Tensor::from_data(data.convert::<B::FloatElem>(), device)
    }

    /// Legacy forward (flat API): (noisy_flat [B, C*H*W], timestep [B]) -> noise_flat [B, C*H*W].
    pub fn forward_flat(&self, x: Tensor<B, 2>, t: Tensor<B, 1>) -> Tensor<B, 2> {
        let [b, _] = x.dims();
        let x4 = x.reshape([b, self.image_channels, self.image_size, self.image_size]);
        let out = self.forward(x4, t);
        let [ob, oc, oh, ow] = out.dims();
        out.reshape([ob, oc * oh * ow])
    }
}
