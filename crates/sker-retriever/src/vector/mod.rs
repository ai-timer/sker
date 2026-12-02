//! Vector embedding loading, tokenization and inference modules.
pub mod infer;
pub mod tokenizer;
pub mod weights;

pub use infer::{cosine_similarity, infer_vector, l2_normalize};
pub use tokenizer::VectorTokenizer;
pub use weights::EmbeddingWeights;
