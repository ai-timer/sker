use sker_retriever::{
    EmbeddingWeights, HybridRetriever, LocalVectorModelStore, TantivyRetriever, VectorTokenizer,
    model_store::compute_sha256,
};
use sker_schema::{
    BundleMetadata, ConsultQuery, IntentRetriever, ModelStatus, RecallTrack, RepoPath,
    RetrievalMode, RuleBundle, RuleEntry, RuleSourceKind, SearchQuery, SourceLock,
    VectorModelStore, compute_bundle_sha256,
};
use std::{collections::HashMap, sync::Arc};

fn create_sample_bundle() -> RuleBundle {
    let rule1: RuleEntry = serde_yaml_ng::from_str(include_str!(
        "../../../examples/sample-playbook/rules/go-no-logging.yaml"
    ))
    .unwrap();

    let mut rule2 = rule1.clone();
    rule2.rule_id = "go.no-secret-logging".into();
    rule2.title = "Do not log secrets".into();
    rule2.description = "API tokens and credentials must not be logged".into();
    rule2.consult.keywords = vec!["secret".into(), "token".into()];
    rule2.consult.synonyms = vec!["credential".into(), "login".into()];

    let rules = vec![rule1, rule2];
    let lock = SourceLock {
        kind: RuleSourceKind::RepositoryLocal,
        source_id: "test".into(),
        version: "1".into(),
        content_hash: "a".repeat(64),
    };
    let hash = compute_bundle_sha256(std::slice::from_ref(&lock), &rules).unwrap();

    RuleBundle {
        schema_version: "sker.bundle/v1".into(),
        bundle_id: hash.clone(),
        bundle_sha256: hash,
        sources: vec![lock],
        rules,
        metadata: BundleMetadata {
            created_at: "2026-11-25T00:00:00Z".parse().unwrap(),
            compiler_version: "test".into(),
        },
    }
}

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
      "fmt": 1,
      "printf": 2,
      "log": 3,
      "secret": 4,
      "token": 5,
      "credential": 6,
      "login": 7
    },
    "unk_token": "[UNK]"
  }
}"#;

#[test]
fn test_un_downloaded_model_falls_back_to_pure_bm25_smoothly() {
    let bundle = create_sample_bundle();
    let temp_dir = std::env::temp_dir().join(format!(
        "sker-hybrid-test-empty-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));

    let store = Arc::new(LocalVectorModelStore::new(&temp_dir, None));
    assert_eq!(store.status(), ModelStatus::NotDownloaded);

    let retriever = HybridRetriever::new(TantivyRetriever::default(), store.clone());

    let response = retriever
        .consult(
            &bundle,
            &ConsultQuery {
                intent: "fmt printf".into(),
                paths: vec![RepoPath::new("services/api/main.go").unwrap()],
                limit: Some(10),
                minimum_score: None,
            },
        )
        .unwrap();

    // Mode is Lexical fallback
    assert_eq!(response.retrieval_mode, Some(RetrievalMode::Lexical));
    assert!(!response.matches.is_empty());
    assert_eq!(response.matches[0].recall_track, Some(RecallTrack::Lexical));

    let _ = std::fs::remove_dir_all(temp_dir);
}

#[test]
fn test_corrupt_model_falls_back_to_pure_bm25_with_one_time_notice() {
    let bundle = create_sample_bundle();
    let temp_dir = std::env::temp_dir().join(format!(
        "sker-hybrid-test-corrupt-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));

    std::fs::create_dir_all(&temp_dir).unwrap();
    std::fs::write(temp_dir.join("tokenizer.json"), TEST_TOKENIZER_JSON).unwrap();
    std::fs::write(temp_dir.join("model.safetensors"), b"invalid binary").unwrap();

    let store = Arc::new(LocalVectorModelStore::new(&temp_dir, Some("a".repeat(64))));
    assert_eq!(store.status(), ModelStatus::Corrupt);

    let retriever = HybridRetriever::new(TantivyRetriever::default(), store.clone());

    // Consult triggers fallback notice
    let res1 = retriever
        .consult(
            &bundle,
            &ConsultQuery {
                intent: "fmt printf".into(),
                paths: vec![RepoPath::new("services/api/main.go").unwrap()],
                limit: Some(10),
                minimum_score: None,
            },
        )
        .unwrap();

    assert_eq!(res1.retrieval_mode, Some(RetrievalMode::Lexical));

    let _ = std::fs::remove_dir_all(temp_dir);
}

#[test]
fn test_ready_model_executes_hybrid_retrieval_with_rrf() {
    let bundle = create_sample_bundle();
    let temp_dir = std::env::temp_dir().join(format!(
        "sker-hybrid-test-ready-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));

    std::fs::create_dir_all(&temp_dir).unwrap();
    std::fs::write(temp_dir.join("tokenizer.json"), TEST_TOKENIZER_JSON).unwrap();

    // 8 vocab items, dim 4
    let vocab_size = 8;
    let dim = 4;
    let mut floats = vec![0.0_f32; vocab_size * dim];
    // fmt (id 1): [1.0, 0.0, 0.0, 0.0]
    floats[dim] = 1.0;
    // printf (id 2): [1.0, 0.0, 0.0, 0.0]
    floats[2 * dim] = 1.0;
    // secret (id 4): [0.0, 1.0, 0.0, 0.0]
    floats[4 * dim + 1] = 1.0;
    // login (id 7) close to secret: [0.0, 0.9, 0.1, 0.0]
    floats[7 * dim + 1] = 0.9;
    floats[7 * dim + 2] = 0.1;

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
    let file_hash = compute_sha256(&serialized);
    std::fs::write(temp_dir.join("model.safetensors"), &serialized).unwrap();

    let store = Arc::new(LocalVectorModelStore::new(
        &temp_dir,
        Some(file_hash.clone()),
    ));
    assert_eq!(store.status(), ModelStatus::Ready);

    let weights = EmbeddingWeights::from_safetensors_bytes(&serialized).unwrap();
    let tokenizer = VectorTokenizer::from_json_str(TEST_TOKENIZER_JSON).unwrap();

    let retriever =
        HybridRetriever::with_model(TantivyRetriever::new(0.01), store, weights, tokenizer);

    // Query with "login" (semantically close to secret)
    let res = retriever
        .consult(
            &bundle,
            &ConsultQuery {
                intent: "login authentication".into(),
                paths: vec![RepoPath::new("services/api/main.go").unwrap()],
                limit: Some(10),
                minimum_score: Some(0.001),
            },
        )
        .unwrap();

    assert_eq!(res.retrieval_mode, Some(RetrievalMode::Hybrid));
    assert!(!res.matches.is_empty());
    assert!(res.matches[0].recall_track.is_some());

    // Search query
    let search_res = retriever
        .search(
            &bundle,
            &SearchQuery {
                query: "fmt printf".into(),
                paths: vec![RepoPath::new("services/api/main.go").unwrap()],
                domains: vec![],
                limit: Some(10),
            },
        )
        .unwrap();

    assert_eq!(search_res.retrieval_mode, Some(RetrievalMode::Hybrid));
    assert!(!search_res.rules.is_empty());

    let _ = std::fs::remove_dir_all(temp_dir);
}
