//! YOLO object detection Burn model definitions.
//!
//! Defines [`YoloModel`] with convolutional backbone and detection heads.
//! Supports YOLOv3 and YOLOv5-style architectures.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// YOLO configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct YoloConfig {
    /// Number of object classes.
    pub num_classes: usize,
    /// Input image size (height/width, assumed square).
    pub input_size: usize,
    /// Number of anchor boxes per grid cell.
    pub anchors_per_cell: usize,
    /// Backbone feature dimensions (e.g., [64, 128, 256, 512]).
    pub backbone_features: Vec<usize>,
    /// Anchor box dimensions as (w, h) pairs normalised to grid-cell size.
    pub anchor_boxes: Vec<(f32, f32)>,
}

impl Default for YoloConfig {
    fn default() -> Self {
        Self {
            num_classes: 80,
            input_size: 416,
            anchors_per_cell: 3,
            backbone_features: vec![64, 128, 256, 512],
            anchor_boxes: vec![(10.0, 13.0), (16.0, 30.0), (33.0, 23.0)],
        }
    }
}

/// YOLO model: convolutional backbone + detection head.
///
/// Architecture:
/// - Backbone: Conv2d layers with stride-2 downsampling (Darknet-style)
/// - Detection head: 1x1 Conv2d predicting (x, y, w, h, confidence, class_probs) per anchor
/// - Output reshaped to [B, S, S, anchors, 5+C]
pub struct YoloModel<B: Backend> {
    /// Conv backbone layers with batch-norm.
    pub(crate) backbone_convs: Vec<nn::conv::Conv2d<B>>,
    pub(crate) backbone_bns: Vec<nn::BatchNorm<B>>,
    /// 1x1 detection head conv.
    pub(crate) detection_head: nn::conv::Conv2d<B>,
    num_classes: usize,
    anchors_per_cell: usize,
    #[allow(dead_code)]
    grid_size: usize,
}

impl<B: Backend> YoloModel<B> {
    /// Create a new YOLO model.
    pub fn new(device: &B::Device, config: &YoloConfig) -> Self {
        let mut backbone_convs = Vec::new();
        let mut backbone_bns = Vec::new();
        let mut prev_channels = 3usize;

        for &dim in &config.backbone_features {
            let conv = nn::conv::Conv2dConfig::new([prev_channels, dim], [3, 3])
                .with_stride([2, 2])
                .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
                .init(device);
            let bn = nn::BatchNormConfig::new(dim).init(device);
            backbone_convs.push(conv);
            backbone_bns.push(bn);
            prev_channels = dim;
        }

        let out_per_anchor = 5 + config.num_classes;
        let detection_head = nn::conv::Conv2dConfig::new(
            [prev_channels, config.anchors_per_cell * out_per_anchor],
            [1, 1],
        )
        .init(device);

        // Grid size is the spatial resolution after all stride-2 downsamples
        let grid_size = config.input_size >> config.backbone_features.len();
        let grid_size = grid_size.max(1);

        Self {
            backbone_convs,
            backbone_bns,
            detection_head,
            num_classes: config.num_classes,
            anchors_per_cell: config.anchors_per_cell,
            grid_size,
        }
    }

    /// Forward pass: image [B,C,H,W] -> grid predictions [B, S*S*anchors, 5+num_classes].
    pub fn forward(&self, x: Tensor<B, 4>) -> Tensor<B, 3> {
        let mut h = x;

        for (conv, bn) in self.backbone_convs.iter().zip(self.backbone_bns.iter()) {
            h = act::relu(bn.forward(conv.forward(h)));
        }

        // Detection head: [B, anchors*(5+C), S, S]
        let det = self.detection_head.forward(h);
        let [b, _channels, s_h, s_w] = det.dims();
        let out_per_anchor = 5 + self.num_classes;

        // Reshape to [B, anchors, 5+C, S, S] -> permute -> [B, S, S, anchors, 5+C]
        // We use a simpler reshape path: [B, S*S*anchors, 5+C]
        det.reshape([b, self.anchors_per_cell, out_per_anchor, s_h * s_w])
            .swap_dims(1, 3) // [B, S*S, out_per_anchor, anchors]
            .swap_dims(2, 3) // [B, S*S, anchors, out_per_anchor]
            .reshape([b, s_h * s_w * self.anchors_per_cell, out_per_anchor])
    }

    /// Forward pass returning flat detection features (legacy API).
    pub fn forward_flat(&self, x: Tensor<B, 4>) -> Tensor<B, 2> {
        let out = self.forward(x);
        let [b, n, d] = out.dims();
        out.reshape([b, n * d])
    }
}
