//! Educational content for Autoencoders and VAEs.
//!
//! Covers reconstruction, latent space, and the reparameterization trick.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the Autoencoder model kind.
pub fn autoencoder_education() -> EducationContent {
    EducationContent {
        title: "Autoencoder & Variational Autoencoder (VAE)".into(),
        summary: "Neural networks that learn compact latent representations by \
                  reconstructing their input. VAEs add a probabilistic latent space."
            .into(),
        theory: r#"## Autoencoder

An autoencoder consists of an **encoder** that maps input $\mathbf{x}$ to a lower-dimensional
**latent** representation $\mathbf{z}$, and a **decoder** that reconstructs $\hat{\mathbf{x}}$ from $\mathbf{z}$.

### Architecture

$$\mathbf{z} = f_{\text{enc}}(\mathbf{x}) = \sigma(\mathbf{W}_e \mathbf{h} + \mathbf{b}_e)$$
$$\hat{\mathbf{x}} = g_{\text{dec}}(\mathbf{z}) = \sigma(\mathbf{W}_d \mathbf{h} + \mathbf{b}_d)$$

The encoder typically uses a stack of Linear + ReLU layers that progressively reduce dimensionality.
The decoder mirrors this structure, expanding back to the input dimension.

### Loss: Reconstruction

Training minimises the reconstruction error, typically Mean Squared Error (MSE):

$$\mathcal{L}_{\text{recon}} = \frac{1}{N}\sum_{i=1}^{N} \|\mathbf{x}_i - \hat{\mathbf{x}}_i\|^2$$

## Variational Autoencoder (VAE)

A VAE models the latent space as a probability distribution. The encoder outputs
$\boldsymbol{\mu}$ and $\log \boldsymbol{\sigma}^2$ (mean and log-variance) of a Gaussian posterior.

### Reparameterization Trick

To backpropagate through sampling, we use:
$$\mathbf{z} = \boldsymbol{\mu} + \boldsymbol{\sigma} \odot \boldsymbol{\epsilon}, \quad \boldsymbol{\epsilon} \sim \mathcal{N}(0, \mathbf{I})$$

This allows gradients to flow through the sampling operation.

### Loss: Reconstruction + KL Divergence

$$\mathcal{L} = \mathcal{L}_{\text{recon}} + \beta \cdot \mathcal{L}_{\text{KL}}$$

$$\mathcal{L}_{\text{KL}} = -\frac{1}{2}\sum_{j} \left(1 + \log \sigma_j^2 - \mu_j^2 - \sigma_j^2\right)$$

The KL term regularises the latent space toward a standard normal prior.
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Encoder".into(),
                description: "The encoder compresses input data through a series of \
                              Linear + ReLU layers, reducing dimensionality to the latent space."
                    .into(),
                visualization_hint: Some("encoder_diagram".into()),
            },
            EducationStep {
                title: "Latent Space".into(),
                description: "The bottleneck layer captures the most important features. \
                              In a VAE, this is a probability distribution (μ, σ²)."
                    .into(),
                visualization_hint: Some("latent_visualization".into()),
            },
            EducationStep {
                title: "Decoder".into(),
                description: "The decoder expands the latent representation back to \
                              the original input dimension, reconstructing the data."
                    .into(),
                visualization_hint: Some("decoder_diagram".into()),
            },
            EducationStep {
                title: "Reconstruction Loss".into(),
                description: "MSE measures how well the output matches the input. \
                              Minimising this forces the latent space to preserve useful information."
                    .into(),
                visualization_hint: Some("loss_curve".into()),
            },
            EducationStep {
                title: "VAE: Reparameterization".into(),
                description: "z = μ + σ·ε allows gradients to flow through sampling, \
                              enabling end-to-end training of the probabilistic encoder."
                    .into(),
                visualization_hint: Some("reparameterization".into()),
            },
        ],
        use_cases: vec![
            "Dimensionality reduction and feature learning".into(),
            "Anomaly detection (high reconstruction error = anomaly)".into(),
            "Generative modelling (VAE can sample new data)".into(),
            "Denoising (train on clean data, input noisy data)".into(),
            "Data compression and representation learning".into(),
        ],
        limitations: vec![
            "Standard AE can produce blurry reconstructions".into(),
            "VAE may suffer from posterior collapse (latent ignored)".into(),
            "Requires tuning the β (KL) weight in VAE".into(),
            "Latent space may not be well-structured without careful training".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Reconstruction Loss (MSE)".into(),
                latex: r"\mathcal{L}_{\text{recon}} = \frac{1}{N}\sum_i \|\mathbf{x}_i - \hat{\mathbf{x}}_i\|^2".into(),
                description: "Measures how well the decoder reconstructs the input.".into(),
            },
            Formula {
                name: "Reparameterization".into(),
                latex: r"\mathbf{z} = \boldsymbol{\mu} + \boldsymbol{\sigma} \odot \boldsymbol{\epsilon}".into(),
                description: "Enables differentiable sampling from the latent distribution.".into(),
            },
            Formula {
                name: "KL Divergence".into(),
                latex: r"\mathcal{L}_{\text{KL}} = -\frac{1}{2}\sum_j (1 + \log\sigma_j^2 - \mu_j^2 - \sigma_j^2)".into(),
                description: "Regularises the latent distribution toward N(0,1).".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Auto-Encoding Variational Bayes".into(),
                url: Some("https://arxiv.org/abs/1312.6114".into()),
                authors: Some("Kingma & Welling".into()),
            },
            Reference {
                title: "Understanding Variational Autoencoders".into(),
                url: Some("https://arxiv.org/abs/1906.02691".into()),
                authors: Some("Doersch".into()),
            },
        ],
        training_tips: vec![
            "Normalise input data to [0,1] or standardise for stable training.".into(),
            "For VAE: start with β=1, increase if latent is underused.".into(),
            "Use a sufficiently large latent dim — too small loses information.".into(),
        ],
    }
}
