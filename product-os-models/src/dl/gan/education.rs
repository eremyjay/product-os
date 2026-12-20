//! Educational content for DCGAN (Deep Convolutional GAN).
//!
//! Covers adversarial training, generator/discriminator dynamics, and convergence.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the DCGAN model kind.
pub fn gan_education() -> EducationContent {
    EducationContent {
        title: "DCGAN (Deep Convolutional GAN)".into(),
        summary: "Generative Adversarial Networks that learn to generate realistic images \
                  through adversarial training between a Generator and Discriminator."
            .into(),
        theory: r#"## Generative Adversarial Networks (GANs)

A GAN consists of two networks that compete:

- **Generator** $G$: maps random noise $\mathbf{z}$ to fake samples $G(\mathbf{z})$
- **Discriminator** $D$: classifies inputs as real or fake, outputting $D(\mathbf{x}) \in [0,1]$

### Adversarial Objective

$$\min_G \max_D \; \mathbb{E}_{\mathbf{x} \sim p_{\text{data}}}[\log D(\mathbf{x})] + \mathbb{E}_{\mathbf{z} \sim p_z}[\log(1 - D(G(\mathbf{z})))]$$

The discriminator tries to maximise this (correctly classify real vs fake); the generator tries to minimise it (fool the discriminator).

### DCGAN Architecture

DCGAN uses convolutional layers:

- **Generator**: ConvTranspose2d layers upsample latent to image resolution
- **Discriminator**: Conv2d layers downsample image to scalar
- Batch normalisation and LeakyReLU stabilise training
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Generator".into(),
                description: "Maps random latent vector to synthetic images. \
                              Trained to fool the discriminator."
                    .into(),
                visualization_hint: Some("generator_diagram".into()),
            },
            EducationStep {
                title: "Discriminator".into(),
                description: "Classifies images as real or fake. \
                              Trained to distinguish generator output from real data."
                    .into(),
                visualization_hint: Some("discriminator_diagram".into()),
            },
            EducationStep {
                title: "Adversarial Training".into(),
                description: "Alternating updates: train D on real + fake batches, \
                              then train G to maximise D(G(z))."
                    .into(),
                visualization_hint: Some("gan_training_loop".into()),
            },
        ],
        use_cases: vec![
            "Image generation (faces, objects, art)".into(),
            "Data augmentation for limited datasets".into(),
            "Style transfer and image-to-image translation".into(),
            "Anomaly detection (discriminator rejects outliers)".into(),
        ],
        limitations: vec![
            "Training can be unstable (mode collapse)".into(),
            "Requires careful hyperparameter tuning".into(),
            "No explicit likelihood; harder to evaluate".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "GAN Objective".into(),
                latex: r"\min_G \max_D \; \mathbb{E}[\log D(x)] + \mathbb{E}[\log(1-D(G(z)))]".into(),
                description: "Minimax game between generator and discriminator.".into(),
            },
            Formula {
                name: "Generator Loss".into(),
                latex: r"\mathcal{L}_G = -\mathbb{E}[\log D(G(z))]".into(),
                description: "Generator wants discriminator to classify fakes as real.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Generative Adversarial Nets".into(),
                url: Some("https://arxiv.org/abs/1406.2661".into()),
                authors: Some("Goodfellow et al.".into()),
            },
            Reference {
                title: "Unsupervised Representation Learning with DCGANs".into(),
                url: Some("https://arxiv.org/abs/1511.06434".into()),
                authors: Some("Radford et al.".into()),
            },
        ],
        training_tips: vec![
            "Balance G and D training; avoid one dominating.".into(),
            "Use label smoothing for discriminator targets.".into(),
            "Monitor for mode collapse (low diversity in outputs).".into(),
        ],
    }
}
