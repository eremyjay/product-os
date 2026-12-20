//! Educational content for Recurrent Neural Networks.
//!
//! Covers sequential data processing, vanilla RNN mechanics, vanishing
//! gradients, LSTM gating, GRU simplification, BPTT, bidirectional
//! processing, and practical applications.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

use super::kind::RnnVariant;

/// Generate educational content for an RNN variant.
pub fn rnn_education(variant: &RnnVariant) -> EducationContent {
    let (title, variant_theory) = match variant {
        RnnVariant::VanillaRnn => (
            "Vanilla Recurrent Neural Network (RNN)",
            r#"### Vanilla RNN

The basic RNN maintains a hidden state $h_t$ that is updated at each time step:

$$h_t = \tanh(W_{ih} \cdot x_t + W_{hh} \cdot h_{t-1} + b)$$

where $x_t$ is the input at time $t$, $W_{ih}$ maps input to hidden, and
$W_{hh}$ maps previous hidden to current hidden.

**Strengths:** Simple architecture, easy to understand.

**Weakness:** Suffers from the **vanishing gradient problem** -- gradients
shrink exponentially as they are backpropagated through many time steps,
making it difficult to learn long-range dependencies.

This is addressed by gated architectures (LSTM, GRU)."#,
        ),
        RnnVariant::Lstm => (
            "Long Short-Term Memory (LSTM)",
            r#"### LSTM Architecture

The LSTM solves the vanishing gradient problem by introducing a **cell state**
$C_t$ that acts as an information highway, controlled by three gates:

1. **Forget gate** $f_t = \sigma(W_f \cdot [h_{t-1}, x_t] + b_f)$
   - Decides what information to discard from the cell state
   - Sigmoid output: 0 = completely forget, 1 = completely keep

2. **Input gate** $i_t = \sigma(W_i \cdot [h_{t-1}, x_t] + b_i)$
   - Decides what new information to store in the cell state
   - Works with a candidate value $\tilde{C}_t = \tanh(W_C \cdot [h_{t-1}, x_t] + b_C)$

3. **Cell state update** $C_t = f_t \cdot C_{t-1} + i_t \cdot \tilde{C}_t$
   - The cell state highway: old information filtered by forget gate,
     new information filtered by input gate

4. **Output gate** $o_t = \sigma(W_o \cdot [h_{t-1}, x_t] + b_o)$
   - Decides what parts of the cell state to output
   - $h_t = o_t \cdot \tanh(C_t)$

The cell state can carry information across many time steps with minimal
degradation, allowing LSTMs to capture dependencies over 100+ steps."#,
        ),
        RnnVariant::Gru => (
            "Gated Recurrent Unit (GRU)",
            r#"### GRU Architecture

The GRU is a simplified gating mechanism that combines the forget and input
gates of LSTM into a single **update gate**, and merges the cell state and
hidden state:

1. **Update gate** $z_t = \sigma(W_z \cdot [h_{t-1}, x_t])$
   - Combines the roles of LSTM's forget and input gates
   - Determines how much of the previous hidden state to keep

2. **Reset gate** $r_t = \sigma(W_r \cdot [h_{t-1}, x_t])$
   - Determines how much of the previous hidden state to forget
     when computing the candidate hidden state

3. **Candidate** $\tilde{h}_t = \tanh(W \cdot [r_t \cdot h_{t-1}, x_t])$
   - The reset gate controls how much past information is used

4. **Output** $h_t = (1 - z_t) \cdot h_{t-1} + z_t \cdot \tilde{h}_t$
   - Interpolation between old and new hidden state

**Advantages over LSTM:**
- Fewer parameters (2 gates vs 3)
- Often trains faster
- Comparable performance on many tasks
- No separate cell state to manage"#,
        ),
    };

    EducationContent {
        title: title.into(),
        summary: "A recurrent neural network that processes sequential data by maintaining a \
                  hidden state updated at each time step, capturing temporal dependencies \
                  in the input."
            .into(),
        theory: format!(
            r#"## Recurrent Neural Networks

RNNs are designed for **sequential data** -- data where order matters.
Unlike feedforward networks that process fixed-size inputs, RNNs can handle
variable-length sequences by processing one element at a time while
maintaining a "memory" (hidden state).

### Why Order Matters

In many domains, the meaning of a data point depends on what came before:
- **Language:** "not bad" means good; "bad" alone means bad
- **Time series:** stock prices depend on historical trends
- **Music:** the next note depends on the melody so far

### Unrolling Through Time

An RNN can be "unrolled" into a chain of identical modules, each passing
information to the next:

```
x₁ → [RNN] → x₂ → [RNN] → x₃ → [RNN] → ...
       ↓              ↓              ↓
      h₁            h₂            h₃
```

Each module shares the same weights, so the network can process sequences
of any length.

### Vanishing and Exploding Gradients

During **Backpropagation Through Time (BPTT)**, gradients are multiplied
by the recurrent weight matrix at each time step. Over many steps:

- If the largest eigenvalue of $W_{{hh}} < 1$: gradients **vanish** → the
  network cannot learn long-range dependencies
- If the largest eigenvalue of $W_{{hh}} > 1$: gradients **explode** → the
  network becomes unstable

**Solutions:**
- **LSTM/GRU gating:** additive cell state allows gradients to flow unimpeded
- **Gradient clipping:** cap gradient norms to prevent explosion
- **Careful initialisation:** orthogonal initialisation of recurrent weights

{variant_theory}

### Bidirectional Processing

Standard RNNs process sequences left-to-right. A **bidirectional RNN** uses
two separate RNNs: one reading forward, one reading backward. Their outputs
are concatenated, giving each position context from both past and future:

$$h_t = [\overrightarrow{{h_t}}, \overleftarrow{{h_t}}]$$

This doubles the hidden dimension but can significantly improve performance
on tasks where future context is available (e.g., named entity recognition,
but not real-time prediction).

### Backpropagation Through Time (BPTT)

BPTT is the standard algorithm for training RNNs:

1. **Unroll** the network for $T$ time steps
2. **Forward pass:** compute all hidden states and outputs
3. **Backward pass:** compute gradients by chaining derivatives through time
4. **Update:** apply gradient descent

For long sequences, **Truncated BPTT** limits the backward pass to a
fixed number of steps, trading gradient accuracy for computational efficiency.

### Practical Considerations

- **Gradient clipping** (max norm) is essential for stable RNN training
- **Layer normalisation** can improve convergence
- **Packed sequences** avoid wasting compute on padding
- Start with LSTM or GRU (not vanilla RNN) for most tasks
- Bidirectional models are preferred when the full sequence is available
"#
        ),
        how_it_works: vec![
            EducationStep {
                title: "Sequential Input".into(),
                description: "The input is a sequence of feature vectors, one per time step. \
                              For example, a sentence is a sequence of word embeddings, or a \
                              time series is a sequence of measurement vectors."
                    .into(),
                visualization_hint: Some("sequence_input".into()),
            },
            EducationStep {
                title: "Hidden State Initialisation".into(),
                description: "The hidden state h₀ is initialised (usually to zeros). This \
                              represents the network's 'memory' before seeing any input."
                    .into(),
                visualization_hint: Some("hidden_init".into()),
            },
            EducationStep {
                title: "Recurrent Processing".into(),
                description: "At each time step t, the RNN combines the current input x_t \
                              with the previous hidden state h_{t-1} to produce a new hidden \
                              state h_t. In gated variants (LSTM, GRU), gates control what \
                              information flows through."
                    .into(),
                visualization_hint: Some("rnn_step_animation".into()),
            },
            EducationStep {
                title: "Gating Mechanism (LSTM/GRU)".into(),
                description: "Gates are sigmoid-activated layers that output values between \
                              0 and 1, acting as soft switches. The forget gate decides what \
                              to discard, the input gate what to store, and the output gate \
                              what to expose. GRU simplifies this to update and reset gates."
                    .into(),
                visualization_hint: Some("gate_diagram".into()),
            },
            EducationStep {
                title: "Sequence Encoding".into(),
                description: "After processing all time steps, the final hidden state (or a \
                              combination of all hidden states) encodes the entire sequence. \
                              For classification, this encoding is passed through a fully \
                              connected layer to produce class logits."
                    .into(),
                visualization_hint: Some("sequence_encoding".into()),
            },
            EducationStep {
                title: "Training via BPTT".into(),
                description: "Backpropagation Through Time unrolls the network and computes \
                              gradients across all time steps. Gradient clipping is applied \
                              to prevent exploding gradients, a common issue in RNN training."
                    .into(),
                visualization_hint: Some("bptt_diagram".into()),
            },
        ],
        use_cases: vec![
            "Natural language processing (text classification, sentiment analysis)".into(),
            "Time series forecasting (stock prices, weather, sensor data)".into(),
            "Speech recognition and synthesis".into(),
            "Machine translation (encoder-decoder architecture)".into(),
            "Music generation and audio processing".into(),
            "Handwriting recognition and generation".into(),
            "Anomaly detection in sequential data".into(),
        ],
        limitations: vec![
            "Vanilla RNNs struggle with long-range dependencies (vanishing gradients)".into(),
            "Sequential processing prevents parallelisation (slower than Transformers)".into(),
            "LSTM/GRU have more parameters than simple RNNs, increasing training time".into(),
            "Bidirectional models require the full sequence upfront (not suitable for streaming)".into(),
            "Difficult to interpret what the hidden state has learned".into(),
            "Being superseded by Transformers for many NLP tasks".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "Vanilla RNN Update".into(),
                latex: r"h_t = \tanh(W_{ih} \cdot x_t + W_{hh} \cdot h_{t-1} + b)".into(),
                description: "The basic RNN hidden state update: combine current input and \
                              previous hidden state through a tanh non-linearity."
                    .into(),
            },
            Formula {
                name: "LSTM Forget Gate".into(),
                latex: r"f_t = \sigma(W_f \cdot [h_{t-1}, x_t] + b_f)".into(),
                description: "Decides what information to discard from the cell state. \
                              Sigmoid output: 0 = forget, 1 = keep."
                    .into(),
            },
            Formula {
                name: "LSTM Cell State Update".into(),
                latex: r"C_t = f_t \cdot C_{t-1} + i_t \cdot \tilde{C}_t".into(),
                description: "The cell state highway: old cell filtered by forget gate, \
                              new candidate information filtered by input gate."
                    .into(),
            },
            Formula {
                name: "LSTM Hidden State".into(),
                latex: r"h_t = o_t \cdot \tanh(C_t)".into(),
                description: "The output gate controls which parts of the cell state \
                              are exposed as the hidden state."
                    .into(),
            },
            Formula {
                name: "GRU Update Gate".into(),
                latex: r"z_t = \sigma(W_z \cdot [h_{t-1}, x_t])".into(),
                description: "Combines LSTM's forget and input gates into a single gate \
                              controlling how much of the old state to keep vs. replace."
                    .into(),
            },
            Formula {
                name: "GRU Output".into(),
                latex: r"h_t = (1 - z_t) \cdot h_{t-1} + z_t \cdot \tilde{h}_t".into(),
                description: "Interpolation between old hidden state and candidate, \
                              controlled by the update gate."
                    .into(),
            },
            Formula {
                name: "Cross-Entropy Loss".into(),
                latex: r"\mathcal{L} = -\frac{1}{N}\sum_{i=1}^{N}\sum_{c=1}^{C} y_{i,c} \log(\hat{y}_{i,c})".into(),
                description: "Loss function for sequence classification: measures divergence \
                              between predicted probabilities and true labels."
                    .into(),
            },
        ],
        references: vec![
            Reference {
                title: "Learning Long-Term Dependencies with Gradient Descent is Difficult".into(),
                url: Some("https://ieeexplore.ieee.org/document/279181".into()),
                authors: Some("Yoshua Bengio, Patrice Simard, Paolo Frasconi".into()),
            },
            Reference {
                title: "Long Short-Term Memory".into(),
                url: Some("https://doi.org/10.1162/neco.1997.9.8.1735".into()),
                authors: Some("Sepp Hochreiter, Jürgen Schmidhuber".into()),
            },
            Reference {
                title: "Learning Phrase Representations using RNN Encoder-Decoder (GRU)".into(),
                url: Some("https://arxiv.org/abs/1406.1078".into()),
                authors: Some("Kyunghyun Cho, Bart van Merrienboer, et al.".into()),
            },
            Reference {
                title: "Empirical Evaluation of Gated Recurrent Neural Networks on Sequence Modeling".into(),
                url: Some("https://arxiv.org/abs/1412.3555".into()),
                authors: Some("Junyoung Chung, Caglar Gulcehre, et al.".into()),
            },
            Reference {
                title: "Deep Learning (Goodfellow, Bengio, Courville) -- Chapter 10: Sequence Modeling".into(),
                url: Some("https://www.deeplearningbook.org/".into()),
                authors: Some("Ian Goodfellow, Yoshua Bengio, Aaron Courville".into()),
            },
        ],
        training_tips: vec![
            "Use gradient clipping (max norm 1.0-5.0) to prevent exploding gradients during training".into(),
            "Prefer LSTM or GRU over vanilla RNNs for sequences longer than ~20 steps".into(),
            "Sort sequences by length and use mini-batching with padding for efficiency".into(),
            "Start with a small hidden size (64-128) and scale up if underfitting".into(),
            "Use bidirectional processing when the full sequence is available at inference time".into(),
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
    fn test_rnn_education_vanilla() {
        let edu = rnn_education(&RnnVariant::VanillaRnn);
        assert!(edu.title.contains("RNN"));
        assert!(!edu.summary.is_empty());
        assert!(!edu.theory.is_empty());
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.use_cases.is_empty());
        assert!(!edu.limitations.is_empty());
        assert!(!edu.key_formulas.is_empty());
        assert!(!edu.references.is_empty());
    }

    #[test]
    fn test_rnn_education_has_key_topics() {
        let edu = rnn_education(&RnnVariant::VanillaRnn);
        assert!(edu.theory.contains("Vanishing"));
        assert!(edu.theory.contains("Backpropagation Through Time"));
        assert!(edu.theory.contains("Bidirectional"));
        assert!(edu.theory.contains("Gradient clipping"));
    }

    #[test]
    fn test_rnn_education_lstm_variant() {
        let edu = rnn_education(&RnnVariant::Lstm);
        assert!(edu.title.contains("LSTM"));
        assert!(edu.theory.contains("Forget gate"));
        assert!(edu.theory.contains("Input gate"));
        assert!(edu.theory.contains("Output gate"));
        assert!(edu.theory.contains("cell state"));
    }

    #[test]
    fn test_rnn_education_gru_variant() {
        let edu = rnn_education(&RnnVariant::Gru);
        assert!(edu.title.contains("GRU"));
        assert!(edu.theory.contains("Update gate"));
        assert!(edu.theory.contains("Reset gate"));
        assert!(edu.theory.contains("Fewer parameters"));
    }

    #[test]
    fn test_rnn_education_formulas() {
        let edu = rnn_education(&RnnVariant::Lstm);
        assert!(edu.key_formulas.len() >= 6);
        let names: Vec<&str> = edu.key_formulas.iter().map(|f| f.name.as_str()).collect();
        assert!(names.contains(&"Vanilla RNN Update"));
        assert!(names.contains(&"LSTM Forget Gate"));
        assert!(names.contains(&"LSTM Cell State Update"));
        assert!(names.contains(&"GRU Update Gate"));
        assert!(names.contains(&"Cross-Entropy Loss"));
    }

    #[test]
    fn test_rnn_education_references() {
        let edu = rnn_education(&RnnVariant::VanillaRnn);
        assert!(edu.references.len() >= 4);
        let has_lstm = edu
            .references
            .iter()
            .any(|r| r.title.contains("Long Short-Term Memory"));
        assert!(has_lstm, "Should reference LSTM paper");
        let has_gru = edu.references.iter().any(|r| r.title.contains("GRU"));
        assert!(has_gru, "Should reference GRU paper");
    }
}
