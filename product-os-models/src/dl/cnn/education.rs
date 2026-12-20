//! Educational content for Convolutional Neural Networks.
//!
//! Covers the theory behind convolutions, pooling, feature maps,
//! receptive fields, and architecture-specific content for Simple CNN,
//! VGG-style, and ResNet-style models.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

use super::kind::CnnVariant;

/// Generate educational content for a CNN variant.
pub fn cnn_education(variant: &CnnVariant) -> EducationContent {
    let (title, variant_theory) = match variant {
        CnnVariant::SimpleCnn => (
            "Convolutional Neural Network (Simple CNN)",
            r#"### Simple CNN

A basic CNN architecture suitable for small image classification tasks:

1. **Convolutional layers** extract spatial features from the input image
2. **Batch normalization** stabilises training and acts as regularisation
3. **Max pooling** reduces spatial dimensions and provides translation invariance
4. **Fully connected layers** map learned features to class predictions

This architecture is a good starting point for datasets like MNIST and CIFAR-10."#,
        ),
        CnnVariant::VggStyle { depth } => (
            "VGG-Style Convolutional Neural Network",
            match depth {
                11 => {
                    r#"### VGG-11 Architecture

The VGG-11 network uses 8 convolutional layers arranged in blocks, with
max-pooling between blocks. Key design principle: **use small 3×3
kernels exclusively** -- two stacked 3×3 convolutions have the same
receptive field as a single 5×5 but with fewer parameters and more
non-linear activations.

The FC classifier head typically has 2-3 hidden layers with dropout."#
                }
                13 => {
                    r#"### VGG-13 Architecture

VGG-13 adds one more convolutional layer per block compared to VGG-11,
for a total of 10 conv layers. Each block contains exactly 2 conv layers."#
                }
                _ => {
                    r#"### VGG-16 Architecture

VGG-16 is the most popular VGG variant with 13 conv layers + 3 FC layers.
Deeper blocks use 3 convolutions, demonstrating that **depth matters**:
deeper networks learn increasingly abstract feature hierarchies."#
                }
            },
        ),
        CnnVariant::ResNetStyle { depth } => (
            "ResNet-Style Convolutional Neural Network",
            match depth {
                34 => {
                    r#"### ResNet-34 Architecture

ResNet-34 uses 34 layers with the same basic residual block design as
ResNet-18 but with more blocks per stage: [3, 4, 6, 3] blocks respectively.
The deeper network can learn richer feature representations while maintaining
gradient flow through skip connections."#
                }
                _ => {
                    r#"### ResNet-18 Architecture

ResNet-18 introduced the **residual learning** framework that revolutionised
deep learning. Instead of learning the underlying mapping $H(x)$ directly,
the network learns the residual $F(x) = H(x) - x$. The output is:

$$y = F(x) + x$$

This simple addition ("skip connection") solves the **degradation problem**
where deeper networks paradoxically had higher training error than shallower
ones. The skip connection allows gradients to flow directly through the
identity path during backpropagation.

ResNet-18 has 4 stages with [2, 2, 2, 2] residual blocks at channel
widths [64, 128, 256, 512]. Downsampling (stride 2) occurs at stage
boundaries."#
                }
            },
        ),
    };

    EducationContent {
        title: title.into(),
        summary: "A convolutional neural network that learns spatial feature hierarchies \
                  from image data through learnable filters, pooling, and deep architectures."
            .into(),
        theory: format!(
            r#"## Convolutional Neural Networks

CNNs are the foundation of modern computer vision. They exploit the spatial
structure of images through three key principles:

### 1. The Convolution Operation

A convolution slides a small learnable filter (kernel) across the input,
computing element-wise products and summing them:

$$(f * g)(i, j) = \sum_m \sum_n f(m, n) \cdot g(i-m, j-n)$$

Each filter detects a specific pattern (edges, textures, shapes) regardless
of where it appears in the image. This **weight sharing** dramatically
reduces the number of parameters compared to fully connected layers.

### 2. Feature Maps and Learned Filters

Each convolutional layer produces **feature maps** -- activations that
indicate where certain patterns were detected. Early layers learn low-level
features (edges, corners), while deeper layers combine these into high-level
concepts (eyes, wheels, text).

### 3. Pooling and Spatial Reduction

Pooling layers (max or average) reduce the spatial dimensions of feature
maps. This provides:

- **Translation invariance** -- small shifts in the input don't change the output
- **Dimensionality reduction** -- fewer parameters in subsequent layers
- **Increasing receptive field** -- each neuron "sees" a larger region

### Output Size Formula

For a convolutional layer with input size $W$, kernel size $K$, padding $P$,
and stride $S$:

$$W_{{\text{{out}}}} = \left\lfloor \frac{{W - K + 2P}}{{S}} \right\rfloor + 1$$

### Receptive Field

The **receptive field** is the region of the original input that influences
a particular feature map activation. It grows with depth:

- Layer 1 (3×3 kernel): receptive field = 3×3
- Layer 2 (3×3 kernel): receptive field = 5×5
- After pooling: receptive field doubles

### Batch Normalization

Normalises the activations of each layer to have zero mean and unit
variance, then scales and shifts with learned parameters $\gamma$ and
$\beta$. Benefits: faster convergence, higher learning rates, regularisation
effect.

{variant_theory}

### Training CNNs

1. **Data Augmentation**: Random crops, flips, rotations, and colour jitter
   artificially expand the training set and improve generalisation.
2. **Learning Rate Scheduling**: Reduce the learning rate over time
   (step decay, cosine annealing) for better convergence.
3. **Transfer Learning**: Pre-train on large datasets (ImageNet) and
   fine-tune on smaller target datasets.
"#
        ),
        how_it_works: vec![
            EducationStep {
                title: "Input Image".into(),
                description: "An image is represented as a 3D tensor: [channels, height, width]. \
                              Greyscale images have 1 channel, colour images have 3 (RGB)."
                    .into(),
                visualization_hint: Some("image_tensor".into()),
            },
            EducationStep {
                title: "Convolution".into(),
                description: "Learnable filters slide across the image, computing dot products \
                              with local regions. Each filter produces one feature map. Multiple \
                              filters detect different patterns (edges, textures, etc.)."
                    .into(),
                visualization_hint: Some("conv_animation".into()),
            },
            EducationStep {
                title: "Activation".into(),
                description: "A non-linear activation function (typically ReLU) is applied \
                              element-wise after each convolution. This introduces non-linearity, \
                              allowing the network to learn complex patterns."
                    .into(),
                visualization_hint: Some("relu_plot".into()),
            },
            EducationStep {
                title: "Pooling".into(),
                description: "Max-pooling takes the maximum value in each local region, reducing \
                              spatial dimensions by half. This provides translation invariance \
                              and reduces computation."
                    .into(),
                visualization_hint: Some("pool_animation".into()),
            },
            EducationStep {
                title: "Feature Hierarchy".into(),
                description: "Stacking multiple conv+pool blocks creates a hierarchy: early \
                              layers detect edges, middle layers detect textures and parts, \
                              deep layers detect objects and scenes."
                    .into(),
                visualization_hint: Some("feature_maps".into()),
            },
            EducationStep {
                title: "Classification Head".into(),
                description: "The spatial feature maps are flattened into a vector and passed \
                              through fully connected layers to produce class logits. Softmax \
                              converts logits to probabilities."
                    .into(),
                visualization_hint: Some("fc_head".into()),
            },
        ],
        use_cases: vec![
            "Image classification (MNIST, CIFAR-10, ImageNet)".into(),
            "Object detection (with region proposal networks)".into(),
            "Image segmentation (with encoder-decoder architectures)".into(),
            "Face recognition and verification".into(),
            "Medical image analysis (X-rays, CT scans, pathology)".into(),
            "Autonomous driving (road sign recognition, lane detection)".into(),
            "Optical character recognition (OCR)".into(),
        ],
        limitations: vec![
            "Require large labelled datasets for good performance".into(),
            "Computationally expensive to train (GPU recommended)".into(),
            "Not naturally suited for variable-size inputs without modifications".into(),
            "Can be fooled by adversarial examples (small imperceptible perturbations)".into(),
            "Feature interpretability decreases in deeper layers".into(),
            "Struggle with large rotations and scale changes without augmentation".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "2D Convolution".into(),
                latex: r"(f * g)(i, j) = \sum_m \sum_n f(m, n) \cdot g(i-m, j-n)".into(),
                description: "The convolution operation: slide a kernel over the input and \
                              compute the sum of element-wise products at each position."
                    .into(),
            },
            Formula {
                name: "Output Size".into(),
                latex: r"W_{\text{out}} = \left\lfloor \frac{W - K + 2P}{S} \right\rfloor + 1".into(),
                description: "Spatial output size after a convolution with kernel K, \
                              padding P, and stride S on input of size W."
                    .into(),
            },
            Formula {
                name: "Parameter Count (Conv Layer)".into(),
                latex: r"\text{params} = (C_{\text{in}} \times K \times K + 1) \times C_{\text{out}}".into(),
                description: "Number of parameters in a convolutional layer: kernel weights \
                              plus one bias per output channel."
                    .into(),
            },
            Formula {
                name: "Batch Normalization".into(),
                latex: r"\hat{x} = \frac{x - \mu}{\sqrt{\sigma^2 + \epsilon}} \cdot \gamma + \beta".into(),
                description: "Normalise activations to zero mean and unit variance, then \
                              apply learned scale (γ) and shift (β)."
                    .into(),
            },
            Formula {
                name: "Residual Connection".into(),
                latex: r"y = \mathcal{F}(x, \{W_i\}) + x".into(),
                description: "The residual learning formula: the output is the sum of the \
                              learned residual mapping F(x) and the identity shortcut x."
                    .into(),
            },
            Formula {
                name: "Cross-Entropy Loss".into(),
                latex: r"\mathcal{L} = -\frac{1}{N}\sum_{i=1}^{N}\sum_{c=1}^{C} y_{i,c} \log(\hat{y}_{i,c})".into(),
                description: "Loss function for multi-class classification: measures divergence \
                              between predicted probabilities and true labels."
                    .into(),
            },
        ],
        references: vec![
            Reference {
                title: "ImageNet Classification with Deep Convolutional Neural Networks (AlexNet)".into(),
                url: Some("https://papers.nips.cc/paper/2012/hash/c399862d3b9d6b76c8436e924a68c45b-Abstract.html".into()),
                authors: Some("Alex Krizhevsky, Ilya Sutskever, Geoffrey E. Hinton".into()),
            },
            Reference {
                title: "Very Deep Convolutional Networks for Large-Scale Image Recognition (VGGNet)".into(),
                url: Some("https://arxiv.org/abs/1409.1556".into()),
                authors: Some("Karen Simonyan, Andrew Zisserman".into()),
            },
            Reference {
                title: "Deep Residual Learning for Image Recognition (ResNet)".into(),
                url: Some("https://arxiv.org/abs/1512.03385".into()),
                authors: Some("Kaiming He, Xiangyu Zhang, Shaoqing Ren, Jian Sun".into()),
            },
            Reference {
                title: "Batch Normalization: Accelerating Deep Network Training".into(),
                url: Some("https://arxiv.org/abs/1502.03167".into()),
                authors: Some("Sergey Ioffe, Christian Szegedy".into()),
            },
            Reference {
                title: "Deep Learning (Goodfellow, Bengio, Courville) -- Chapter 9: Convolutional Networks".into(),
                url: Some("https://www.deeplearningbook.org/".into()),
                authors: Some("Ian Goodfellow, Yoshua Bengio, Aaron Courville".into()),
            },
        ],
        training_tips: vec![
            "Use data augmentation (flips, rotations, crops) to prevent overfitting and improve generalization".into(),
            "Start with a pre-trained model and fine-tune — transfer learning is almost always better than training from scratch".into(),
            "Apply learning rate scheduling (cosine annealing or step decay) for better convergence".into(),
            "Use batch normalization after convolution layers for training stability and faster convergence".into(),
            "Normalize pixel values to [0, 1] or standardize per-channel; mismatched input scales cause slow training".into(),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cnn_education_simple() {
        let edu = cnn_education(&CnnVariant::SimpleCnn);
        assert!(edu.title.contains("CNN"));
        assert!(!edu.summary.is_empty());
        assert!(!edu.theory.is_empty());
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.use_cases.is_empty());
        assert!(!edu.limitations.is_empty());
        assert!(!edu.key_formulas.is_empty());
        assert!(!edu.references.is_empty());
    }

    #[test]
    fn test_cnn_education_has_key_topics() {
        let edu = cnn_education(&CnnVariant::SimpleCnn);
        assert!(edu.theory.contains("Convolution"));
        assert!(edu.theory.contains("Pooling"));
        assert!(edu.theory.contains("Feature Maps"));
        assert!(edu.theory.contains("Receptive Field"));
        assert!(edu.theory.contains("Batch Normalization"));
    }

    #[test]
    fn test_cnn_education_vgg_variant() {
        let edu = cnn_education(&CnnVariant::VggStyle { depth: 11 });
        assert!(edu.title.contains("VGG"));
        assert!(edu.theory.contains("VGG-11"));
    }

    #[test]
    fn test_cnn_education_resnet_variant() {
        let edu = cnn_education(&CnnVariant::ResNetStyle { depth: 18 });
        assert!(edu.title.contains("ResNet"));
        assert!(edu.theory.contains("residual learning"));
    }

    #[test]
    fn test_cnn_education_formulas() {
        let edu = cnn_education(&CnnVariant::SimpleCnn);
        assert!(edu.key_formulas.len() >= 5);
        let names: Vec<&str> = edu.key_formulas.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"2D Convolution"));
        assert!(names.contains(&"Output Size"));
        assert!(names.contains(&"Residual Connection"));
        assert!(names.contains(&"Cross-Entropy Loss"));
    }

    #[test]
    fn test_cnn_education_references() {
        let edu = cnn_education(&CnnVariant::SimpleCnn);
        assert!(edu.references.len() >= 4);
        let has_resnet = edu.references.iter().any(|r| r.title.contains("Residual"));
        assert!(has_resnet, "Should reference ResNet paper");
        let has_vgg = edu.references.iter().any(|r| r.title.contains("VGG"));
        assert!(has_vgg, "Should reference VGGNet paper");
    }
}
