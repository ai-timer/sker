use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DEFAULT_MODEL_ID: &str = "potion-multilingual-128M";
pub const DEFAULT_MODEL_SHA256: &str =
    "df16d476c550339fbbf1f8e276368953543b304825291502235483bf726f377b";
pub const DEFAULT_MODEL_WEIGHTS_URL: &str =
    "https://huggingface.co/minishlab/potion-multilingual-128M/resolve/main/model.safetensors";
pub const DEFAULT_TOKENIZER_SHA256: &str =
    "f9546722d9174fd19130aa6b47e182e2b2041f6ad32e54f2fb6f710d137cf5cc";
pub const DEFAULT_TOKENIZER_URL: &str =
    "https://huggingface.co/minishlab/potion-multilingual-128M/resolve/main/tokenizer.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RetrievalMode {
    Lexical,
    Hybrid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecallTrack {
    Lexical,
    Semantic,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelStatus {
    NotDownloaded,
    Ready,
    Corrupt,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelManifest {
    pub model_id: String,
    pub sha256: String,
    pub weights_url: String,
    pub tokenizer_url: String,
    pub dim: usize,
    pub weights_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VectorModelArtifact {
    pub model_id: String,
    pub sha256: String,
    pub weights_bytes: u64,
    pub dim: u16,
    pub path: PathBuf,
}
