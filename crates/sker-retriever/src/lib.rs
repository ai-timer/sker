//! Offline BM25 and hybrid vector retrieval over an immutable rule bundle.
pub mod hybrid;
pub mod model_store;
pub mod vector;

use globset::{Glob, GlobSet, GlobSetBuilder};
pub use hybrid::reciprocal_rank_fusion;
pub use model_store::LocalVectorModelStore;
pub use sker_schema::IntentRetriever;
use sker_schema::{
    ConsultQuery, ConsultResponse, ConsultResultStatus, HashDigest, ModelStatus, RecallTrack,
    RepoPath, RetrievalError, RetrievalMode, RuleBundle, RuleEntry, RuleId, RuleMatch, SearchQuery,
    SearchResponse, SearchStatus, VectorModelStore, compute_bundle_sha256,
};
use std::sync::{Arc, Mutex};
use tantivy::{
    Index, TantivyDocument,
    collector::TopDocs,
    doc,
    query::QueryParser,
    schema::{STORED, Schema, TEXT, Value as TantivyValue},
    tokenizer::{Token, TokenStream, Tokenizer},
};
pub use vector::{EmbeddingWeights, VectorTokenizer, cosine_similarity, infer_vector};

#[derive(Clone, Default)]
pub struct CjkWordsTokenizer;

pub struct CjkWordsTokenStream {
    tokens: Vec<Token>,
    index: usize,
}

impl TokenStream for CjkWordsTokenStream {
    fn advance(&mut self) -> bool {
        if self.index < self.tokens.len() {
            self.index += 1;
            true
        } else {
            false
        }
    }
    fn token(&self) -> &Token {
        &self.tokens[self.index - 1]
    }
    fn token_mut(&mut self) -> &mut Token {
        &mut self.tokens[self.index - 1]
    }
}

impl Tokenizer for CjkWordsTokenizer {
    type TokenStream<'a> = CjkWordsTokenStream;
    fn token_stream<'a>(&'a mut self, text: &'a str) -> Self::TokenStream<'a> {
        let mut tokens = Vec::new();
        let mut pos = 0;
        let mut word_buf = String::new();
        let mut word_start = 0;
        let mut cjk_chars: Vec<(char, usize, usize)> = Vec::new();

        let flush_word = |word_buf: &mut String,
                          word_start: usize,
                          pos: &mut usize,
                          tokens: &mut Vec<Token>,
                          byte_end: usize| {
            if !word_buf.is_empty() {
                tokens.push(Token {
                    offset_from: word_start,
                    offset_to: byte_end,
                    position: *pos,
                    text: word_buf.to_lowercase(),
                    position_length: 1,
                });
                *pos += 1;
                word_buf.clear();
            }
        };

        let flush_cjk = |cjk_chars: &mut Vec<(char, usize, usize)>,
                         pos: &mut usize,
                         tokens: &mut Vec<Token>| {
            if cjk_chars.is_empty() {
                return;
            }
            // 1. Unigrams
            for (ch, start, end) in cjk_chars.iter() {
                tokens.push(Token {
                    offset_from: *start,
                    offset_to: *end,
                    position: *pos,
                    text: ch.to_string(),
                    position_length: 1,
                });
                *pos += 1;
            }
            // 2. Bigrams
            for i in 0..cjk_chars.len().saturating_sub(1) {
                let (_, start, _) = cjk_chars[i];
                let (_, _, end) = cjk_chars[i + 1];
                let mut bigram = String::new();
                bigram.push(cjk_chars[i].0);
                bigram.push(cjk_chars[i + 1].0);
                tokens.push(Token {
                    offset_from: start,
                    offset_to: end,
                    position: *pos,
                    text: bigram,
                    position_length: 1,
                });
                *pos += 1;
            }
            cjk_chars.clear();
        };

        let mut byte_offset = 0;
        for ch in text.chars() {
            let ch_len = ch.len_utf8();
            let next_offset = byte_offset + ch_len;

            if is_cjk(ch) {
                flush_word(
                    &mut word_buf,
                    word_start,
                    &mut pos,
                    &mut tokens,
                    byte_offset,
                );
                cjk_chars.push((ch, byte_offset, next_offset));
            } else if ch.is_alphanumeric() || ch == '_' || ch == '-' {
                flush_cjk(&mut cjk_chars, &mut pos, &mut tokens);
                if word_buf.is_empty() {
                    word_start = byte_offset;
                }
                word_buf.push(ch);
            } else {
                flush_word(
                    &mut word_buf,
                    word_start,
                    &mut pos,
                    &mut tokens,
                    byte_offset,
                );
                flush_cjk(&mut cjk_chars, &mut pos, &mut tokens);
            }
            byte_offset = next_offset;
        }
        flush_word(
            &mut word_buf,
            word_start,
            &mut pos,
            &mut tokens,
            byte_offset,
        );
        flush_cjk(&mut cjk_chars, &mut pos, &mut tokens);

        CjkWordsTokenStream { tokens, index: 0 }
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c,
        '\u{4e00}'..='\u{9fff}' |
        '\u{3400}'..='\u{4dbf}' |
        '\u{20000}'..='\u{2a6df}' |
        '\u{f900}'..='\u{faff}'
    )
}

fn normalize_path(p: &str) -> String {
    let owned = p.trim().replace('\\', "/");
    let mut s = owned.as_str();
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped;
    }
    while let Some(stripped) = s.strip_prefix('/') {
        s = stripped;
    }
    s.to_string()
}

pub struct TantivyRetriever {
    pub minimum_score: f64,
}

impl Default for TantivyRetriever {
    fn default() -> Self {
        Self {
            minimum_score: 0.08,
        }
    }
}

impl TantivyRetriever {
    pub fn new(minimum_score: f64) -> Self {
        Self {
            minimum_score: minimum_score.clamp(0.0, 1.0),
        }
    }

    pub fn ranked_search(
        &self,
        bundle: &RuleBundle,
        query: &str,
        paths: &[RepoPath],
        domains: &[String],
        limit: usize,
    ) -> Result<Vec<RuleMatch>, RetrievalError> {
        if query.trim().is_empty() {
            return Err(RetrievalError::InvalidQuery {
                detail: "query must not be empty".into(),
            });
        }
        sker_schema::validate_query_paths(paths)?;
        self.retrieve(bundle, query, paths, domains, limit)
            .map(|hits| {
                hits.into_iter()
                    .map(|(index, score)| as_match(&bundle.rules[index], score))
                    .collect()
            })
    }

    pub fn retrieve(
        &self,
        bundle: &RuleBundle,
        query: &str,
        paths: &[RepoPath],
        domains: &[String],
        limit: usize,
    ) -> Result<Vec<(usize, f64)>, RetrievalError> {
        let mut builder = Schema::builder();
        let id = builder.add_u64_field("id", STORED);
        let text_options = tantivy::schema::TextOptions::default()
            .set_indexing_options(
                tantivy::schema::TextFieldIndexing::default()
                    .set_tokenizer("cjk_words")
                    .set_index_option(tantivy::schema::IndexRecordOption::WithFreqsAndPositions),
            )
            .set_stored();
        let text = builder.add_text_field("text", text_options);
        let domain = builder.add_text_field("domain", TEXT | STORED);
        let path = builder.add_text_field("path", TEXT | STORED);
        let schema = builder.build();
        let index = Index::create_in_ram(schema);
        index.tokenizers().register("cjk_words", CjkWordsTokenizer);

        let mut writer =
            index
                .writer(15_000_000)
                .map_err(|e| RetrievalError::IndexUnavailable {
                    detail: e.to_string(),
                })?;
        for (i, rule) in bundle.rules.iter().enumerate() {
            let expanded = format!(
                "{} {} {} {} {} {}",
                rule.title,
                rule.description,
                rule.domain,
                rule.consult.keywords.join(" "),
                rule.consult.synonyms.join(" "),
                rule.tags.join(" ")
            );
            for scope in &rule.scope.include_paths {
                writer
                    .add_document(doc!(id=>i as u64, text=>expanded.clone(), domain=>rule.domain.clone(), path=>scope.clone()))
                    .map_err(|e| RetrievalError::IndexUnavailable { detail: e.to_string() })?;
            }
        }
        writer
            .commit()
            .map_err(|e| RetrievalError::IndexUnavailable {
                detail: e.to_string(),
            })?;
        let reader = index
            .reader()
            .map_err(|e| RetrievalError::IndexUnavailable {
                detail: e.to_string(),
            })?;
        let searcher = reader.searcher();
        let parser = QueryParser::for_index(&index, vec![text]);
        let parsed = match parser.parse_query(query) {
            Ok(q) => q,
            Err(_) => {
                let safe_query: String = query
                    .chars()
                    .map(|c| {
                        if c.is_alphanumeric() || is_cjk(c) || c.is_whitespace() {
                            c
                        } else {
                            ' '
                        }
                    })
                    .collect();
                parser
                    .parse_query(safe_query.trim())
                    .map_err(|e| RetrievalError::InvalidQuery {
                        detail: e.to_string(),
                    })?
            }
        };
        let hits = searcher
            .search(
                &parsed,
                &TopDocs::with_limit(bundle.rules.len().saturating_mul(8).max(1)).order_by_score(),
            )
            .map_err(|e| RetrievalError::IndexCorrupt {
                detail: e.to_string(),
            })?;
        let normalized_paths: Vec<String> =
            paths.iter().map(|p| normalize_path(p.as_str())).collect();
        let mut ranked = std::collections::BTreeMap::<usize, f64>::new();
        for (score, address) in hits {
            let doc: TantivyDocument =
                searcher
                    .doc(address)
                    .map_err(|e| RetrievalError::IndexCorrupt {
                        detail: e.to_string(),
                    })?;
            let Some(value) = doc.get_first(id).and_then(|v| v.as_u64()) else {
                continue;
            };
            let idx = value as usize;
            let Some(rule) = bundle.rules.get(idx) else {
                continue;
            };
            if !domains.is_empty() && !domains.iter().any(|d| d == &rule.domain) {
                continue;
            }
            let scopes = compile_paths(&rule.scope.include_paths)?;
            if !normalized_paths.is_empty()
                && !normalized_paths.iter().any(|p| {
                    scopes
                        .iter()
                        .any(|glob| glob.is_match(p) || glob.is_match(format!("./{p}")))
                })
            {
                continue;
            }
            ranked
                .entry(idx)
                .and_modify(|old| *old = old.max(score as f64))
                .or_insert(score as f64);
        }
        let mut output: Vec<_> = ranked.into_iter().collect();
        let best = output
            .iter()
            .map(|(_, score)| *score)
            .fold(0.0_f64, f64::max);
        if best > 0.0 {
            for (_, score) in &mut output {
                *score = (*score / best * 0.95).clamp(0.0, 0.95);
            }
        }
        output.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| bundle.rules[a.0].rule_id.cmp(&bundle.rules[b.0].rule_id))
        });
        output.truncate(limit.clamp(1, 100));
        Ok(output)
    }
}

fn compile_paths(paths: &[String]) -> Result<Vec<GlobSet>, RetrievalError> {
    paths
        .iter()
        .map(|pattern| {
            let normalized = normalize_path(pattern);
            let mut b = GlobSetBuilder::new();
            let glob = Glob::new(&normalized).map_err(|e| RetrievalError::InvalidQuery {
                detail: e.to_string(),
            })?;
            b.add(glob);
            if let Some(stripped) = normalized.strip_prefix("**/")
                && let Ok(fallback_glob) = Glob::new(stripped)
            {
                b.add(fallback_glob);
            }
            b.build().map_err(|e| RetrievalError::InvalidQuery {
                detail: e.to_string(),
            })
        })
        .collect()
}

fn as_match(rule: &RuleEntry, score: f64) -> RuleMatch {
    RuleMatch {
        rule_id: RuleId::new(rule.rule_id.clone())
            .expect("rule identity must satisfy RuleEntry validation"),
        title: rule.title.clone(),
        domain: rule.domain.clone(),
        severity: rule.severity,
        track: rule.track,
        paths: rule
            .scope
            .include_paths
            .iter()
            .map(|path| RepoPath::new(path).expect("rule scope must contain repository paths"))
            .collect(),
        summary: rule.description.clone(),
        score,
        recall_track: Some(RecallTrack::Lexical),
    }
}

fn checksum(bundle: &RuleBundle) -> String {
    compute_bundle_sha256(&bundle.sources, &bundle.rules)
        .unwrap_or_else(|_| bundle.bundle_sha256.clone())
}

fn bundle_digest(bundle: &RuleBundle) -> HashDigest {
    HashDigest::new(checksum(bundle)).expect("computed bundle SHA-256 must be valid")
}

impl IntentRetriever for TantivyRetriever {
    fn consult(
        &self,
        bundle: &RuleBundle,
        query: &ConsultQuery,
    ) -> Result<ConsultResponse, RetrievalError> {
        if query.intent.trim().is_empty() || query.paths.is_empty() {
            return Err(RetrievalError::InvalidQuery {
                detail: "intent and at least one path are required".into(),
            });
        }
        sker_schema::validate_query_paths(&query.paths)?;
        let ranked = self.retrieve(
            bundle,
            &query.intent,
            &query.paths,
            &[],
            query.limit.unwrap_or(10),
        )?;
        let threshold = query
            .minimum_score
            .unwrap_or(self.minimum_score)
            .clamp(0.0, 1.0);
        let matches: Vec<_> = ranked
            .into_iter()
            .filter(|(_, score)| *score >= threshold)
            .map(|(i, score)| as_match(&bundle.rules[i], score))
            .collect();
        Ok(ConsultResponse {
            status: if matches.is_empty() {
                ConsultResultStatus::NoMatch
            } else {
                ConsultResultStatus::Matched
            },
            matches,
            bundle_sha256: bundle_digest(bundle),
            trace: None,
            retrieval_mode: Some(RetrievalMode::Lexical),
        })
    }

    fn search(
        &self,
        bundle: &RuleBundle,
        query: &SearchQuery,
    ) -> Result<SearchResponse, RetrievalError> {
        if query.query.trim().is_empty() {
            return Err(RetrievalError::InvalidQuery {
                detail: "query must not be empty".into(),
            });
        }
        sker_schema::validate_query_paths(&query.paths)?;
        let ranked = self.ranked_search(
            bundle,
            &query.query,
            &query.paths,
            &query.domains,
            query.limit.unwrap_or(20),
        )?;
        let rules: Vec<_> = ranked
            .into_iter()
            .filter_map(|matched| {
                bundle
                    .rules
                    .iter()
                    .find(|rule| matched.rule_id.as_str() == rule.rule_id)
                    .cloned()
            })
            .collect();
        Ok(SearchResponse {
            status: if rules.is_empty() {
                SearchStatus::NoMatch
            } else {
                SearchStatus::Matched
            },
            rules,
            bundle_sha256: bundle_digest(bundle),
            retrieval_mode: Some(RetrievalMode::Lexical),
        })
    }
}

// ---------------------------------------------------------------------------
// HybridRetriever: BM25 Lexical + Static Vector Dense Retrieval
// ---------------------------------------------------------------------------

struct LoadedVectorModel {
    weights: EmbeddingWeights,
    tokenizer: VectorTokenizer,
}

pub struct HybridRetriever {
    pub lexical: TantivyRetriever,
    pub store: Arc<LocalVectorModelStore>,
    loaded: Mutex<Option<Arc<LoadedVectorModel>>>,
}

impl HybridRetriever {
    pub fn new(lexical: TantivyRetriever, store: Arc<LocalVectorModelStore>) -> Self {
        Self {
            lexical,
            store,
            loaded: Mutex::new(None),
        }
    }

    pub fn with_model(
        lexical: TantivyRetriever,
        store: Arc<LocalVectorModelStore>,
        weights: EmbeddingWeights,
        tokenizer: VectorTokenizer,
    ) -> Self {
        Self {
            lexical,
            store,
            loaded: Mutex::new(Some(Arc::new(LoadedVectorModel { weights, tokenizer }))),
        }
    }

    fn get_or_load_model(&self) -> Result<Option<Arc<LoadedVectorModel>>, RetrievalError> {
        let mut guard = self
            .loaded
            .lock()
            .map_err(|e| RetrievalError::IndexUnavailable {
                detail: format!("model cache lock poisoned: {e}"),
            })?;
        if guard.is_some() {
            return Ok(guard.clone());
        }

        match self.store.status() {
            ModelStatus::NotDownloaded | ModelStatus::Corrupt => return Ok(None),
            ModelStatus::Ready => {}
        }

        let weights_path = self.store.weights_path();
        let tokenizer_path = self.store.tokenizer_path();

        let weights_bytes =
            std::fs::read(&weights_path).map_err(|e| RetrievalError::IndexUnavailable {
                detail: format!("reading model weights {}: {e}", weights_path.display()),
            })?;
        let weights = EmbeddingWeights::from_safetensors_bytes(&weights_bytes).map_err(|e| {
            RetrievalError::IndexCorrupt {
                detail: format!("parsing model weights {}: {e}", weights_path.display()),
            }
        })?;
        let tokenizer = VectorTokenizer::from_file(&tokenizer_path).map_err(|e| {
            RetrievalError::IndexCorrupt {
                detail: format!("loading tokenizer {}: {e}", tokenizer_path.display()),
            }
        })?;

        let loaded = Arc::new(LoadedVectorModel { weights, tokenizer });
        *guard = Some(loaded.clone());
        Ok(Some(loaded))
    }

    fn retrieve_semantic(
        &self,
        bundle: &RuleBundle,
        query_text: &str,
        paths: &[RepoPath],
        domains: &[String],
        model: &LoadedVectorModel,
    ) -> Vec<(usize, f64)> {
        let Ok(query_vec) = infer_vector(query_text, &model.tokenizer, &model.weights) else {
            return Vec::new();
        };

        let normalized_paths: Vec<String> =
            paths.iter().map(|p| normalize_path(p.as_str())).collect();

        let mut scored = Vec::new();
        for (idx, rule) in bundle.rules.iter().enumerate() {
            if !domains.is_empty() && !domains.iter().any(|d| d == &rule.domain) {
                continue;
            }
            if !normalized_paths.is_empty() {
                let Ok(scopes) = compile_paths(&rule.scope.include_paths) else {
                    continue;
                };
                if !normalized_paths.iter().any(|p| {
                    scopes
                        .iter()
                        .any(|glob| glob.is_match(p) || glob.is_match(format!("./{p}")))
                }) {
                    continue;
                }
            }

            let rule_text = format!(
                "{} {} {} {} {} {}",
                rule.title,
                rule.description,
                rule.domain,
                rule.consult.keywords.join(" "),
                rule.consult.synonyms.join(" "),
                rule.tags.join(" ")
            );
            if let Ok(rule_vec) = infer_vector(&rule_text, &model.tokenizer, &model.weights) {
                let sim = cosine_similarity(&query_vec, &rule_vec) as f64;
                if sim > 0.01 {
                    scored.push((idx, sim));
                }
            }
        }

        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        scored
    }
}

impl IntentRetriever for HybridRetriever {
    fn consult(
        &self,
        bundle: &RuleBundle,
        query: &ConsultQuery,
    ) -> Result<ConsultResponse, RetrievalError> {
        let Some(model) = self.get_or_load_model()? else {
            // Model not ready: log one-time notice and gracefully fall back to lexical
            self.store.maybe_warn_fallback();
            return self.lexical.consult(bundle, query);
        };

        if query.intent.trim().is_empty() || query.paths.is_empty() {
            return Err(RetrievalError::InvalidQuery {
                detail: "intent and at least one path are required".into(),
            });
        }
        sker_schema::validate_query_paths(&query.paths)?;

        let limit = query.limit.unwrap_or(10);
        let lexical_hits =
            self.lexical
                .retrieve(bundle, &query.intent, &query.paths, &[], limit)?;
        let semantic_hits =
            self.retrieve_semantic(bundle, &query.intent, &query.paths, &[], &model);

        let matches = reciprocal_rank_fusion(
            &lexical_hits,
            &semantic_hits,
            bundle,
            limit,
            hybrid::DEFAULT_RRF_K,
        );

        let threshold = query
            .minimum_score
            .unwrap_or(self.lexical.minimum_score)
            .clamp(0.0, 1.0);

        let filtered_matches: Vec<_> = matches
            .into_iter()
            .filter(|m| m.score >= threshold)
            .collect();

        Ok(ConsultResponse {
            status: if filtered_matches.is_empty() {
                ConsultResultStatus::NoMatch
            } else {
                ConsultResultStatus::Matched
            },
            matches: filtered_matches,
            bundle_sha256: bundle_digest(bundle),
            trace: None,
            retrieval_mode: Some(RetrievalMode::Hybrid),
        })
    }

    fn search(
        &self,
        bundle: &RuleBundle,
        query: &SearchQuery,
    ) -> Result<SearchResponse, RetrievalError> {
        let Some(model) = self.get_or_load_model()? else {
            self.store.maybe_warn_fallback();
            return self.lexical.search(bundle, query);
        };

        if query.query.trim().is_empty() {
            return Err(RetrievalError::InvalidQuery {
                detail: "query must not be empty".into(),
            });
        }
        sker_schema::validate_query_paths(&query.paths)?;

        let limit = query.limit.unwrap_or(20);
        let lexical_hits =
            self.lexical
                .retrieve(bundle, &query.query, &query.paths, &query.domains, limit)?;
        let semantic_hits =
            self.retrieve_semantic(bundle, &query.query, &query.paths, &query.domains, &model);

        let matches = reciprocal_rank_fusion(
            &lexical_hits,
            &semantic_hits,
            bundle,
            limit,
            hybrid::DEFAULT_RRF_K,
        );

        let rules: Vec<_> = matches
            .into_iter()
            .filter_map(|matched| {
                bundle
                    .rules
                    .iter()
                    .find(|rule| matched.rule_id.as_str() == rule.rule_id)
                    .cloned()
            })
            .collect();

        Ok(SearchResponse {
            status: if rules.is_empty() {
                SearchStatus::NoMatch
            } else {
                SearchStatus::Matched
            },
            rules,
            bundle_sha256: bundle_digest(bundle),
            retrieval_mode: Some(RetrievalMode::Hybrid),
        })
    }
}
