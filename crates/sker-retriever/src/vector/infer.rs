//! Static word vector inference pipeline: normalize → tokenize → lookup → mean pooling → L2 norm.
use super::{tokenizer::VectorTokenizer, weights::EmbeddingWeights};
use sker_schema::RetrievalError;
use unicode_normalization::UnicodeNormalization;

/// Computes an L2-normalized dense embedding vector for the given text.
pub fn infer_vector(
    text: &str,
    tokenizer: &VectorTokenizer,
    weights: &EmbeddingWeights,
) -> Result<Vec<f32>, RetrievalError> {
    if weights.dim == 0 {
        return Err(RetrievalError::IndexCorrupt {
            detail: "vector dimension cannot be 0".into(),
        });
    }

    // 1. Unicode normalization (NFKC)
    let normalized: String = text.nfkc().collect();

    // 2. Tokenize
    let token_ids = tokenizer.tokenize(&normalized)?;
    if token_ids.is_empty() {
        return Ok(vec![0.0_f32; weights.dim]);
    }

    // 3. Lookup & Mean Pooling
    let mut accumulator = vec![0.0_f32; weights.dim];
    let mut valid_tokens = 0usize;

    for id in token_ids {
        if let Some(row) = weights.get_row(id as usize) {
            for (idx, val) in row.iter().enumerate() {
                accumulator[idx] += *val;
            }
            valid_tokens += 1;
        }
    }

    if valid_tokens == 0 {
        return Ok(vec![0.0_f32; weights.dim]);
    }

    let divisor = valid_tokens as f32;
    for val in &mut accumulator {
        *val /= divisor;
    }

    // 4. Pure Rust L2 normalization
    l2_normalize(&mut accumulator);

    Ok(accumulator)
}

/// In-place L2 normalization.
pub fn l2_normalize(vec: &mut [f32]) {
    let norm_sq: f32 = vec.iter().map(|x| x * x).sum();
    let norm = norm_sq.sqrt();
    if norm > 1e-12 {
        for x in vec.iter_mut() {
            *x /= norm;
        }
    }
}

/// Cosine similarity between two vectors. If both are L2-normalized, this is the dot product.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b.iter()).map(|(x, y)| x * y).sum();
    dot.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_TOKENIZER_JSON: &str = r#"{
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
          "apple": 1,
          "banana": 2
        },
        "unk_token": "[UNK]"
      }
    }"#;

    #[test]
    fn test_inference_pipeline_and_l2_norm() {
        let tokenizer = VectorTokenizer::from_json_str(TEST_TOKENIZER_JSON).unwrap();
        // 3 vocab items, dim 2
        // UNK = [0, 0], apple = [1.0, 0.0], banana = [0.0, 2.0]
        let weights = EmbeddingWeights::new(
            3,
            2,
            vec![
                0.0, 0.0, // UNK
                1.0, 0.0, // apple
                0.0, 2.0, // banana
            ],
        )
        .unwrap();

        let apple_vec = infer_vector("apple", &tokenizer, &weights).unwrap();
        assert_eq!(apple_vec.len(), 2);
        let apple_norm = (apple_vec[0] * apple_vec[0] + apple_vec[1] * apple_vec[1]).sqrt();
        assert!((apple_norm - 1.0).abs() < 1e-5);
        assert!((apple_vec[0] - 1.0).abs() < 1e-5);
        assert!(apple_vec[1].abs() < 1e-5);

        let fruit_vec = infer_vector("apple banana", &tokenizer, &weights).unwrap();
        let fruit_norm = (fruit_vec[0] * fruit_vec[0] + fruit_vec[1] * fruit_vec[1]).sqrt();
        assert!((fruit_norm - 1.0).abs() < 1e-5);

        // Cosine similarity
        let sim_self = cosine_similarity(&apple_vec, &apple_vec);
        assert!((sim_self - 1.0).abs() < 1e-5);

        let sim_partial = cosine_similarity(&apple_vec, &fruit_vec);
        assert!(sim_partial > 0.0 && sim_partial < 1.0);
    }

    #[test]
    fn test_empty_text_returns_zero_vector() {
        let tokenizer = VectorTokenizer::from_json_str(TEST_TOKENIZER_JSON).unwrap();
        let weights = EmbeddingWeights::new(3, 2, vec![0.0; 6]).unwrap();
        let vec = infer_vector("", &tokenizer, &weights).unwrap();
        assert_eq!(vec, vec![0.0, 0.0]);
    }
}
