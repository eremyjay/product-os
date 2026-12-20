//! Educational content for U-Net semantic segmentation.
//!
//! Covers encoder-decoder architecture, skip connections, and per-pixel classification.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the U-Net model kind.
pub fn unet_education() -> EducationContent {
    EducationContent {
        title: "U-Net (Semantic Segmentation)".into(),
        summary: "An encoder-decoder architecture with skip connections that produces \
                  per-pixel class labels. Originally designed for biomedical image segmentation."
            .into(),
        theory: r#"## U-Net

U-Net is a **fully convolutional** encoder-decoder network designed for dense
prediction tasks (semantic segmentation). It assigns a class label to every
pixel in the input image.

### Architecture

The network has a symmetric U-shaped structure:

1. **Encoder (contracting path)**: Repeated Conv + ReLU + MaxPool blocks
   reduce spatial resolution while increasing feature channels.
2. **Bottleneck**: The deepest representation with the most features and
   smallest spatial dimensions.
3. **Decoder (expanding path)**: UpConv blocks restore spatial resolution.
   At each level, encoder features are **concatenated** via skip connections
   to preserve fine-grained spatial detail.
4. **Output**: A 1×1 convolution maps features to per-pixel class logits.

### Skip Connections

The key innovation: features from the encoder at each resolution level are
concatenated with the corresponding decoder features. This lets the decoder
access both high-level semantic information (from the decoder path) and
low-level spatial detail (from the encoder path).

### Loss

Pixel-wise cross-entropy (optionally with class weights or Dice loss):

$$\mathcal{L} = -\frac{1}{HW}\sum_{i,j}\sum_{c} y_{ijc} \log \hat{y}_{ijc}$$
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Encoder (Contracting Path)".into(),
                description: "Conv + ReLU + pooling layers progressively reduce spatial \
                              resolution while increasing the number of feature channels."
                    .into(),
                visualization_hint: Some("encoder_diagram".into()),
            },
            EducationStep {
                title: "Bottleneck".into(),
                description: "The deepest layer captures high-level semantic features at \
                              the lowest spatial resolution."
                    .into(),
                visualization_hint: Some("bottleneck_diagram".into()),
            },
            EducationStep {
                title: "Decoder (Expanding Path)".into(),
                description: "Up-convolutions restore spatial resolution. Skip connections \
                              concatenate encoder features to preserve fine detail."
                    .into(),
                visualization_hint: Some("decoder_skip_diagram".into()),
            },
            EducationStep {
                title: "Per-Pixel Classification".into(),
                description: "A final 1×1 convolution maps features at each pixel to class \
                              logits. Argmax produces the segmentation mask."
                    .into(),
                visualization_hint: Some("segmentation_output".into()),
            },
        ],
        use_cases: vec![
            "Biomedical image segmentation (cells, organs)".into(),
            "Satellite and aerial image segmentation".into(),
            "Autonomous driving (road, pedestrian, vehicle masks)".into(),
            "Industrial defect detection".into(),
            "Document layout analysis".into(),
        ],
        limitations: vec![
            "Memory-intensive: skip connections store full encoder activations".into(),
            "Fixed input resolution (padding/cropping needed for varying sizes)".into(),
            "Class imbalance common in segmentation (small objects vs background)".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Pixel Cross-Entropy".into(),
                latex: r"\mathcal{L} = -\frac{1}{HW}\sum_{i,j}\sum_c y_{ijc}\log\hat{y}_{ijc}"
                    .into(),
                description: "Per-pixel classification loss averaged over the image.".into(),
            },
            Formula {
                name: "Dice Loss".into(),
                latex: r"\mathcal{L}_{\text{Dice}} = 1 - \frac{2|A \cap B|}{|A| + |B|}".into(),
                description: "Overlap-based loss that handles class imbalance well.".into(),
            },
            Formula {
                name: "IoU (Intersection over Union)".into(),
                latex: r"\text{IoU} = \frac{|A \cap B|}{|A \cup B|}".into(),
                description: "Standard evaluation metric for segmentation quality.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "U-Net: Convolutional Networks for Biomedical Image Segmentation".into(),
                url: Some("https://arxiv.org/abs/1505.04597".into()),
                authors: Some("Ronneberger, Fischer, Brox".into()),
            },
            Reference {
                title: "Fully Convolutional Networks for Semantic Segmentation".into(),
                url: Some("https://arxiv.org/abs/1411.4038".into()),
                authors: Some("Long, Shelhamer, Darrell".into()),
            },
        ],
        training_tips: vec![
            "Use data augmentation (flips, rotations, elastic deformations).".into(),
            "Use Dice loss or focal loss for severe class imbalance.".into(),
            "Start with a small depth (2-3 levels) for smaller images.".into(),
        ],
    }
}
