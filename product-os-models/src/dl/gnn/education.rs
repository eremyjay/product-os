//! Educational content for Graph Neural Networks.
//!
//! Covers GCN and GAT message passing.

use crate::core::traits::{EducationContent, EducationStep, Formula, Reference};

/// Generate educational content for the GNN model kind.
pub fn gnn_education() -> EducationContent {
    EducationContent {
        title: "Graph Neural Networks (GCN & GAT)".into(),
        summary: "Neural networks that operate on graph-structured data by \
                  aggregating information from neighbouring nodes via message passing."
            .into(),
        theory: r#"## Graph Neural Networks

GNNs extend deep learning to graph-structured data. Each node has a feature vector,
and edges define relationships. The key idea is **message passing**: each node
aggregates information from its neighbours and updates its representation.

### Graph Convolutional Network (GCN)

GCN uses a normalised adjacency matrix to aggregate neighbour features:

$$\mathbf{H}^{(l+1)} = \sigma\left(\tilde{\mathbf{D}}^{-\frac{1}{2}} \tilde{\mathbf{A}} \tilde{\mathbf{D}}^{-\frac{1}{2}} \mathbf{H}^{(l)} \mathbf{W}^{(l)}\right)$$

where $\tilde{\mathbf{A}} = \mathbf{A} + \mathbf{I}$ (add self-loops) and $\tilde{\mathbf{D}}$ is the degree matrix.

### Graph Attention Network (GAT)

GAT learns attention weights for each edge:

$$\alpha_{ij} = \frac{\exp(\text{LeakyReLU}(\mathbf{a}^T [\mathbf{W}\mathbf{h}_i \| \mathbf{W}\mathbf{h}_j]))}{\sum_{k \in \mathcal{N}(i)} \exp(\text{LeakyReLU}(\mathbf{a}^T [\mathbf{W}\mathbf{h}_i \| \mathbf{W}\mathbf{h}_k]))}$$

$$\mathbf{h}_i^{(l+1)} = \sigma\left(\sum_{j \in \mathcal{N}(i)} \alpha_{ij} \mathbf{W}\mathbf{h}_j\right)$$
"#
        .into(),
        how_it_works: vec![
            EducationStep {
                title: "Message Passing".into(),
                description: "Each node sends its feature vector to neighbours and \
                              aggregates incoming messages to update its representation."
                    .into(),
                visualization_hint: Some("message_passing".into()),
            },
            EducationStep {
                title: "GCN: Symmetric Normalisation".into(),
                description: "The adjacency is normalised by degree to prevent \
                              high-degree nodes from dominating the aggregation."
                    .into(),
                visualization_hint: Some("gcn_aggregation".into()),
            },
            EducationStep {
                title: "GAT: Attention Weights".into(),
                description: "Attention learns which neighbours are most relevant \
                              for each node's update."
                    .into(),
                visualization_hint: Some("gat_attention".into()),
            },
            EducationStep {
                title: "Node Embeddings".into(),
                description: "The final layer produces a dense embedding per node \
                              for downstream tasks (classification, link prediction)."
                    .into(),
                visualization_hint: Some("embeddings".into()),
            },
        ],
        use_cases: vec![
            "Node classification (e.g., fraud detection in transaction graphs)".into(),
            "Link prediction (recommendation, knowledge graphs)".into(),
            "Graph classification (molecular property prediction)".into(),
            "Social network analysis".into(),
            "Knowledge graph completion".into(),
        ],
        limitations: vec![
            "Over-smoothing: deep GNNs can lose discriminative power".into(),
            "Scalability: full-batch training on large graphs is memory-intensive".into(),
            "Heterogeneous graphs need specialised architectures".into(),
            "Attention can be expensive for high-degree nodes".into(),
        ],
        key_formulas: vec![
            Formula {
                name: "GCN Aggregation".into(),
                latex: r"\mathbf{H}^{(l+1)} = \sigma(\hat{\mathbf{A}} \mathbf{H}^{(l)} \mathbf{W}^{(l)})".into(),
                description: "Symmetric normalised propagation with learnable weights.".into(),
            },
            Formula {
                name: "GAT Attention".into(),
                latex: r"\alpha_{ij} = \text{softmax}_j(e_{ij})".into(),
                description: "Attention coefficients over neighbours.".into(),
            },
            Formula {
                name: "Message Aggregation".into(),
                latex: r"\mathbf{h}_i' = \sum_{j \in \mathcal{N}(i)} \alpha_{ij} \mathbf{W}\mathbf{h}_j".into(),
                description: "Weighted sum of neighbour messages.".into(),
            },
        ],
        references: vec![
            Reference {
                title: "Semi-Supervised Classification with GCNs".into(),
                url: Some("https://arxiv.org/abs/1609.02907".into()),
                authors: Some("Kipf & Welling".into()),
            },
            Reference {
                title: "Graph Attention Networks".into(),
                url: Some("https://arxiv.org/abs/1710.10903".into()),
                authors: Some("Veličković et al.".into()),
            },
        ],
        training_tips: vec![
            "Normalise node features for stable training.".into(),
            "Use dropout to prevent overfitting on small graphs.".into(),
            "For GAT: start with few heads, increase if needed.".into(),
        ],
    }
}
