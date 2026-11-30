use anyhow::{Result, bail};
use sker_retriever::LocalVectorModelStore;
use sker_schema::{ModelManifest, ModelStatus, VectorModelStore};

pub fn download(model: &str, url: Option<&str>) -> Result<()> {
    if model != sker_schema::DEFAULT_MODEL_ID {
        bail!("unsupported model '{model}'; only the release-pinned default model is available");
    }
    let manifest = manifest(url);
    let store = model_store();
    store.download(&manifest).map_err(|error| {
        anyhow::anyhow!("model download failed; artifact isolated and lexical fallback remains available: {error}")
    })?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "model_id": manifest.model_id,
            "sha256": manifest.sha256,
            "status": ModelStatus::Ready,
        }))?
    );
    Ok(())
}

pub fn status() -> Result<()> {
    let state = model_store().status();
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "model_id": sker_schema::DEFAULT_MODEL_ID,
            "status": state,
        }))?
    );
    Ok(())
}

fn model_store() -> LocalVectorModelStore {
    match std::env::var_os("SKER_MODEL_DIR") {
        Some(path) => LocalVectorModelStore::new(std::path::PathBuf::from(path), None),
        None => LocalVectorModelStore::default_store(),
    }
}

fn manifest(url: Option<&str>) -> ModelManifest {
    let weights_url = url
        .map(str::to_owned)
        .unwrap_or_else(|| mirror_url(sker_schema::DEFAULT_MODEL_WEIGHTS_URL));
    ModelManifest {
        model_id: sker_schema::DEFAULT_MODEL_ID.to_string(),
        sha256: sker_schema::DEFAULT_MODEL_SHA256.to_string(),
        weights_url,
        tokenizer_url: mirror_url(sker_schema::DEFAULT_TOKENIZER_URL),
        dim: 0,
        weights_bytes: 0,
    }
}

fn mirror_url(url: &str) -> String {
    let Some(endpoint) = std::env::var("HF_ENDPOINT").ok() else {
        return url.to_string();
    };
    let endpoint = endpoint.trim().trim_end_matches('/');
    if endpoint.is_empty() {
        return url.to_string();
    }
    url.strip_prefix("https://huggingface.co")
        .map(|path| format!("{endpoint}{path}"))
        .unwrap_or_else(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_always_uses_the_release_pin() {
        let manifest = manifest(Some("https://mirror.example/model.safetensors"));
        assert_eq!(
            manifest.weights_url,
            "https://mirror.example/model.safetensors"
        );
        assert_eq!(manifest.sha256, sker_schema::DEFAULT_MODEL_SHA256);
    }
}
