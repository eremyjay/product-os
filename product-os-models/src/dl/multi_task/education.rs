//! Educational content for Multi-Task Learning.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the Multi-Task Learning model kind.
pub fn multi_task_education() -> EducationContent {
    EducationContent {
        title: "Multi-Task Learning".into(),
        summary: "Train a single model to perform multiple related tasks simultaneously, \
                  sharing representations across tasks for improved sample efficiency."
            .into(),
        theory: r#"## Multi-Task Learning

Multi-Task Learning (MTL) trains one model on multiple related tasks at once.
A shared encoder learns representations useful for all tasks, while task-specific
heads produce the final outputs.

### Architecture

- **Shared layers**: Encode input into a common representation.
- **Task heads**: Each task has its own output layer (regression or classification).

### Benefits

- **Transfer**: Knowledge from one task helps others.
- **Regularization**: Shared parameters reduce overfitting.
- **Efficiency**: One model instead of many.
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Shared Encoder".into(),
                description: "The shared layers learn a representation useful for all tasks."
                    .into(),
                visualization_hint: Some("shared_encoder".into()),
            },
            EducationStep {
                title: "Task Heads".into(),
                description: "Each task has a dedicated output layer.".into(),
                visualization_hint: Some("task_heads".into()),
            },
        ],
        use_cases: vec![
            "Recommendation (click + purchase + dwell time)".into(),
            "NLP (sentiment + intent + NER)".into(),
            "Vision (detection + segmentation + depth)".into(),
        ],
        limitations: vec![
            "Negative transfer if tasks are unrelated".into(),
            "Task balancing can be tricky".into(),
        ],
        key_formulas: vec![Formula {
            name: "Joint Loss".into(),
            latex: r"\mathcal{L} = \sum_t w_t \mathcal{L}_t".into(),
            description: "Weighted sum of per-task losses.".into(),
        }],
        references: vec![Reference {
            title: "Multi-Task Learning".into(),
            url: Some("https://arxiv.org/abs/1706.05098".into()),
            authors: Some("Ruder".to_string()),
        }],
        training_tips: vec![
            "Balance task losses (e.g., uncertainty weighting).".into(),
            "Use related tasks for positive transfer.".into(),
        ],
    }
}
