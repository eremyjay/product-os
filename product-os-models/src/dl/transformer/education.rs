//! Educational content for Transformer architectures.
//!
//! Covers the attention mechanism, positional encoding, layer normalisation,
//! encoder blocks, text classification with Transformers, Vision Transformers,
//! and practical training advice.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

use super::kind::TransformerVariant;

/// Generate educational content for a Transformer variant.
pub fn transformer_education(variant: &TransformerVariant) -> EducationContent {
    let (title, variant_theory) = match variant {
        TransformerVariant::TextClassifier => (
            "Transformer Text Classifier",
            r#"### Text Classification with Transformers

An encoder-only Transformer for text classification works as follows:

1. **Tokenisation:** Input text is split into tokens (words or sub-words) and
   mapped to integer IDs via a vocabulary.
2. **Embedding:** Each token ID is looked up in an embedding table, producing
   a dense vector of dimension $d_{\text{model}}$.
3. **Positional encoding:** Since self-attention is permutation-equivariant,
   positional information is added to the embeddings.
4. **Encoder stack:** The sequence passes through $N$ encoder blocks, each
   applying self-attention followed by a feed-forward network.
5. **Pooling:** The final encoder outputs are aggregated (mean pooling or
   CLS token) into a single vector.
6. **Classification head:** A linear layer maps the pooled representation
   to class logits.

**Advantages over RNNs:**
- Processes all positions in parallel (no sequential bottleneck)
- Captures long-range dependencies via direct attention connections
- Scales better to large datasets and model sizes

**When to use:**
- Sentiment analysis, topic classification, intent detection
- Any text classification task where context matters
- When parallel training speed is important"#,
        ),
        TransformerVariant::ViT => (
            "Vision Transformer (ViT)",
            r#"### Vision Transformer (ViT)

The Vision Transformer (Dosovitskiy et al., 2020) applies the Transformer
architecture directly to image classification:

1. **Patch extraction:** The image is divided into fixed-size patches
   (e.g., 16×16 pixels). Each patch is flattened and linearly projected
   to $d_{\text{model}}$ dimensions.
2. **CLS token:** A learnable classification token is prepended to the
   patch sequence.
3. **Position embedding:** Learnable position embeddings are added to
   each patch (and the CLS token).
4. **Encoder stack:** The sequence passes through standard Transformer
   encoder blocks.
5. **Classification:** The CLS token's final representation is fed to
   a linear head for classification.

**Key insight:** By treating image patches as tokens, ViT uses the
Transformer's ability to model long-range spatial dependencies. A patch
in the top-left can directly attend to a patch in the bottom-right in
a single layer, unlike CNNs which require many stacked layers for the
same receptive field.

**When to use:**
- Image classification (especially with large datasets or pre-training)
- When global spatial context is important
- Transfer learning from large pre-trained ViT models

**Limitations:**
- Requires more data than CNNs to train from scratch (no inductive bias
  for local spatial structure)
- Quadratic memory in sequence length (number of patches)
- Pre-trained models can be very large"#,
        ),
    };

    EducationContent {
        title: title.into(),
        summary: "A Transformer-based model that uses self-attention to process sequences \
                  (text tokens or image patches) in parallel, capturing long-range \
                  dependencies without recurrence."
            .into(),
        theory: format!(
            r#"## Transformer Architecture

The Transformer, introduced in ["Attention Is All You Need"](https://arxiv.org/abs/1706.03762)
(Vaswani et al., 2017), revolutionised sequence modelling by replacing
recurrence entirely with **self-attention**. This allows parallel processing
of all positions and direct modelling of long-range dependencies.

### Self-Attention

Self-attention computes a weighted sum of all positions in a sequence,
where the weights are determined by the similarity between positions:

$$\text{{Attention}}(Q, K, V) = \text{{softmax}}\left(\frac{{QK^T}}{{\sqrt{{d_k}}}}\right) V$$

- **Query (Q):** "What am I looking for?"
- **Key (K):** "What do I contain?"
- **Value (V):** "What information do I provide?"
- **Scaling by $\sqrt{{d_k}}$:** prevents softmax from saturating for large dimensions

Each position attends to all other positions, producing a context-aware
representation.

### Multi-Head Attention

Instead of a single attention function, multi-head attention runs $h$
parallel attention "heads", each operating on a different learned
subspace:

$$\text{{MultiHead}}(Q, K, V) = \text{{Concat}}(\text{{head}}_1, \ldots, \text{{head}}_h) W^O$$

where $\text{{head}}_i = \text{{Attention}}(QW_i^Q, KW_i^K, VW_i^V)$.

Different heads can learn different types of relationships (e.g., one
head for syntactic dependencies, another for semantic similarity).

### Positional Encoding

Transformers have no built-in notion of position (unlike RNNs, which
process tokens sequentially). Positional encoding injects order
information:

**Sinusoidal (fixed):**
$$PE(pos, 2i) = \sin(pos / 10000^{{2i/d_{{model}}}})$$
$$PE(pos, 2i+1) = \cos(pos / 10000^{{2i/d_{{model}}}})$$

- Deterministic, no extra parameters
- Can generalise to unseen sequence lengths
- Different frequencies allow the model to learn both fine-grained and
  coarse position information

**Learnable:**
- A trainable embedding table with one vector per position
- More flexible but limited to the maximum training length

### Transformer Encoder Block

Each encoder block applies two sub-layers with residual connections
and layer normalisation:

```
x = x + Dropout(MultiHeadAttention(LayerNorm(x)))
x = x + Dropout(FeedForward(LayerNorm(x)))
```

The **pre-norm** variant (LayerNorm before each sub-layer) is used here
because it trains more stably than the original post-norm variant.

The **feed-forward network** is a two-layer MLP with GELU activation:
$$\text{{FFN}}(x) = \text{{GELU}}(xW_1 + b_1)W_2 + b_2$$

Typically $d_{{ff}} = 4 \times d_{{model}}$.

### Layer Normalisation

Layer normalisation normalises across features (the model dimension)
for each position independently:

$$\text{{LN}}(x) = \frac{{x - \mu}}{{\sigma + \epsilon}} \cdot \gamma + \beta$$

This stabilises training and allows higher learning rates.

### Why Transformers Work

1. **Parallelism:** All positions are processed simultaneously
   (unlike sequential RNNs)
2. **Long-range dependencies:** Any two positions can interact in a
   single attention step (vs. many steps in RNNs)
3. **Scalability:** Performance improves predictably with more data
   and parameters (scaling laws)
4. **Versatility:** The same architecture works for NLP, vision,
   audio, code, and multimodal tasks

{variant_theory}

### Training Tips

- **Warmup + decay:** Use a learning rate warmup (e.g., linear warmup
  over 10% of training) followed by cosine decay
- **AdamW optimizer:** Adam with decoupled weight decay is standard
- **Label smoothing:** Slightly soften one-hot targets to prevent
  overconfidence
- **Gradient clipping:** Clip gradient norms (e.g., max 1.0) for stability
- **Dropout:** Apply to attention weights, feed-forward layers, and
  embeddings (0.1 is typical)
- **Batch size:** Larger batches often help Transformer training
"#
        ),
        how_it_works: vec![
            EducationStep {
                title: "Input Representation".into(),
                description: "Text is tokenised into integer IDs and embedded into dense \
                              vectors. Images are split into patches and linearly projected. \
                              Positional encoding is added so the model knows the order of \
                              tokens/patches."
                    .into(),
                visualization_hint: Some("embedding_diagram".into()),
            },
            EducationStep {
                title: "Self-Attention".into(),
                description: "Each position queries all other positions to compute attention \
                              weights. High weights mean 'this position is relevant to me'. \
                              This allows direct information flow between any two positions, \
                              regardless of distance in the sequence."
                    .into(),
                visualization_hint: Some("attention_heatmap".into()),
            },
            EducationStep {
                title: "Multi-Head Attention".into(),
                description: "Multiple attention heads operate in parallel, each attending \
                              to different aspects of the input (e.g., syntax vs semantics). \
                              Their outputs are concatenated and projected."
                    .into(),
                visualization_hint: Some("multi_head_diagram".into()),
            },
            EducationStep {
                title: "Encoder Block".into(),
                description: "Each encoder block applies: (1) layer norm -> self-attention -> \
                              residual connection, then (2) layer norm -> feed-forward network \
                              -> residual connection. Multiple blocks are stacked to build \
                              increasingly abstract representations."
                    .into(),
                visualization_hint: Some("encoder_block_diagram".into()),
            },
            EducationStep {
                title: "Pooling & Classification".into(),
                description: "For classification, the encoder outputs are pooled into a single \
                              vector (mean pooling for text, CLS token for ViT) and passed \
                              through a linear classification head to produce class logits."
                    .into(),
                visualization_hint: Some("pooling_head_diagram".into()),
            },
            EducationStep {
                title: "Training".into(),
                description: "The model is trained end-to-end with cross-entropy loss. \
                              AdamW optimizer with learning rate warmup and cosine decay \
                              is standard. Dropout is applied to attention weights, \
                              feed-forward layers, and embeddings for regularisation."
                    .into(),
                visualization_hint: Some("training_curve".into()),
            },
        ],
        use_cases: vec![
            "Text classification (sentiment analysis, topic detection, intent recognition)".into(),
            "Image classification (ViT: ImageNet, medical imaging, satellite imagery)".into(),
            "Document classification and categorisation".into(),
            "Named entity recognition (NER) with sequence labelling".into(),
            "Transfer learning: fine-tuning pre-trained Transformer models".into(),
            "Multi-modal tasks combining text and image understanding".into(),
            "Code understanding and classification".into(),
        ],
        limitations: vec![
            "Quadratic memory and compute in sequence length (O(n²) attention)".into(),
            "Requires more training data than CNNs/RNNs to learn from scratch".into(),
            "No inherent inductive bias for local structure (unlike CNNs for images)".into(),
            "Large model sizes can be expensive to train and deploy".into(),
            "ViT needs large pre-training datasets or strong data augmentation for small datasets".into(),
            "Fixed maximum sequence length (cannot process arbitrarily long inputs)".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Scaled Dot-Product Attention".into(),
                latex: r"\text{Attention}(Q, K, V) = \text{softmax}\left(\frac{QK^T}{\sqrt{d_k}}\right) V".into(),
                description: "Core attention mechanism: compute similarity between queries \
                              and keys, normalise with softmax, and use as weights to \
                              aggregate values."
                    .into(),
            },
            Formula {
                name: "Multi-Head Attention".into(),
                latex: r"\text{MultiHead}(Q, K, V) = \text{Concat}(\text{head}_1, \ldots, \text{head}_h) W^O".into(),
                description: "Run multiple attention heads in parallel, each projecting to \
                              d_k dimensions, then concatenate and project back to d_model."
                    .into(),
            },
            Formula {
                name: "Sinusoidal Positional Encoding".into(),
                latex: r"PE(pos, 2i) = \sin\left(\frac{pos}{10000^{2i/d_{\text{model}}}}\right)".into(),
                description: "Fixed positional encoding using sinusoidal functions at \
                              different frequencies, allowing the model to learn relative \
                              position patterns."
                    .into(),
            },
            Formula {
                name: "Layer Normalisation".into(),
                latex: r"\text{LN}(x) = \frac{x - \mu}{\sigma + \epsilon} \cdot \gamma + \beta".into(),
                description: "Normalise across the feature dimension for each position, \
                              with learnable scale (γ) and shift (β) parameters."
                    .into(),
            },
            Formula {
                name: "Feed-Forward Network".into(),
                latex: r"\text{FFN}(x) = \text{GELU}(x W_1 + b_1) W_2 + b_2".into(),
                description: "Two-layer MLP applied position-wise with GELU activation. \
                              Typically d_ff = 4 × d_model."
                    .into(),
            },
            Formula {
                name: "Residual Connection".into(),
                latex: r"x = x + \text{SubLayer}(\text{LN}(x))".into(),
                description: "Pre-norm residual connection: normalise, apply sub-layer, \
                              then add back to the input. Enables gradient flow through \
                              deep networks."
                    .into(),
            },
            Formula {
                name: "Cross-Entropy Loss".into(),
                latex: r"\mathcal{L} = -\frac{1}{N}\sum_{i=1}^{N}\sum_{c=1}^{C} y_{i,c} \log(\hat{y}_{i,c})".into(),
                description: "Loss function for classification: measures divergence between \
                              predicted probabilities and true labels."
                    .into(),
            },
        ],
        references: vec![
            Reference {
                title: "Attention Is All You Need".into(),
                url: Some("https://arxiv.org/abs/1706.03762".into()),
                authors: Some("Ashish Vaswani, Noam Shazeer, Niki Parmar, et al.".into()),
            },
            Reference {
                title: "An Image is Worth 16x16 Words: Transformers for Image Recognition at Scale".into(),
                url: Some("https://arxiv.org/abs/2010.11929".into()),
                authors: Some("Alexey Dosovitskiy, Lucas Beyer, Alexander Kolesnikov, et al.".into()),
            },
            Reference {
                title: "BERT: Pre-training of Deep Bidirectional Transformers for Language Understanding".into(),
                url: Some("https://arxiv.org/abs/1810.04805".into()),
                authors: Some("Jacob Devlin, Ming-Wei Chang, Kenton Lee, Kristina Toutanova".into()),
            },
            Reference {
                title: "On Layer Normalization in the Transformer Architecture (Pre-Norm)".into(),
                url: Some("https://arxiv.org/abs/2002.04745".into()),
                authors: Some("Ruibin Xiong, Yunchang Yang, et al.".into()),
            },
            Reference {
                title: "The Illustrated Transformer".into(),
                url: Some("https://jalammar.github.io/illustrated-transformer/".into()),
                authors: Some("Jay Alammar".into()),
            },
        ],
        training_tips: vec![
            "Use learning rate warmup (linear over 1-5% of steps) followed by cosine decay to stabilize training".into(),
            "Apply dropout (0.1-0.3) on attention weights and feed-forward layers for regularization".into(),
            "Use label smoothing (0.1) for classification tasks to improve generalization".into(),
            "Scale the learning rate by 1/sqrt(d_model) as a starting point; AdamW is the standard optimizer".into(),
            "Larger batch sizes generally help Transformer training — increase batch size before adding more epochs".into(),
        ],
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_transformer_education_text_classifier() {
        let edu = transformer_education(&TransformerVariant::TextClassifier);
        assert!(edu.title.contains("Text Classifier"));
        assert!(!edu.summary.is_empty());
        assert!(!edu.theory.is_empty());
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.use_cases.is_empty());
        assert!(!edu.limitations.is_empty());
        assert!(!edu.key_formulas.is_empty());
        assert!(!edu.references.is_empty());
    }

    #[test]
    fn test_transformer_education_vit() {
        let edu = transformer_education(&TransformerVariant::ViT);
        assert!(edu.title.contains("Vision Transformer"));
        assert!(edu.theory.contains("patch"));
        assert!(edu.theory.contains("CLS token"));
    }

    #[test]
    fn test_transformer_education_has_key_topics() {
        let edu = transformer_education(&TransformerVariant::TextClassifier);
        assert!(edu.theory.contains("Self-Attention"));
        assert!(edu.theory.contains("Multi-Head"));
        assert!(edu.theory.contains("Positional Encoding"));
        assert!(edu.theory.contains("Layer Normalisation"));
        assert!(edu.theory.contains("Why Transformers Work"));
        assert!(edu.theory.contains("Warmup"));
        assert!(edu.theory.contains("AdamW"));
    }

    #[test]
    fn test_transformer_education_formulas() {
        let edu = transformer_education(&TransformerVariant::TextClassifier);
        assert!(edu.key_formulas.len() >= 6);
        let names: Vec<&str> = edu.key_formulas.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"Scaled Dot-Product Attention"));
        assert!(names.contains(&"Multi-Head Attention"));
        assert!(names.contains(&"Sinusoidal Positional Encoding"));
        assert!(names.contains(&"Layer Normalisation"));
        assert!(names.contains(&"Feed-Forward Network"));
        assert!(names.contains(&"Cross-Entropy Loss"));
    }

    #[test]
    fn test_transformer_education_references() {
        let edu = transformer_education(&TransformerVariant::TextClassifier);
        assert!(edu.references.len() >= 4);
        let has_vaswani = edu
            .references
            .iter()
            .any(|r| r.title.contains("Attention Is All You Need"));
        assert!(
            has_vaswani,
            "Should reference the original Transformer paper"
        );
        let has_vit = edu
            .references
            .iter()
            .any(|r| r.title.contains("Image is Worth"));
        assert!(has_vit, "Should reference the ViT paper");
    }

    #[test]
    fn test_transformer_education_steps() {
        let edu = transformer_education(&TransformerVariant::TextClassifier);
        assert!(edu.how_it_works.len() >= 5);
        let titles: Vec<&str> = edu.how_it_works.iter().map(|s| s.title.as_str()).collect();
        assert!(titles.contains(&"Self-Attention"));
        assert!(titles.contains(&"Multi-Head Attention"));
        assert!(titles.contains(&"Encoder Block"));
    }
}
