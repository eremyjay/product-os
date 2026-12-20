//! Educational content for Embedding models.
//!
//! Covers contrastive learning, triplet loss, and representation learning.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the Embedding model kind.
pub fn embedding_education() -> EducationContent {
    EducationContent {
        title: "Embedding Models".into(),
        summary: "Neural encoders that map inputs (text, images) to dense vector \
                  representations in a shared embedding space for similarity and retrieval."
            .into(),
        theory: r#"## Embedding Models

Embedding models learn to map inputs into a **dense vector space** where semantic
similarity corresponds to geometric proximity. They are trained with contrastive
or triplet objectives that pull similar items together and push dissimilar ones apart.

### Architecture

A typical embedding model uses an encoder stack (Linear + ReLU) followed by a
projection to the embedding dimension. For sequences, mean-pooling aggregates
across the sequence length.

$$\mathbf{e} = f_{\text{enc}}(\mathbf{x})$$

### Contrastive Loss (e.g., InfoNCE)

For a batch of $N$ pairs $(x_i, y_i)$ where $y_i$ is the positive for $x_i$:

$$\mathcal{L} = -\log \frac{\exp(\text{sim}(e_i, e_i^+)/\tau)}{\sum_{j=1}^{N} \exp(\text{sim}(e_i, e_j)/\tau)}$$

where $\text{sim}$ is typically cosine similarity and $\tau$ is a temperature.

### Triplet Loss

For triplets (anchor $a$, positive $p$, negative $n$):

$$\mathcal{L} = \max(0, d(a,p) - d(a,n) + \text{margin})$$

The model learns to make $d(a,p) < d(a,n)$.
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Encoder".into(),
                description: "The encoder maps raw input (text tokens, image pixels) \
                              through hidden layers to a fixed-size representation."
                    .into(),
                visualization_hint: Some("encoder_diagram".into()),
            },
            EducationStep {
                title: "Embedding Space".into(),
                description: "Output vectors live in a space where similar items \
                              are close and dissimilar items are far apart."
                    .into(),
                visualization_hint: Some("embedding_visualization".into()),
            },
            EducationStep {
                title: "Contrastive Training".into(),
                description: "Pairs of similar items (positives) are pulled together; \
                              negatives are pushed apart via the loss function."
                    .into(),
                visualization_hint: Some("contrastive_diagram".into()),
            },
        ],
        use_cases: vec![
            "Semantic search and retrieval".into(),
            "Image-text matching (CLIP-style)".into(),
            "Deduplication and clustering".into(),
            "Recommendation (user/item embeddings)".into(),
            "Zero-shot classification via nearest neighbour".into(),
        ],
        limitations: vec![
            "Requires paired or triplet data for training".into(),
            "Embedding quality depends on training data distribution".into(),
            "Fixed embedding dimension may not suit all use cases".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Cosine Similarity".into(),
                latex: r"\text{sim}(\mathbf{a}, \mathbf{b}) = \frac{\mathbf{a} \cdot \mathbf{b}}{\|\mathbf{a}\| \|\mathbf{b}\|}".into(),
                description: "Measures angle between vectors; range [-1, 1].".into(),
            },
            Formula {
                name: "Triplet Loss".into(),
                latex: r"\mathcal{L} = \max(0, d(a,p) - d(a,n) + m)".into(),
                description: "Ensures anchor-positive distance is less than anchor-negative.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Learning a Similarity Metric Discriminatively".into(),
                url: Some("https://www.cs.cornell.edu/~kilian/research/learning_a_metric/learning_a_metric.html".into()),
                authors: Some("Chopra, Hadsell, LeCun".into()),
            },
            Reference {
                title: "CLIP: Learning Transferable Visual Models".into(),
                url: Some("https://arxiv.org/abs/2103.00020".into()),
                authors: Some("Radford et al.".into()),
            },
        ],
        training_tips: vec![
            "Use hard negative mining to improve contrastive learning.".into(),
            "Temperature τ in InfoNCE affects the sharpness of the distribution.".into(),
            "Normalise embeddings (L2) before computing similarities.".into(),
        ],
    }
}
