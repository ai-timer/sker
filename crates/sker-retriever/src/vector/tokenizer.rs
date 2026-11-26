//! Pure Rust tokenizer wrapper using tokenizers 0.23 with fancy-regex.
use sker_schema::RetrievalError;
use std::path::Path;
use tokenizers::Tokenizer;

/// Wrapper around `tokenizers::Tokenizer` ensuring pure Rust tokenizer operations.
#[derive(Clone)]
pub struct VectorTokenizer {
    inner: Tokenizer,
}

impl VectorTokenizer {
    /// Load from a tokenizer.json file.
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, RetrievalError> {
        let inner = Tokenizer::from_file(path).map_err(|e| RetrievalError::IndexCorrupt {
            detail: format!("failed to load tokenizer from file: {e}"),
        })?;
        Ok(Self { inner })
    }

    /// Load from raw tokenizer.json bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, RetrievalError> {
        let inner = Tokenizer::from_bytes(bytes).map_err(|e| RetrievalError::IndexCorrupt {
            detail: format!("failed to load tokenizer from bytes: {e}"),
        })?;
        Ok(Self { inner })
    }

    /// Load from JSON string.
    pub fn from_json_str(json: &str) -> Result<Self, RetrievalError> {
        Self::from_bytes(json.as_bytes())
    }

    /// Tokenize text and return token IDs.
    pub fn tokenize(&self, text: &str) -> Result<Vec<u32>, RetrievalError> {
        let encoding =
            self.inner
                .encode(text, false)
                .map_err(|e| RetrievalError::IndexCorrupt {
                    detail: format!("tokenization failed: {e}"),
                })?;
        Ok(encoding.get_ids().to_vec())
    }

    pub fn inner(&self) -> &Tokenizer {
        &self.inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINIMAL_TOKENIZER_JSON: &str = r#"{
      "version": "1.0",
      "truncation": null,
      "padding": null,
      "added_tokens": [],
      "normalizer": null,
      "pre_tokenizer": {
        "type": "Whitespace"
      },
      "post_processor": null,
      "decoder": null,
      "model": {
        "type": "WordLevel",
        "vocab": {
          "[UNK]": 0,
          "hello": 1,
          "world": 2
        },
        "unk_token": "[UNK]"
      }
    }"#;

    #[test]
    fn test_pure_rust_tokenizer_load_and_encode() {
        let tokenizer = VectorTokenizer::from_json_str(MINIMAL_TOKENIZER_JSON).unwrap();
        let ids = tokenizer.tokenize("hello world").unwrap();
        assert_eq!(ids, vec![1, 2]);

        let unknown_ids = tokenizer.tokenize("hello rust").unwrap();
        assert_eq!(unknown_ids, vec![1, 0]);
    }

    #[test]
    fn test_corrupt_tokenizer_json_rejected() {
        assert!(VectorTokenizer::from_json_str("{invalid json}").is_err());
    }
}
