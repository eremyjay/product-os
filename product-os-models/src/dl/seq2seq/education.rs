//! Educational content for Encoder-Decoder Transformer (Seq2Seq).
//!
//! Covers cross-attention, auto-regressive decoding, and sequence-to-sequence tasks.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the Seq2Seq model kind.
pub fn seq2seq_education() -> EducationContent {
    EducationContent {
        title: "Encoder-Decoder Transformer (Seq2Seq)".into(),
        summary: "A Transformer that encodes a source sequence and autoregressively \
                  decodes a target sequence. The standard architecture for translation, \
                  summarization, and other sequence-to-sequence tasks."
            .into(),
        theory: r#"## Encoder-Decoder Transformer

The original Transformer architecture from "Attention Is All You Need" uses an
**encoder** to process the source sequence and a **decoder** to generate the target
sequence one token at a time.

### Encoder

The encoder is a stack of identical layers, each containing:
1. Multi-head **self-attention** over the source sequence
2. Position-wise **feed-forward** network
3. Residual connections and layer normalisation

### Decoder

The decoder has three sub-layers per layer:
1. **Masked self-attention** on the target sequence (causal: can only attend to
   previous positions to prevent information leakage during training)
2. **Cross-attention** attending to the encoder output (queries from decoder,
   keys/values from encoder)
3. Position-wise feed-forward network

### Auto-regressive Generation

At inference time, the decoder generates one token at a time:
1. Encode the full source sequence once
2. Feed the start token to the decoder
3. Take the argmax (or sample) of the output logits for the next token
4. Append that token and repeat until an end token is generated
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Encoder".into(),
                description: "Processes the full source sequence in parallel using \
                              self-attention. Each position attends to all other positions."
                    .into(),
                visualization_hint: Some("encoder_diagram".into()),
            },
            EducationStep {
                title: "Cross-Attention".into(),
                description: "The decoder attends to the encoder output: queries come from \
                              the target side, keys and values from the source side."
                    .into(),
                visualization_hint: Some("cross_attention_diagram".into()),
            },
            EducationStep {
                title: "Masked Self-Attention".into(),
                description: "In the decoder, each position can only attend to earlier \
                              positions. This causal mask prevents the model from 'cheating'."
                    .into(),
                visualization_hint: Some("causal_mask_diagram".into()),
            },
            EducationStep {
                title: "Auto-regressive Decoding".into(),
                description: "At inference, tokens are generated one at a time. Each new \
                              token is fed back to produce the next."
                    .into(),
                visualization_hint: Some("autoregressive_diagram".into()),
            },
        ],
        use_cases: vec![
            "Machine translation".into(),
            "Text summarization".into(),
            "Code generation / transpilation".into(),
            "Speech-to-text transcription".into(),
            "Question answering (extractive and generative)".into(),
        ],
        limitations: vec![
            "Auto-regressive decoding is inherently sequential (slow)".into(),
            "Requires paired source-target data for training".into(),
            "Memory scales quadratically with sequence length".into(),
            "Exposure bias: training uses teacher forcing, inference uses model outputs".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Cross-Attention".into(),
                latex: r"\text{CrossAttn}(Q,K,V) = \text{softmax}\!\left(\frac{QK^\top}{\sqrt{d_k}}\right)V"
                    .into(),
                description: "Q from decoder, K and V from encoder output.".into(),
            },
            Formula {
                name: "Causal Mask".into(),
                latex: r"M_{ij} = \begin{cases} 0 & \text{if } j \le i \\ -\infty & \text{otherwise} \end{cases}"
                    .into(),
                description: "Prevents attending to future positions in the decoder.".into(),
            },
            Formula {
                name: "Seq2Seq Loss".into(),
                latex: r"\mathcal{L} = -\sum_{t=1}^{T} \log P(y_t \mid y_{<t}, \mathbf{x})".into(),
                description: "Cross-entropy over the target sequence given source and previous targets.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Attention Is All You Need".into(),
                url: Some("https://arxiv.org/abs/1706.03762".into()),
                authors: Some("Vaswani et al.".into()),
            },
            Reference {
                title: "Sequence to Sequence Learning with Neural Networks".into(),
                url: Some("https://arxiv.org/abs/1409.3215".into()),
                authors: Some("Sutskever, Vinyals, Le".into()),
            },
        ],
        training_tips: vec![
            "Use teacher forcing during training (feed ground-truth target tokens).".into(),
            "Apply label smoothing (e.g., 0.1) to reduce overconfidence.".into(),
            "Use a warmup learning rate schedule for stable training.".into(),
            "For small datasets, use fewer layers and smaller d_model.".into(),
        ],
    }
}
