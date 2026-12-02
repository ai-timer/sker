//! Safe tensor loading and aligned F32 static word vector matrix access.
use safetensors::SafeTensors;
use sker_schema::RetrievalError;

/// In-memory representation of an aligned static word vector matrix.
#[derive(Debug, Clone)]
pub struct EmbeddingWeights {
    pub vocab_size: usize,
    pub dim: usize,
    data: Vec<f32>,
}

impl EmbeddingWeights {
    pub fn new(vocab_size: usize, dim: usize, data: Vec<f32>) -> Result<Self, RetrievalError> {
        if data.len() != vocab_size * dim {
            return Err(RetrievalError::IndexCorrupt {
                detail: format!(
                    "data length {} does not match vocab_size {} * dim {}",
                    data.len(),
                    vocab_size,
                    dim
                ),
            });
        }
        Ok(Self {
            vocab_size,
            dim,
            data,
        })
    }

    /// Load F32 embedding tensor from safetensors byte slice.
    pub fn from_safetensors_bytes(bytes: &[u8]) -> Result<Self, RetrievalError> {
        let tensors =
            SafeTensors::deserialize(bytes).map_err(|e| RetrievalError::IndexCorrupt {
                detail: format!("failed to parse safetensors: {e}"),
            })?;

        // Locate embedding tensor (support "embeddings", "model.embeddings", or first tensor)
        let tensor_view = if let Ok(t) = tensors.tensor("embeddings") {
            t
        } else if let Ok(t) = tensors.tensor("model.embeddings") {
            t
        } else {
            let names = tensors.names();
            if let Some(first_name) = names.first() {
                tensors
                    .tensor(first_name)
                    .map_err(|e| RetrievalError::IndexCorrupt {
                        detail: format!("failed to read tensor {first_name}: {e}"),
                    })?
            } else {
                return Err(RetrievalError::IndexCorrupt {
                    detail: "no tensors found in safetensors buffer".into(),
                });
            }
        };

        if tensor_view.dtype() != safetensors::Dtype::F32 {
            return Err(RetrievalError::IndexCorrupt {
                detail: format!(
                    "expected F32 dtype for embeddings, found {:?}",
                    tensor_view.dtype()
                ),
            });
        }

        let shape = tensor_view.shape();
        if shape.len() != 2 {
            return Err(RetrievalError::IndexCorrupt {
                detail: format!("expected 2D tensor [vocab_size, dim], found shape {shape:?}"),
            });
        }
        let vocab_size = shape[0];
        let dim = shape[1];

        let raw_data = tensor_view.data();
        if raw_data.len() != vocab_size * dim * 4 {
            return Err(RetrievalError::IndexCorrupt {
                detail: format!(
                    "byte buffer length {} does not match expected size {}",
                    raw_data.len(),
                    vocab_size * dim * 4
                ),
            });
        }

        // Memory-aligned F32 conversion
        let mut floats = Vec::with_capacity(vocab_size * dim);
        for chunk in raw_data.as_chunks::<4>().0 {
            floats.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }

        Ok(Self {
            vocab_size,
            dim,
            data: floats,
        })
    }

    /// Retrieve word vector slice for a token ID.
    pub fn get_row(&self, token_id: usize) -> Option<&[f32]> {
        if token_id < self.vocab_size {
            let start = token_id * self.dim;
            let end = start + self.dim;
            Some(&self.data[start..end])
        } else {
            None
        }
    }

    pub fn data(&self) -> &[f32] {
        &self.data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn test_aligned_weights_loading_and_row_access() {
        // Construct a small 3x2 matrix
        let vocab_size = 3;
        let dim = 2;
        let floats = vec![1.0_f32, 2.0_f32, 3.0_f32, 4.0_f32, 5.0_f32, 6.0_f32];
        let mut byte_data = Vec::with_capacity(floats.len() * 4);
        for f in &floats {
            byte_data.extend_from_slice(&f.to_le_bytes());
        }

        let mut data_map = HashMap::new();
        data_map.insert(
            "embeddings".to_string(),
            safetensors::tensor::TensorView::new(
                safetensors::Dtype::F32,
                vec![vocab_size, dim],
                &byte_data,
            )
            .unwrap(),
        );

        let serialized = safetensors::serialize(&data_map, None).unwrap();
        let loaded = EmbeddingWeights::from_safetensors_bytes(&serialized).unwrap();

        assert_eq!(loaded.vocab_size, 3);
        assert_eq!(loaded.dim, 2);
        assert_eq!(loaded.get_row(0), Some([1.0_f32, 2.0_f32].as_slice()));
        assert_eq!(loaded.get_row(1), Some([3.0_f32, 4.0_f32].as_slice()));
        assert_eq!(loaded.get_row(2), Some([5.0_f32, 6.0_f32].as_slice()));
        assert_eq!(loaded.get_row(3), None);
    }

    #[test]
    fn test_corrupt_safetensors_bytes_rejected() {
        let corrupt = b"not a safetensors buffer";
        assert!(EmbeddingWeights::from_safetensors_bytes(corrupt).is_err());
    }
}
