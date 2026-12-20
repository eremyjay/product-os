//! Educational content for YOLO object detection.
//!
//! Covers anchor boxes, grid-based detection, and NMS.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the YOLO model kind.
pub fn yolo_education() -> EducationContent {
    EducationContent {
        title: "YOLO: You Only Look Once".into(),
        summary: "Real-time object detection that predicts bounding boxes and \
                  class probabilities in a single forward pass using anchor boxes."
            .into(),
        theory: r#"## YOLO Object Detection

YOLO (You Only Look Once) divides the image into a grid and predicts bounding boxes
and class probabilities for each grid cell. Unlike two-stage detectors (R-CNN),
YOLO is single-stage and runs in real time.

### Grid-Based Prediction

For an image of size $S \times S$, the output is a $G \times G$ grid. Each cell predicts
$B$ anchor boxes, each with:
- $(x, y, w, h)$ — box coordinates (relative to cell)
- $p_{\text{obj}}$ — objectness confidence
- $p_1, \ldots, p_C$ — class probabilities

### Loss Function

$$\mathcal{L} = \lambda_{\text{coord}} \mathcal{L}_{\text{coord}} + \mathcal{L}_{\text{conf}} + \mathcal{L}_{\text{class}}$$

- **Coordinate loss**: MSE on $(x, y, w, h)$ for boxes with objects
- **Confidence loss**: Binary cross-entropy for objectness
- **Class loss**: Cross-entropy for class predictions

### Non-Maximum Suppression (NMS)

After prediction, overlapping boxes are filtered:
1. Sort by confidence
2. Keep highest-confidence box
3. Suppress boxes with IoU > threshold
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Grid Division".into(),
                description: "The image is divided into a grid. Each cell is responsible \
                              for detecting objects whose center falls within it."
                    .into(),
                visualization_hint: Some("grid_diagram".into()),
            },
            EducationStep {
                title: "Anchor Boxes".into(),
                description: "Each cell predicts multiple boxes (anchors) of different \
                              aspect ratios to handle various object shapes."
                    .into(),
                visualization_hint: Some("anchor_boxes".into()),
            },
            EducationStep {
                title: "Backbone + Head".into(),
                description: "A CNN backbone extracts features; the detection head \
                              predicts box coordinates and class scores per anchor."
                    .into(),
                visualization_hint: Some("yolo_architecture".into()),
            },
            EducationStep {
                title: "NMS".into(),
                description: "Non-maximum suppression removes duplicate detections \
                              by keeping the highest-confidence box in each overlap group."
                    .into(),
                visualization_hint: Some("nms_diagram".into()),
            },
        ],
        use_cases: vec![
            "Real-time object detection in video".into(),
            "Autonomous driving (pedestrians, vehicles)".into(),
            "Surveillance and security".into(),
            "Retail analytics (product detection)".into(),
            "Medical imaging (lesion detection)".into(),
        ],
        limitations: vec![
            "Struggles with very small objects".into(),
            "Fixed grid may miss objects at cell boundaries".into(),
            "Requires many annotated bounding boxes for training".into(),
            "Anchor design affects performance on different datasets".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "IoU (Intersection over Union)".into(),
                latex: r"\text{IoU} = \frac{|A \cap B|}{|A \cup B|}".into(),
                description: "Overlap metric for comparing predicted and ground-truth boxes.".into(),
            },
            Formula {
                name: "Box Coordinates".into(),
                latex: r"(x, y, w, h) \rightarrow \text{center and size}".into(),
                description: "YOLO predicts center (x,y) and dimensions (w,h) relative to cell.".into(),
            },
            Formula {
                name: "Objectness".into(),
                latex: r"p_{\text{obj}} = P(\text{object in box})".into(),
                description: "Confidence that the box contains any object.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "You Only Look Once: Unified Real-Time Object Detection".into(),
                url: Some("https://arxiv.org/abs/1506.02640".into()),
                authors: Some("Redmon et al.".into()),
            },
            Reference {
                title: "YOLOv3: An Incremental Improvement".into(),
                url: Some("https://arxiv.org/abs/1804.02767".into()),
                authors: Some("Redmon & Farhadi".into()),
            },
        ],
        training_tips: vec![
            "Use data augmentation (flip, scale, color jitter) for robustness.".into(),
            "Anchor sizes should match your dataset's object scales.".into(),
            "Balance positive/negative samples; use focal loss for crowded scenes.".into(),
        ],
    }
}
