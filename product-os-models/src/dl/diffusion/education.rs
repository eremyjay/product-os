//! Educational content for DDPM diffusion models.
//!
//! Covers forward diffusion, reverse denoising, and the noise predictor.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the diffusion model kind.
pub fn diffusion_education() -> EducationContent {
    EducationContent {
        title: "DDPM: Denoising Diffusion Probabilistic Models".into(),
        summary: "Generative models that learn to denoise data by reversing a \
                  gradual forward noising process. Generate samples by iteratively removing noise."
            .into(),
        theory: r#"## Diffusion Models

Diffusion models learn a data distribution by training a model to reverse a
**forward diffusion process** that gradually adds Gaussian noise to data.

### Forward Process

$$q(\mathbf{x}_t | \mathbf{x}_{t-1}) = \mathcal{N}(\mathbf{x}_t; \sqrt{1-\beta_t}\mathbf{x}_{t-1}, \beta_t \mathbf{I})$$

With $\bar{\alpha}_t = \prod_{s=1}^t (1-\beta_s)$, we can sample $\mathbf{x}_t$ directly:

$$\mathbf{x}_t = \sqrt{\bar{\alpha}_t}\mathbf{x}_0 + \sqrt{1-\bar{\alpha}_t}\boldsymbol{\epsilon}$$

### Reverse Process

The model predicts the noise $\boldsymbol{\epsilon}$:

$$\mathcal{L} = \mathbb{E}_{t, \mathbf{x}_0, \boldsymbol{\epsilon}} \|\boldsymbol{\epsilon} - \boldsymbol{\epsilon}_\theta(\mathbf{x}_t, t)\|^2$$

### Sampling

Start from $\mathbf{x}_T \sim \mathcal{N}(0, \mathbf{I})$ and iteratively denoise:

$$\mathbf{x}_{t-1} = \frac{1}{\sqrt{\alpha_t}}\left(\mathbf{x}_t - \frac{1-\alpha_t}{\sqrt{1-\bar{\alpha}_t}} \boldsymbol{\epsilon}_\theta(\mathbf{x}_t, t)\right) + \sigma_t \mathbf{z}$$
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Forward Diffusion".into(),
                description: "Gradually add Gaussian noise to data over T steps \
                              until it becomes pure noise."
                    .into(),
                visualization_hint: Some("forward_diffusion".into()),
            },
            EducationStep {
                title: "Noise Predictor".into(),
                description: "A U-Net predicts the noise at each timestep, \
                              conditioned on the current noisy image and t."
                    .into(),
                visualization_hint: Some("noise_predictor".into()),
            },
            EducationStep {
                title: "Reverse Denoising".into(),
                description: "Sampling starts from random noise and iteratively \
                              removes predicted noise to generate data."
                    .into(),
                visualization_hint: Some("reverse_process".into()),
            },
            EducationStep {
                title: "Beta Schedule".into(),
                description: "The noise schedule $\\beta_t$ controls how quickly \
                              information is destroyed. Linear or cosine schedules are common."
                    .into(),
                visualization_hint: Some("beta_schedule".into()),
            },
        ],
        use_cases: vec![
            "Image generation (DALL-E 2, Stable Diffusion)".into(),
            "Image inpainting and super-resolution".into(),
            "Audio and video generation".into(),
            "Molecular design".into(),
            "Data augmentation".into(),
        ],
        limitations: vec![
            "Sampling is slow (many denoising steps)".into(),
            "Training can be memory-intensive for high-resolution images".into(),
            "DDIM and other methods speed up sampling but add complexity".into(),
            "Mode collapse is less common than GANs but quality varies".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Forward Process".into(),
                latex: r"\mathbf{x}_t = \sqrt{\bar{\alpha}_t}\mathbf{x}_0 + \sqrt{1-\bar{\alpha}_t}\boldsymbol{\epsilon}".into(),
                description: "Direct sampling of noisy image at step t.".into(),
            },
            Formula {
                name: "Noise Prediction Loss".into(),
                latex: r"\mathcal{L} = \|\boldsymbol{\epsilon} - \boldsymbol{\epsilon}_\theta(\mathbf{x}_t, t)\|^2".into(),
                description: "Train the model to predict the added noise.".into(),
            },
            Formula {
                name: "Reverse Step".into(),
                latex: r"\mathbf{x}_{t-1} = \mu_\theta(\mathbf{x}_t, t) + \sigma_t \mathbf{z}".into(),
                description: "Denoising step with learned mean and fixed variance.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Denoising Diffusion Probabilistic Models".into(),
                url: Some("https://arxiv.org/abs/2006.11239".into()),
                authors: Some("Ho et al.".into()),
            },
            Reference {
                title: "Improved Denoising Diffusion Probabilistic Models".into(),
                url: Some("https://arxiv.org/abs/2102.09672".into()),
                authors: Some("Nichol & Dhariwal".into()),
            },
        ],
        training_tips: vec![
            "Use a cosine or linear beta schedule.".into(),
            "Normalise images to [-1, 1] for stable training.".into(),
            "Consider DDIM for faster sampling at inference.".into(),
        ],
    }
}
